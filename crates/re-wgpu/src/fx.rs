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
//! „within“). Das Encoder-Team (HDR → Display) ist nicht Teil dieses
//! Passes; er liefert lineare Werte aus.
//!
//! Die optionale Schnellstraße ist [`FxGpu::overlay_hw`]: dieselbe
//! Charge, aber als instanzierte Billboard-Quads mit additiver
//! Hardware-Blende (One/One) auf `Rgba16Float` — der Pass, den ein
//! echtes Spiel in jeder Frame-Zeit fahren würde. Sie ist bewusst
//! nicht bitgetreu: jede Teilsumme rundet durchs Halbformat, darum
//! verifiziert ihr Tor gegen dieselbe CPU-Referenz mit der weiteren
//! Familie „halb“. Der Sammelpass bleibt die Wahrheit, an der sich
//! alles misst.

use crate::{block_on, pod_bytes, readback_texture, GfxError};

const FX_SHADER: &str = include_str!("../fx.wgsl");
const FX_OVERLAY_SHADER: &str = include_str!("../fx_overlay.wgsl");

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
    overlay_pipeline: wgpu::RenderPipeline,
    overlay_bgl: wgpu::BindGroupLayout,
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
        let overlay_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("fx-overlay-shader"),
            source: wgpu::ShaderSource::Wgsl(FX_OVERLAY_SHADER.into()),
        });
        let eintrag = |binding: u32, vis: wgpu::ShaderStages, ty: wgpu::BufferBindingType| {
            wgpu::BindGroupLayoutEntry {
                binding,
                visibility: vis,
                ty: wgpu::BindingType::Buffer {
                    ty,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }
        };
        let ladung_bgl = |label: &'static str, vis: wgpu::ShaderStages| -> wgpu::BindGroupLayout {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[
                    eintrag(0, vis, wgpu::BufferBindingType::Uniform),
                    eintrag(1, vis, wgpu::BufferBindingType::Storage { read_only: true }),
                ],
            })
        };
        // Der Sammelpass liest die Charge im Fragment, der Overlay-Pass
        // braucht sie schon im Vertex (Instanz-Geometrie).
        let bgl = ladung_bgl("fx-bgl", wgpu::ShaderStages::FRAGMENT);
        let overlay_bgl = ladung_bgl("fx-overlay-bgl", wgpu::ShaderStages::VERTEX_FRAGMENT);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fx-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let overlay_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("fx-overlay-layout"),
            bind_group_layouts: &[Some(&overlay_bgl)],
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
        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("fx-overlay-pipe"),
            layout: Some(&overlay_layout),
            vertex: wgpu::VertexState {
                module: &overlay_module,
                entry_point: Some("vs_overlay"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &overlay_module,
                entry_point: Some("fs_overlay"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    // Rgba32Float ist in wgpu nicht blendbar — das
                    // Halbformat ist es, und seine Rundung je Teilsumme
                    // ist der Grund für die Familie „halb“ im Tor.
                    format: wgpu::TextureFormat::Rgba16Float,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                    }),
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
            overlay_pipeline,
            overlay_bgl,
        })
    }

    /// Uniform- plus Ladungs-Buffer und Bind-Gruppe für eine Charge —
    /// denselben Bytesatz füttern beide Pässe. Die Buffer wandern mit
    /// zurück, damit sie bis zum Submit am Leben bleiben.
    fn binde(
        &self,
        bgl: &wgpu::BindGroupLayout,
        w: u32,
        h: u32,
        clear: [f32; 4],
        cam: &re_vfx::raster::FxCam,
        charge: &[u8],
    ) -> (wgpu::BindGroup, wgpu::Buffer, wgpu::Buffer) {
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
        // Leere Charge: ein Element Platz halten, beide Shader lesen
        // ohnehin nur bis `count` (0) — das Bind-Layout bleibt erfüllt.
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
            layout: bgl,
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
        (bind, ubuf, ibuf)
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
        let (bind, _uni, _ladung) = self.binde(&self.bgl, w, h, clear, cam, charge);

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

    /// Optionale Schnellstraße: dieselbe Charge, aber als instanzierte
    /// Billboard-Quads, die die additive Hardware-Blende (One/One) auf
    /// ein `Rgba16Float`-Ziel summiert. Liefert lineare RGBA-f32-Werte.
    /// Bewusst nicht bitgetreu zur CPU — jede Teilsumme rundet durchs
    /// Halbformat; das Tor misst sie mit der weiteren Familie „halb“
    /// gegen dieselbe Referenz wie den Sammelpass.
    pub fn overlay_hw(
        &self,
        w: u32,
        h: u32,
        clear: [f32; 4],
        cam: &re_vfx::raster::FxCam,
        charge: &[u8],
    ) -> Result<Vec<f32>, GfxError> {
        let n = (charge.len() / STRIDE) as u32;
        let (bind, _uni, _ladung) = self.binde(&self.overlay_bgl, w, h, clear, cam, charge);

        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fx-overlay-hdr"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("fx-overlay-frame"),
            });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("fx-overlay-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // Die Blende beginnt auf der Startfläche — hier
                        // legt sie der Load-Op, nicht der Shader.
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear[0] as f64,
                            g: clear[1] as f64,
                            b: clear[2] as f64,
                            a: clear[3] as f64,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.overlay_pipeline);
            pass.set_bind_group(0, &bind, &[]);
            // Vier Ecken als TriangleStrip je Teilchen; leere Charge
            // zeichnet null Instanzen — es bleibt die Startfläche.
            pass.draw(0..4, 0..n);
        }
        self.queue.submit([enc.finish()]);

        let roh = readback_texture(&self.device, &self.queue, &tex, w, h, 8)?;
        Ok(roh
            .chunks_exact(8)
            .flat_map(|b| [0, 2, 4, 6].map(|i| half_to_f32(u16::from_le_bytes([b[i], b[i + 1]]))))
            .collect())
    }
}

