//! Treiber für den Bake-Spiegel `bake.wgsl` (M7 Box 3).
//!
//! Bildet den CPU-Kern `re_render::bake` Zug für Zug ab: ein
//! Compute-Kernel wirft je Texel die cosine-gewichteten Muster über
//! die Halbkugel und sammelt die direkte Beleuchtung. Wie beim
//! Path-Tracer- und Rekonstruktor-Treiber: eigener headless-
//! Gerätesatz, Buffer nur je Lauf; das Tor ist der
//! Referenzvergleich, kein Echtzeitpfad.

use crate::sdf::pack_prims;
use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer, GfxError};
use re_render::bake::BakePatch;
use re_render::pt::PtScene;

const BAKE_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/bake_stitched.wgsl"));

/// Uniform-Spiegel zu `struct BakeParams` in `bake.wgsl`. Die Felder
/// n_prims … ambient verlangt der genähte SDF-Kern; der Rest gehört
/// dem Backofen.
#[repr(C)]
#[derive(Clone, Copy)]
struct BakeUni {
    n_prims: u32,
    n_texels: u32,
    res: u32,
    samples: u32,
    max_steps: u32,
    n_dirs: u32,
    seed: u32,
    eps_hit: f32,
    eps_step: f32,
    tmax: f32,
    pt_off: f32,
    _pad0: f32,
    ambient: [f32; 3],
    _pad1: f32,
    patch_o: [f32; 4],
    patch_u: [f32; 4],
    patch_v: [f32; 4],
    patch_n: [f32; 4],
}

// Spiegel-Pflicht: 32 Words = 128 Bytes, ambient ab Wort 12,
// Patch-Ursprung ab Wort 16 — weicht das Rust-Layout ab, kompiliert
// das nicht.
const _: () = assert!(std::mem::size_of::<BakeUni>() == 128);
const _: () = assert!(std::mem::offset_of!(BakeUni, ambient) == 48);
const _: () = assert!(std::mem::offset_of!(BakeUni, patch_o) == 64);

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface), ein
/// Compute-Zweig.
pub struct BakeGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl BakeGpu {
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
            label: Some("bake-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("bake-shader"),
            source: wgpu::ShaderSource::Wgsl(BAKE_SHADER.into()),
        });
        let eintrag = |binding: u32, ty: wgpu::BufferBindingType| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bake-bgl"),
            entries: &[
                eintrag(0, wgpu::BufferBindingType::Uniform),
                eintrag(1, wgpu::BufferBindingType::Storage { read_only: true }),
                eintrag(2, wgpu::BufferBindingType::Storage { read_only: false }),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("bake-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cs-bake"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cs_bake"),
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

    /// Ein Backlauf: `res × res` Feld, `samples` Muster je Texel.
    /// Liefert interleaved RGB (3 × res²) — vergleichbar mit
    /// `re_render::bake::bake`. Die Albedo-Tabelle der Szene wird
    /// nicht gebraucht (nur direkte Beleuchtung), Primitivzahl und
    /// -daten aber schon.
    pub fn bake(
        &self,
        sc: &PtScene,
        patch: &BakePatch,
        res: u32,
        samples: u32,
        seed: u32,
    ) -> Result<Vec<f32>, GfxError> {
        if res == 0 || samples == 0 {
            return Err(GfxError::Device("leerer Backauftrag".into()));
        }
        let ntex = (res * res) as usize;
        let prims = pack_prims(sc.sdf);
        let make = |label: &str, usage: wgpu::BufferUsages, floats: usize| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (floats * 4).max(4) as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let ub = make(
            "bake-uni",
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            std::mem::size_of::<BakeUni>() / 4,
        );
        let pb = make(
            "bake-prims",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            prims.len(),
        );
        let tb = make(
            "bake-texels",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            ntex * 4,
        );
        self.queue.write_buffer(&pb, 0, pod_vec_bytes(&prims));
        let uni = BakeUni {
            n_prims: sc.sdf.prims.len() as u32,
            n_texels: ntex as u32,
            res,
            samples,
            max_steps: sc.cfg.max_steps,
            n_dirs: 0,
            seed,
            eps_hit: sc.cfg.eps_hit,
            eps_step: sc.cfg.eps_step,
            tmax: sc.cfg.tmax,
            pt_off: re_render::pt::PT_OFF,
            _pad0: 0.0,
            ambient: sc.cfg.sky,
            _pad1: 0.0,
            patch_o: [patch.origin[0], patch.origin[1], patch.origin[2], 0.0],
            patch_u: [patch.u[0], patch.u[1], patch.u[2], 0.0],
            patch_v: [patch.v[0], patch.v[1], patch.v[2], 0.0],
            patch_n: [patch.n[0], patch.n[1], patch.n[2], 0.0],
        };
        self.queue.write_buffer(&ub, 0, pod_bytes(&uni));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("bake-bind"),
            layout: &self.pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: pb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: tb.as_entire_binding(),
                },
            ],
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("bake-enc"),
            });
        {
            let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("bake-pass"),
                timestamp_writes: None,
            });
            cp.set_pipeline(&self.pipe);
            cp.set_bind_group(0, &bg, &[]);
            cp.dispatch_workgroups((ntex as u32).div_ceil(64), 1, 1);
        }
        self.queue.submit(std::iter::once(enc.finish()));
        let bytes = readback_buffer(&self.device, &self.queue, &tb, (ntex * 16) as u64)?;
        let words: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let mut rgb = Vec::with_capacity(ntex * 3);
        for i in 0..ntex {
            rgb.extend_from_slice(&[words[i * 4], words[i * 4 + 1], words[i * 4 + 2]]);
        }
        Ok(rgb)
    }
}
