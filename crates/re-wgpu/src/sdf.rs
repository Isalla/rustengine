//! Lumen-artige Software-Raytracing-Grundlage auf der GPU — WGSL-Spiegel
//! des CPU-Kerns `re_render::sdf` (M6, Box 2).
//!
//! Der Treiber packt die Primitive als 64-Byte-Zeilen und die Strahlen
//! bzw. Oberflächenpunkte als vec4-Felder in Storage-Buffer, verordnet
//! einen der beiden Compute-Kernel (`cs_sdf_trace`, `cs_sdf_gather`) und
//! gibt die Treffer- bzw. Sammelergebnisse per Readback zurück. Das
//! Parity-Tor (`tests/sdf.rs`) vergleicht sie Tap für Tap gegen den
//! CPU-Kern. Compute-only ohne Hardware-RT — browser-tauglich unter den
//! downlevel-Limits derselben Doktrin wie die Radiance Cascades.

use re_render::sdf::{GatherCfg, GatherPoint, Hit, SdfRay, SdfScene, TraceCfg};
use re_render::GfxError;

use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer};

// Genaeht aus sdf.wgsl + sdf_common.wgsl (build.rs) — der Kernel-Text
// ist identisch mit dem, was der Live-Pfad der Deferred-Kette nutzt.
const SDF_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/sdf_stitched.wgsl"));

/// Arbeitsgruppen-Größe beider Kernel — muss zu `@workgroup_size` in
/// `sdf.wgsl` passen.
const WORKGROUP: u32 = 64;

/// Uniform-Block je Verordnung — Feldfolge muss zu `SdfParams` in
/// `sdf.wgsl` passen: drei Words je Zeile, `ambient` als vec3 will
/// 16-Byte-Ausrichtung, also ein Pad davor und eines danach
/// (Größe 48 Bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct SdfUni {
    n_prims: u32,
    n_items: u32,
    max_steps: u32,
    n_dirs: u32,
    eps_hit: f32,
    eps_step: f32,
    tmax: f32,
    _pad0: f32,
    ambient: [f32; 3],
    _pad1: f32,
}

// Spiegel-Pflicht: 12 Words = 48 Bytes, Ambient bei Wort 32 — weicht
// das Rust-Layout von `SdfParams` in `sdf.wgsl` ab, kompiliert das nicht.
const _: () = assert!(std::mem::size_of::<SdfUni>() == 48);
const _: () = assert!(std::mem::offset_of!(SdfUni, ambient) == 32);

/// Primitive → Speichervertrag mit `sdf.wgsl`: je vier vec4
/// (pos/art, ext/radius, hülle/hülle_r, emis/0). Dieselbe Codierung
/// nutzt die Live-GI-Stufe der Deferred-Kette (`d-sdfgi`).
pub(crate) fn pack_prims(scene: &SdfScene) -> Vec<f32> {
    let mut v = Vec::with_capacity(scene.prims.len() * 16);
    for pr in &scene.prims {
        v.extend_from_slice(&[pr.pos[0], pr.pos[1], pr.pos[2], pr.kind.bits()]);
        v.extend_from_slice(&[pr.ext[0], pr.ext[1], pr.ext[2], pr.radius]);
        v.extend_from_slice(&[pr.bound_c[0], pr.bound_c[1], pr.bound_c[2], pr.bound_r]);
        v.extend_from_slice(&[pr.emis[0], pr.emis[1], pr.emis[2], 0.0]);
    }
    v
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface), zwei
/// Compute-Pipelines (Suche, Sammlung), Buffer nur je Lauf — das Tor
/// ist ein Referenzvergleich, kein Echtzeitpfad.
pub struct SdfGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe_trace: wgpu::ComputePipeline,
    pipe_gather: wgpu::ComputePipeline,
}

impl SdfGpu {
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
            label: Some("sdf-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sdf-shader"),
            source: wgpu::ShaderSource::Wgsl(SDF_SHADER.into()),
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
            label: Some("sdf-bgl"),
            entries: &[
                eintrag(0, wgpu::BufferBindingType::Uniform),
                eintrag(1, wgpu::BufferBindingType::Storage { read_only: true }),
                eintrag(2, wgpu::BufferBindingType::Storage { read_only: true }),
                eintrag(3, wgpu::BufferBindingType::Storage { read_only: false }),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sdf-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = |entry: &str, label: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let pipe_trace = pipe("cs_sdf_trace", "cs-sdf-trace");
        let pipe_gather = pipe("cs_sdf_gather", "cs-sdf-gather");
        Ok(Self {
            device,
            queue,
            instance,
            pipe_trace,
            pipe_gather,
        })
    }

