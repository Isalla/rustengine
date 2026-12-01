//! WGSL-Spiegel des Clipmap-Kerns — `clipmap.wgsl`, getrieben von
//! [`ClipGpu`] (M6, Box 3: Weltfeld + Oberflächen-Puffer).
//!
//! Zwei Compute-Pfade teilen den genähten Shader:
//! * [`ClipGpu::compose`] verkettet die Maschenfelder aller Quellen in
//!   EINEN u32-Puffer (Kind-Indizes beim Upload global nachgetragen),
//!   verordnet `cs_compose` über `levels · res³` Invocations und gibt
//!   das interleaved Feld (Distanz-Bits, Quellen-Id) je Level zurück.
//! * [`ClipGpu::gather`] schiebt die vom CPU-Kern gelieferten Sonden
//!   (Ort, Normale, Richtungsvektoren als DATUM — der Shader rechnet
//!   keine Transzendenten) durchs Level-0-Feld und liest die
//!   gesammelte Radiance je Sonde.
//!
//! Das Parity-Tor (`tests/clipmap.rs`) vergleicht die Komposition tap
//! für tap gegen `re_render::clipmap` und den Sammelzug Zug für Zug —
//! Compute-only, browser-tauglich, dieselbe Doktrin wie
//! [`crate::MeshDfGpu`].

use re_render::clipmap::{CacheCfg, CacheProbe, ClipCfg, Clipmap, GATHER_STEPS};
use re_render::meshdf::{MeshDF, NO_CHILD, V3};
use re_render::GfxError;

use crate::meshdf::pack_field;
use crate::{block_on, pod_bytes, readback_buffer};

// Genaeht aus clipmap.wgsl + meshdf_common.wgsl (build.rs) — die Suche
// ist einzige Quelle mit dem Mesh-DF-Pfad.
const CLIP_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/clipmap_stitched.wgsl"));

/// Arbeitsgruppen-Größe beider Kernel — muss zu `@workgroup_size` passen.
const WORKGROUP: u32 = 64;

/// Uniform der Komposition — Feldfolge muss zu `ClipCuni` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct ComposeUni {
    anchor: [f32; 4],
    meta: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<ComposeUni>() == 32);

/// Uniform des Sammelzugs — Feldfolge muss zu `ClipGuni` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct GatherUni {
    anchor_v: [f32; 4],
    params: [f32; 4],
    sky: [f32; 4],
    meta: [u32; 4],
}

const _: () = assert!(std::mem::size_of::<GatherUni>() == 64);

