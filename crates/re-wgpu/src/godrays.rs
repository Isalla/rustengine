//! Screen-Space-God-Rays auf der GPU — WGSL-Spiegel des CPU-Kerns
//! [`re_render::godrays::gluhen`] (M18 Kiste 2, der Web-Boden für
//! Lichtschächte).
//!
//! Ein Compute-Pass fuellt den Ausgabe-Puffer aus dem
//! Sichtbarkeits-Schirm — Zug um Zug dieselbe Spur wie der Kern
//! (Masken-Abtastung auf gerundeten Ganzzahlen, festgelegte
//! Reihenfolge, `schritt` als Rust-seitig vorberechnetes Wort). Das
//! Parity-Tor (`tests/godrays.rs`) vergleicht gegen den CPU-Kern.
//! Compute-only, Puffer ein/aus, downlevel-Limits — dieselbe Doktrin
//! wie `fieldgpu.rs` (Browser inklusive).

use re_render::godrays::Glow;
use re_render::GfxError;

use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer};

const GLOW_SHADER: &str = include_str!("../godrays.wgsl");

/// Arbeitsgruppen-Kante — muss zu `@workgroup_size(8, 8)` in
/// `godrays.wgsl` passen.
const WG: u32 = 8;

/// Uniform-Block — Feldfolge muss zu `GlowUni` in `godrays.wgsl`
/// passen (Sonne bei Wort 4 = Byte 16).
#[repr(C)]
#[derive(Clone, Copy)]
struct GlowUni {
    breit: u32,
    hoch: u32,
    stiche: u32,
    _pad: u32,
    sonne: [f32; 2],
    schritt: f32,
    _pad2: f32,
    entscheid: f32,
    gewicht: f32,
    _pad3: [f32; 4],
}

// Spiegel-Pflicht: 56 Bytes — weicht das Rust-Layout von `GlowUni` in
// godrays.wgsl ab, kompiliert das nicht.
const _: () = assert!(std::mem::size_of::<GlowUni>() == 56);
const _: () = assert!(std::mem::offset_of!(GlowUni, sonne) == 16);
const _: () = assert!(std::mem::offset_of!(GlowUni, schritt) == 24);
const _: () = assert!(std::mem::offset_of!(GlowUni, entscheid) == 32);

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface), eine
/// Compute-Pipeline — das Tor ist ein Referenzvergleich, kein
/// Echtzeitpfad.
pub struct GlowGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl GlowGpu {
    /// Adapter ohne Surface (Software-Adapter inklusive) — Err, wenn
    /// keine GPU erreichbar ist; die Tests überspringen dann.
    pub fn neu() -> Result<Self, GfxError> {
        let instance = wgpu::Instance::default();
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|e| GfxError::Device(format!("adapter: {e}")))?;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("glow-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glow-shader"),
            source: wgpu::ShaderSource::Wgsl(GLOW_SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("glow-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("glow-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cs_glow"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cs_glow"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(Self {
            device,
            queue,
            instance,
            pipe,
        })
    }

    /// Den Radial-Tritt nachrechnen: Maske (Zeilenmajor, Länge
    /// breit·hoch) hinein, Glühen (ebenfalls 0..=1, Länge breit·hoch)
    /// hinaus — dieselbe Form wie [`re_render::godrays::gluhen`].
    pub fn gluhen(&self, maske: &[f32], g: &Glow) -> Result<Vec<f32>, GfxError> {
        g.pruefen()
            .map_err(|e| GfxError::Device(e.replace("godrays: ", "glow: ")))?;
        let n = (g.breit * g.hoch) as usize;
        if maske.len() != n {
            return Err(GfxError::Device(format!(
                "glow: Maske {} != Schirm {n}",
                maske.len()
            )));
        }
        let uni = GlowUni {
            breit: g.breit,
            hoch: g.hoch,
            stiche: g.stiche,
            _pad: 0,
            sonne: g.sonne,
            schritt: g.dichte / (g.stiche as f32),
            _pad2: 0.0,
            entscheid: g.entscheid,
            gewicht: g.gewicht,
            _pad3: [0.0; 4],
        };
        let uni_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glow-uni"),
            size: std::mem::size_of::<GlowUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&uni_buf, 0, pod_bytes(&uni));
        let maske_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glow-maske"),
            size: (n * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&maske_buf, 0, pod_vec_bytes(maske));
        let ausgang_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("glow-ausgang"),
            size: (n * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glow-bind"),
            layout: &self.pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: maske_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ausgang_buf.as_entire_binding(),
                },
            ],
        });
        {
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("d-glow"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&self.pipe);
                cp.set_bind_group(0, &bind, &[]);
                cp.dispatch_workgroups(g.breit.div_ceil(WG), g.hoch.div_ceil(WG), 1);
            }
            self.queue.submit(std::iter::once(enc.finish()));
        }
        let out = readback_buffer(&self.device, &self.queue, &ausgang_buf, (n * 4) as u64)?;
        let mut werte = vec![0.0f32; n];
        for (slot, byte) in werte.iter_mut().zip(out.chunks_exact(4)) {
            *slot = f32::from_le_bytes(byte.try_into().unwrap());
        }
        Ok(werte)
    }
}