    /// Eine Verordnung: Uniform + drei Storage-Buffer bestücken, Kernel
    /// dispatchen, Ausgabefeld zurücklesen.
    fn dispatch(
        &self,
        pipe: &wgpu::ComputePipeline,
        uni: SdfUni,
        prims: &[f32],
        items: &[f32],
        out_floats: usize,
    ) -> Result<Vec<f32>, GfxError> {
        if !prims.len().is_multiple_of(16) || !items.len().is_multiple_of(4) {
            return Err(GfxError::Device("Storage-Layout nicht vec4-stetig".into()));
        }
        let make = |label: &str, usage: wgpu::BufferUsages, floats: usize| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (floats * 4).max(4) as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let ub = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sdf-uni"),
            size: std::mem::size_of::<SdfUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&ub, 0, pod_bytes(&uni));
        let pb = make(
            "sdf-prims",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            prims.len(),
        );
        self.queue.write_buffer(&pb, 0, pod_vec_bytes(prims));
        let ib = make(
            "sdf-items",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            items.len(),
        );
        self.queue.write_buffer(&ib, 0, pod_vec_bytes(items));
        let ob = make(
            "sdf-out",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            out_floats,
        );
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("sdf-bind"),
            layout: &pipe.get_bind_group_layout(0),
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
                    resource: ib.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: ob.as_entire_binding(),
                },
            ],
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("sdf-run"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cs-sdf"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(uni.n_items.div_ceil(WORKGROUP), 1, 1);
        }
        self.queue.submit([enc.finish()]);
        let bytes = readback_buffer(
            &self.device,
            &self.queue,
            &ob,
            (out_floats * 4).max(4) as u64,
        )?;
        Ok(bytes
            .chunks_exact(4)
            .map(|b| f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
            .collect())
    }

    /// Die Strahlsuche wie der Kern: jeder Strahl läuft dieselbe
    /// Sphere-Tracing-Schleife; Rückgabe indexweise `Some(Hit)`/`None`.
    pub fn trace(
        &self,
        scene: &SdfScene,
        rays: &[SdfRay],
        cfg: &TraceCfg,
    ) -> Result<Vec<Option<Hit>>, GfxError> {
        let mut items = Vec::with_capacity(rays.len() * 8);
        for r in rays {
            items.extend_from_slice(&[r.ro[0], r.ro[1], r.ro[2], r.tmin]);
            items.extend_from_slice(&[r.rd[0], r.rd[1], r.rd[2], 0.0]);
        }
        let uni = SdfUni {
            n_prims: scene.prims.len() as u32,
            n_items: rays.len() as u32,
            max_steps: cfg.max_steps,
            n_dirs: 0,
            eps_hit: cfg.eps_hit,
            eps_step: cfg.eps_step,
            tmax: cfg.tmax,
            _pad0: 0.0,
            ambient: [0.0; 3],
            _pad1: 0.0,
        };
        let out = self.dispatch(
            &self.pipe_trace,
            uni,
            &pack_prims(scene),
            &items,
            rays.len() * 12,
        )?;
        Ok(rays
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let o = i * 12;
                if out[o + 7] <= 0.0 {
                    return None;
                }
                Some(Hit {
                    t: out[o + 3],
                    prim: (out[o + 11] as u32).saturating_sub(1),
                    pos: [out[o], out[o + 1], out[o + 2]],
                    n: [out[o + 4], out[o + 5], out[o + 6]],
                    emis: [out[o + 8], out[o + 9], out[o + 10]],
                })
            })
            .collect())
    }

    /// Der GI-Sammel-Lauf wie der Kern: feste Richtungszahl je Punkt,
    /// Mittelwert der Trefferstrahlung.
    pub fn gather(
        &self,
        scene: &SdfScene,
        points: &[GatherPoint],
        cfg: &GatherCfg,
    ) -> Result<Vec<[f32; 3]>, GfxError> {
        if cfg.n_dirs == 0 {
            return Err(GfxError::Device("n_dirs = 0".into()));
        }
        let mut items = Vec::with_capacity(points.len() * 8);
        for pt in points {
            let self1 = if pt.self_prim == u32::MAX {
                0.0
            } else {
                pt.self_prim as f32 + 1.0
            };
            items.extend_from_slice(&[pt.pos[0], pt.pos[1], pt.pos[2], self1]);
            items.extend_from_slice(&[pt.n[0], pt.n[1], pt.n[2], 0.0]);
        }
        let uni = SdfUni {
            n_prims: scene.prims.len() as u32,
            n_items: points.len() as u32,
            max_steps: cfg.trace.max_steps,
            n_dirs: cfg.n_dirs.max(1),
            eps_hit: cfg.trace.eps_hit,
            eps_step: cfg.trace.eps_step,
            tmax: cfg.trace.tmax,
            _pad0: 0.0,
            ambient: cfg.ambient,
            _pad1: 0.0,
        };
        let out = self.dispatch(
            &self.pipe_gather,
            uni,
            &pack_prims(scene),
            &items,
            points.len() * 4,
        )?;
        Ok(out.chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect())
    }
}
