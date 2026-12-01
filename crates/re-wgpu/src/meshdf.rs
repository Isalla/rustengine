//! WGSL-Spiegel des Mesh-DF-Kerns — `meshdf.wgsl`, getrieben von
//! [`MeshDfGpu`] (M6, Box 2, Backen-Stufe).
//!
//! Der Treiber packt das zurückgelegte Feld (Dreiecke 64 Bytes, Knoten
//! 96 Bytes, Blatt-Pool als u32-Kette) in Storage-Buffer, verordnet
//! `cs_mdf_dist` oder `cs_mdf_ray` über eine Sonde und liest die
//! Ergebnisse zurück. Das Parity-Tor (`tests/meshdf.rs`) vergleicht Tap
//! für Tap gegen `re_render::meshdf` — Compute-only, browser-tauglich,
//! dieselbe Doktrin wie [`crate::SdfGpu`].

use re_render::meshdf::{MeshDF, MeshHit, V3};
use re_render::GfxError;

use crate::{block_on, readback_buffer};

// Genaeht aus meshdf.wgsl + meshdf_common.wgsl (build.rs) — die Suche
// ist einzige Quelle mit dem Clipmap-Spiegel.
const MDF_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/meshdf_stitched.wgsl"));

/// Arbeitsgruppen-Größe beider Kernel — muss zu `@workgroup_size`
/// passen.
const WORKGROUP: u32 = 64;

/// Uniform-Block — Feldfolge muss zu `MdfUni` passen (8 Words,
/// 32 Bytes). `tri_base`/`pool_base` sind Wortoffsets im Feldpuffer.
#[repr(C)]
#[derive(Clone, Copy)]
struct MdfUni {
    n_probes: u32,
    n_nodes: u32,
    tri_base: u32,
    pool_base: u32,
    tmin: f32,
    tmax: f32,
    _p2: f32,
    _p3: f32,
}

const _: () = assert!(std::mem::size_of::<MdfUni>() == 32);

/// Das Feld als EIN u32-Wortpuffer: `[Knoten | Pool | Dreiecke]` —
/// Floats bitgecastet, Wortlagen nach `MdfNode::pack` und der
/// 16-Wort-Dreieckszeile. Hält den Storage-Budget der Downlevel-Limits.
/// Der Clipmap-Treiber verkettet mehrere so gepackte Felder.
pub(crate) fn pack_field(f: &MeshDF) -> (Vec<u32>, u32, u32) {
    let pool_base = (f.nodes.len() * 24) as u32;
    let tri_base = pool_base + f.pool.len() as u32;
    let mut v = Vec::with_capacity((tri_base as usize) + f.tris.len() * 16);
    for n in &f.nodes {
        v.extend_from_slice(&n.pack());
    }
    v.extend_from_slice(&f.pool);
    for t in &f.tris {
        for p in [t.a, t.b, t.c, t.emis] {
            v.extend_from_slice(&[p[0].to_bits(), p[1].to_bits(), p[2].to_bits(), 0]);
        }
    }
    (v, tri_base, pool_base)
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz, zwei Compute-Pipelines
/// (Distanz, Strahl), Buffer nur je Lauf.
pub struct MeshDfGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe_dist: wgpu::ComputePipeline,
    pipe_ray: wgpu::ComputePipeline,
}

impl MeshDfGpu {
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
            label: Some("meshdf-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meshdf-shader"),
            source: wgpu::ShaderSource::Wgsl(MDF_SHADER.into()),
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
            label: Some("meshdf-bgl"),
            entries: &[
                eintrag(0, wgpu::BufferBindingType::Uniform),
                eintrag(1, wgpu::BufferBindingType::Storage { read_only: true }),
                eintrag(2, wgpu::BufferBindingType::Storage { read_only: true }),
                eintrag(3, wgpu::BufferBindingType::Storage { read_only: false }),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("meshdf-layout"),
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
        let pipe_dist = pipe("cs_mdf_dist", "cs-mdf-dist");
        let pipe_ray = pipe("cs_mdf_ray", "cs-mdf-ray");
        Ok(Self {
            device,
            queue,
            instance,
            pipe_dist,
            pipe_ray,
        })
    }