fn word_bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn float_bytes(vals: &[f32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz, zwei Pipelines mit
/// getrennten Bind-Gruppen (Gruppe 0 Komposition, Gruppe 1 Marsch).
pub struct ClipGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe_compose: wgpu::ComputePipeline,
    pipe_gather: wgpu::ComputePipeline,
}

impl ClipGpu {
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
            label: Some("clipmap-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("clipmap-shader"),
            source: wgpu::ShaderSource::Wgsl(CLIP_SHADER.into()),
        });
        let eintrag = |group: u32, binding: u32, ty: wgpu::BufferBindingType| {
            (
                group,
                wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            )
        };
        let bgl = |label: &str, entries: &[(u32, wgpu::BindGroupLayoutEntry)]| {
            let mut v: Vec<wgpu::BindGroupLayoutEntry> = entries.iter().map(|(_, e)| *e).collect();
            v.sort_by_key(|e| e.binding);
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &v,
            })
        };
        let ro = wgpu::BufferBindingType::Storage { read_only: true };
        let rw = wgpu::BufferBindingType::Storage { read_only: false };
        let bgl_c = bgl(
            "clipmap-bgl-compose",
            &[
                eintrag(0, 0, wgpu::BufferBindingType::Uniform),
                eintrag(0, 1, ro),
                eintrag(0, 2, ro),
                eintrag(0, 3, rw),
            ],
        );
        let bgl_g = bgl(
            "clipmap-bgl-gather",
            &[
                eintrag(1, 0, wgpu::BufferBindingType::Uniform),
                eintrag(1, 1, ro),
                eintrag(1, 2, ro),
                eintrag(1, 3, ro),
                eintrag(1, 4, rw),
            ],
        );
        let layout = |label: &str, groups: [Option<&wgpu::BindGroupLayout>; 2]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &groups,
                immediate_size: 0,
            })
        };
        let lay_c = layout("clipmap-layout-compose", [Some(&bgl_c), None]);
        let lay_g = layout("clipmap-layout-gather", [None, Some(&bgl_g)]);
        let pipe = |layout: &wgpu::PipelineLayout, entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let pipe_compose = pipe(&lay_c, "cs_compose");
        let pipe_gather = pipe(&lay_g, "cs_gather");
        Ok(Self {
            device,
            queue,
            instance,
            pipe_compose,
            pipe_gather,
        })
    }

    fn buffer(&self, label: &str, bytes: &[u8], extra: wgpu::BufferUsages) -> wgpu::Buffer {
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (bytes.len() as u64).max(4),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | extra,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buf, 0, bytes);
        buf
    }

    /// Das Weltfeld um `anchor` — Spiegelfassung von
    /// [`Clipmap::compose`]. Liefert je Level die Distanzen (f32) und
    /// Quellen-Ids im Zeilenmajor-Layout des Kerns.
    pub fn compose(
        &self,
        anchor: V3,
        cfg: ClipCfg,
        sources: &[(&MeshDF, V3)],
    ) -> Result<(Vec<f32>, Vec<u32>), GfxError> {
        cfg.check();
        let res = cfg.res as usize;
        let per = res * res * res;
        let total = per * cfg.levels as usize;
        // Verkettung: je Quelle Wortoffset merken, Kind-Indizes der
        // Knoten (Wörter 22/23 je Knoten) global nachtragen.
        let mut field: Vec<u32> = Vec::new();
        let mut srcs: Vec<u32> = Vec::with_capacity(sources.len() * 8);
        for (df, at) in sources {
            let (words, tri_base, pool_base) = pack_field(df);
            let node_base = (field.len() / 24) as u32;
            let word_base = field.len() as u32;
            let mut words = words;
            for n in 0..df.nodes.len() {
                for w in [22usize, 23] {
                    let i = n * 24 + w;
                    if words[i] != NO_CHILD {
                        words[i] += node_base;
                    }
                }
            }
            field.extend_from_slice(&words);
            srcs.extend_from_slice(&[
                tri_base + word_base,
                pool_base + word_base,
                node_base,
                0,
                at[0].to_bits(),
                at[1].to_bits(),
                at[2].to_bits(),
                0,
            ]);
        }
        let uni = ComposeUni {
            anchor: [anchor[0], anchor[1], anchor[2], cfg.voxel0],
            meta: [cfg.levels, cfg.res, sources.len() as u32, 0],
        };
        let ub = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clip-c-uni"),
            size: std::mem::size_of::<ComposeUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&ub, 0, pod_bytes(&uni));
        let fb = self.buffer(
            "clip-c-field",
            &word_bytes(&field),
            wgpu::BufferUsages::empty(),
        );
        let sb = self.buffer(
            "clip-c-srcs",
            &word_bytes(&srcs),
            wgpu::BufferUsages::empty(),
        );
        let ob = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clip-c-out"),
            size: (total * 2 * 4).max(4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clip-c-bind"),
            layout: &self.pipe_compose.get_bind_group_layout(0),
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
                    resource: sb.as_entire_binding(),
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
                label: Some("clip-c-run"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cs-compose"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipe_compose);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(total as u32 / WORKGROUP + 1, 1, 1);
        }
        self.queue.submit([enc.finish()]);
        let bytes = readback_buffer(
            &self.device,
            &self.queue,
            &ob,
            (total * 2 * 4).max(4) as u64,
        )?;
        let words: Vec<u32> = bytes
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let mut dist = Vec::with_capacity(total);
        let mut ids = Vec::with_capacity(total);
        for w in words.chunks_exact(2) {
            dist.push(f32::from_bits(w[0]));
            ids.push(w[1]);
        }
        Ok((dist, ids))
    }

    /// Der Sammelzug — Spiegelfassung von [`re_render::clipmap::bake_cache`]
    /// über das Level-0-Feld von `cm`. Die Sonden (und damit alle
    /// Richtungsvektoren) liefert der CPU-Kern; zurück kommt je Sonde
    /// die gesammelte Radiance.
    pub fn gather(
        &self,
        cm: &Clipmap,
        emis: &[V3],
        cfg: &CacheCfg,
        sky: V3,
        probes: &[CacheProbe],
    ) -> Result<Vec<V3>, GfxError> {
        let res = cm.cfg.res;
        let v0 = cm.cfg.voxel0;
        // Level-0-Feld interleaved (Distanz-Bits, Id).
        let mut l0: Vec<u32> = Vec::with_capacity(cm.dist[0].len() * 2);
        for (d, id) in cm.dist[0].iter().zip(&cm.ids[0]) {
            l0.extend_from_slice(&[d.to_bits(), *id]);
        }
        let mut pb: Vec<f32> = Vec::new();
        for pr in probes {
            pb.extend_from_slice(&[pr.pos[0], pr.pos[1], pr.pos[2], 0.0]);
            pb.extend_from_slice(&[pr.n[0], pr.n[1], pr.n[2], 0.0]);
            for d in &pr.dirs {
                pb.extend_from_slice(&[d[0], d[1], d[2], 0.0]);
            }
        }
        let eb: Vec<f32> = emis.iter().flat_map(|e| [e[0], e[1], e[2], 0.0]).collect();
        let uni = GatherUni {
            anchor_v: [cm.anchor[0], cm.anchor[1], cm.anchor[2], v0],
            params: [
                v0 * 0.5,
                cfg.gather_max,
                res as f32 * 0.5,
                1.0 / cfg.k_dirs as f32,
            ],
            sky: [sky[0], sky[1], sky[2], 0.0],
            meta: [res, cfg.k_dirs as u32, probes.len() as u32, GATHER_STEPS],
        };
        let ub = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clip-g-uni"),
            size: std::mem::size_of::<GatherUni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&ub, 0, pod_bytes(&uni));
        let lb = self.buffer("clip-g-l0", &word_bytes(&l0), wgpu::BufferUsages::empty());
        let pbuf = self.buffer(
            "clip-g-probes",
            &float_bytes(&pb),
            wgpu::BufferUsages::empty(),
        );
        let ebuf = self.buffer(
            "clip-g-emis",
            &float_bytes(&eb),
            wgpu::BufferUsages::empty(),
        );
        let n = probes.len();
        let ob = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("clip-g-out"),
            size: (n * 16).max(4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clip-g-bind"),
            layout: &self.pipe_gather.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: ub.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: ebuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: pbuf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: ob.as_entire_binding(),
                },
            ],
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("clip-g-run"),
            });
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cs-gather"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipe_gather);
            pass.set_bind_group(1, &bg, &[]);
            pass.dispatch_workgroups(n.div_ceil(WORKGROUP as usize) as u32, 1, 1);
        }
        self.queue.submit([enc.finish()]);
        let bytes = readback_buffer(&self.device, &self.queue, &ob, (n * 16).max(4) as u64)?;
        let vals: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
            .collect();
        Ok(vals.chunks_exact(4).map(|c| [c[0], c[1], c[2]]).collect())
    }
}
