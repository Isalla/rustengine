//! VFX-Billboard-GPU-Pass (M8 Box B): Ausführer der Teilchen-Auslage.
//!
//! Paritäts-Doktrin wie bei Backofen und Offline-Modus: Die Wahrheit
//! sitzt in [`re_vfx::raster`] auf der CPU. Dieser Pass spiegelt sie —
//! die Charge aus [`FxWorld::charge_bytes`](re_vfx::FxWorld::charge_bytes)
//! liegt unverändert als Storage-Buffer (32 Byte je Teilchen), `fx.wgsl`
//! sammelt sie je Faser in derselben Reihenfolge ein: Startfläche, dann
//! Teilchen für Teilchen, dieselbe Projektion, derselbe Fall-off.
//!
//! Warum Sammel-Dreieck statt blendender Instanz-Rasterung: eine
//! additive 8-/16-Bit-Blende rundet jeden Einzelbeitrag, `Rgba32Float`
//! ist in wgpu nicht blendbar — die CPU summiert dagegen in f32. Mit
//! dem Sammelpass rechnen beide Seiten bitgetreu, die Toleranz fällt
//! auf die ulps von Division und `sqrt` (Tor: `tests/fx.rs`, Familie
//! „within“). Ein hardware-blendender Overlay-Pass darf später als
//! optionale Schnellstraße dazukommen; er muss dann gegen diesen
//! hier verifiziert werden. Das Encoder-Team (HDR → Display) ist nicht
//! Teil dieses Passes; er liefert lineare Werte aus.

use crate::{block_on, pod_bytes, readback_texture, GfxError};

const FX_SHADER: &str = include_str!("../fx.wgsl");

/// Bytegröße eines Instanz-Elements (Spiegel von `FxInstance`, vom Tor
/// `speicherbild_der_charge` in `re-vfx` verbürgt).
const STRIDE: usize = 32;

#[repr(C)]
#[derive(Clone, Copy)]
struct FxUni {
    view_proj: [[f32; 4]; 4],
    size_scale: f32,
    count: u32,
    res: [f32; 2],
    clear: [f32; 4],
}

pub struct FxGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
}

impl FxGpu {
    /// Adapter ohne Surface (Software-Adapter inklusive) — Err, wenn
    /// keine GPU erreichbar ist; die Tests überspringen dann.
    pub fn new() -> Result<Self, GfxError> {
        let instance = wgpu::Instance::default();
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|e| GfxError::Device(format!("adapter: {e}")))?;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("fx-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fx-shader"),
            source: wgpu::ShaderSource::Wgsl(FX_SHADER.into()),
        });
        let eintrag = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("fx-bgl"),
            entries: &[
                eintrag(0, wgpu::BufferBindingType::Uniform),
                eintrag(1, wgpu::BufferBindingType::Storage { read_only: true }),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fx-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fx-pipe"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_fx"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_fx"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba32Float,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Ok(Self {
            device,
            queue,
            pipeline,
            bgl,
        })
    }

    /// Sammelt die Charge (Bytes aus `FxWorld::charge_bytes`) über die
    /// Startfläche `clear` und liefert das lineare Ergebnis als
    /// RGBA-f32-Puffer (4·w·h, native Byteordnung) für den CPU-Vergleich.
    pub fn overlay(
        &self,
        w: u32,
        h: u32,
        clear: [f32; 4],
        cam: &re_vfx::raster::FxCam,
        charge: &[u8],
    ) -> Result<Vec<f32>, GfxError> {
        debug_assert_eq!(charge.len() % STRIDE, 0, "Instanz-Schritt 32 Byte");
        let n = (charge.len() / STRIDE) as u32;

        let mut view_proj = [[0.0f32; 4]; 4];
        for (col, chunk) in view_proj.iter_mut().zip(cam.view_proj.chunks_exact(4)) {
            col.copy_from_slice(chunk);
        }
        let uni = FxUni {
            view_proj,
            size_scale: cam.size_scale,
            count: n,
            res: [w as f32, h as f32],
            clear,
        };
        let ubuf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fx-uni"),
            size: std::mem::size_of::<FxUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&ubuf, 0, pod_bytes(&uni));
        // Leere Charge: ein Element Platz halten, der Shader looppt ohnehin
        // nur bis `count` (0) — das Bind-Layout bleibt erfüllt.
        let ibuf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("fx-charge"),
            size: (charge.len().max(STRIDE)) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        if !charge.is_empty() {
            self.queue.write_buffer(&ibuf, 0, charge);
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("fx-bind"),
            layout: &self.bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ubuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: ibuf.as_entire_binding(),
                },
            ],
        });

        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fx-hdr"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("fx-frame"),
            });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fx-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // Die Startfläche legt der Shader selbst an —
                        // dieser Wert erreicht kein Pixel.
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);

        let roh = readback_texture(&self.device, &self.queue, &tex, w, h, 16)?;
        Ok(roh
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect())
    }
}