/// Halbformat (IEEE 754 binary16) → f32, ohne Zusatz-Abhängigkeit.
/// Unternormale und Null behandelt der Normalisierungsast; Inf/NaN
/// können in diesem Pass nicht entstehen (alle Beiträge sind euklidisch
/// begrenzt), werden aber korrekt durchgereicht.
fn half_to_f32(h: u16) -> f32 {
    let bits = h as u32;
    let sign = (bits & 0x8000) << 16;
    let exp = (bits >> 10) & 0x1F;
    let mant = bits & 0x3FF;
    let out = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            // subnormal: implizite führende 1 herausschieben
            let mut e: u32 = 127 - 15 + 1;
            let mut m = mant << 13;
            while m & 0x0080_0000 == 0 {
                m <<= 1;
                e -= 1;
            }
            m &= 0x007F_FFFF;
            sign | (e << 23) | m
        }
    } else if exp == 0x1F {
        sign | 0x7F80_0000 | (mant << 13)
    } else {
        sign | ((exp + 127 - 15) << 23) | (mant << 13)
    };
    f32::from_bits(out)
}

#[cfg(test)]
mod tests {
    use super::half_to_f32;

    #[test]
    fn halbformat_dekodiert_exakt() {
        // handfeste binary16-Bildmuster (exakt darstellbare Werte)
        assert_eq!(half_to_f32(0x0000), 0.0);
        assert_eq!(half_to_f32(0x8000), -0.0);
        assert_eq!(half_to_f32(0x3C00), 1.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0x4000), 2.0);
        assert_eq!(half_to_f32(0x7BFF), 65504.0);
        // Unternormal: kleinste binary16-Unternormale = 2^-24
        assert_eq!(half_to_f32(0x0001), 5.960_464_5e-8f32);
        // gerundete Nachkommawerte bleiben im Halbformat-Abstand
        for v in [0.02f32, 0.03, 0.05, 0.9] {
            let r = f16_rund(v);
            assert!((half_to_f32(r) - v).abs() <= v * 5e-4 + 1e-6, "{v}");
        }
    }

    /// Kleinstes binary16-Bild zu `v` (nur für das Dekod-Tor oben).
    fn f16_rund(v: f32) -> u16 {
        let b = v.to_bits();
        let sign = ((b >> 16) & 0x8000) as u16;
        let exp = ((b >> 23) & 0xFF) as i32 - 127 + 15;
        let mant = b & 0x7F_FFFF;
        if exp <= 0 {
            return sign; // für die Torwerte weit genug von Null entfernt
        }
        let mant16 = (((mant + 0x1000) >> 13) & 0x3FF) as u16; // Rundung a. d. Nahe
        sign | ((exp as u16) << 10) | mant16
    }
}