    /// Storage-Buffer aus dichten Words.
    fn word_buffer(&self, label: &str, words: &[u8], extra: wgpu::BufferUsages) -> wgpu::Buffer {
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (words.len() as u64).max(4),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | extra,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buf, 0, words);
        buf
    }

    /// Eine Verordnung: Uniform, Feldpuffer, Sonden, ein Kernel,
    /// Readback der Ergebnis-Wörter.
    fn dispatch(
        &self,
        pipe: &wgpu::ComputePipeline,
        uni: MdfUni,
        f: &MeshDF,
        probes: &[f32],
        out_floats: usize,
    ) -> Result<Vec<f32>, GfxError> {
        if !probes.len().is_multiple_of(8) {
            return Err(GfxError::Device("Sonden nicht 32-Byte-stetig".into()));
        }
        let ub = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mdf-uni"),
            size: std::mem::size_of::<MdfUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&ub, 0, crate::pod_bytes(&uni));
        let (field, tri_base, pool_base) = pack_field(f);
        debug_assert!(
            uni.tri_base == tri_base && uni.pool_base == pool_base,
            "Feldoffsets veraltet — Uni und Packer uneins"
        );
        let field_bytes: Vec<u8> = field.iter().flat_map(|v| v.to_le_bytes()).collect();
        let probes_bytes: Vec<u8> = probes.iter().flat_map(|v| v.to_le_bytes()).collect();
        let fb = self.word_buffer("mdf-field", &field_bytes, wgpu::BufferUsages::empty());
        let ib = self.word_buffer("mdf-probes", &probes_bytes, wgpu::BufferUsages::empty());
        let ob = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mdf-out"),
            size: (out_floats * 4).max(4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mdf-bind"),
            layout: &pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: fb.as_entire_binding(),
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
                label: Some("mdf-run"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cs-mdf"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(uni.n_probes.div_ceil(WORKGROUP), 1, 1);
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

    /// Wortoffsets im Feldpuffer — muss zu `pack_field` passen.
    fn offsets(f: &MeshDF) -> (u32, u32) {
        let pool_base = (f.nodes.len() * 24) as u32;
        (pool_base + f.pool.len() as u32, pool_base)
    }

    /// Die konservative Feld-Distanz wie der Kern: ein Wort pro Sonde.
    pub fn distance(&self, f: &MeshDF, pts: &[V3]) -> Result<Vec<f32>, GfxError> {
        if pts.is_empty() {
            return Ok(Vec::new());
        }
        let mut probes = Vec::with_capacity(pts.len() * 8);
        for p in pts {
            probes.extend_from_slice(&[p[0], p[1], p[2], 0.0, 0.0, 0.0, 0.0, 0.0]);
        }
        let (tri_base, pool_base) = Self::offsets(f);
        let uni = MdfUni {
            n_probes: pts.len() as u32,
            n_nodes: f.nodes.len() as u32,
            tri_base,
            pool_base,
            tmin: 0.0,
            tmax: 0.0,
            _p2: 0.0,
            _p3: 0.0,
        };
        self.dispatch(&self.pipe_dist, uni, f, &probes, pts.len())
    }

    /// Der exakte Strahltreffer wie der Kern: Zeilen zu zwölf Words
    /// (pos, t, n, Trefferflag, emis, Dreiecksnummer + 1).
    pub fn ray_hits(
        &self,
        f: &MeshDF,
        rays: &[(V3, V3)],
        tmin: f32,
        tmax: f32,
    ) -> Result<Vec<Option<MeshHit>>, GfxError> {
        if rays.is_empty() {
            return Ok(Vec::new());
        }
        let mut probes = Vec::with_capacity(rays.len() * 8);
        for (o, d) in rays {
            probes.extend_from_slice(&[o[0], o[1], o[2], 0.0, d[0], d[1], d[2], 0.0]);
        }
        let (tri_base, pool_base) = Self::offsets(f);
        let uni = MdfUni {
            n_probes: rays.len() as u32,
            n_nodes: f.nodes.len() as u32,
            tri_base,
            pool_base,
            tmin,
            tmax,
            _p2: 0.0,
            _p3: 0.0,
        };
        let out = self.dispatch(&self.pipe_ray, uni, f, &probes, rays.len() * 12)?;
        Ok(rays
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let o = i * 12;
                if out[o + 7] <= 0.0 {
                    return None;
                }
                Some(MeshHit {
                    t: out[o + 3],
                    tri: (out[o + 11] as u32).saturating_sub(1),
                    pos: [out[o], out[o + 1], out[o + 2]],
                    n: [out[o + 4], out[o + 5], out[o + 6]],
                    emis: [out[o + 8], out[o + 9], out[o + 10]],
                })
            })
            .collect())
    }
}
