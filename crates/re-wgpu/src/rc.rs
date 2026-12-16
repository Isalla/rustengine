//! Radiance Cascades auf der GPU — WGSL-Spiegel des CPU-Kerns
//! `re_render::gi` (M6, Box 1).
//!
//! Der Treiber legt Szenen-Bytes und Kaskadenfeld als Storage-Buffer
//! an, verordnet den einen Compute-Kernel `cs_rc_update` je Zug Level
//! für Level vom grobsten abwärts (derselbe Speicher, disjunkte
//! Level-Bereiche — ein Lese-Schreib-Konflikt ist unmöglich) und
//! gibt das Kaskadenfeld per Readback zurück. Das Parity-Tor
//! (`tests/gi.rs`) vergleicht Tap für Tap gegen den CPU-Kern.
//! Compute-only ohne Hardware-RT — browser-tauglich unter den
//! downlevel-Limits derselben Doktrin wie der Deferred-Pfad.
//! Seit M17 Kasten 2 spiegelt der Treiber auch das Weltfenster des
//! Kerns (`run_anchored`): Szeneproben rechnen Fenster-Koordinate `k`
//! zu `k·ws + f`, Extinktion gilt pro Welt-Texel; das Vollfenster
//! `[0,0]·1` fällt bitgenau auf den M6-Pfad zurück.

use re_render::GfxError;

use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer};

const RC_SHADER: &str = include_str!("../rc.wgsl");

/// Arbeitsgruppen-Größe des Kernels — muss zu `@workgroup_size` in
/// `rc.wgsl` passen.
const WORKGROUP: u32 = 64;

/// Uniform-Block je Level-Verordnung — Feldfolge muss zu `RcParams`
/// in `rc.wgsl` passen: vier Words je Zeile, `ambient` als vec3 will
/// 16-Byte-Ausrichtung, also sechs Pad-Words davor und eines danach
/// (Größe 96 Bytes). Das Weltfenster (`fox`,`foy`,`ws`) entspricht den
/// Feldern `fenster`/`weite` des Kerns — Proben rechnen dort wie hier
/// Fenster-Koordinate `k` zu `k·ws + f`; `ws = 1`, `f = 0` ist bitgenau
/// das alte Vollbild.
#[repr(C)]
#[derive(Clone, Copy)]
struct RcUni {
    width: u32,
    height: u32,
    max_dim: u32,
    level: u32,
    n: u32,
    g: u32,
    step: u32,
    offs: u32,
    n1: u32,
    g1: u32,
    offs1: u32,
    is_last: u32,
    s: f32,
    doffs: u32,
    fox: f32,
    foy: f32,
    ws: f32,
    _pad1: f32,
    _pad2: f32,
    _pad3: f32,
    ambient: [f32; 3],
    _pad4: f32,
}

// Spiegel-Pflicht: 24 Words = 96 Bytes, Ambient bei Wort 20 — weicht
// das Rust-Layout von `RcParams` in `rc.wgsl` ab, kompiliert das nicht.
const _: () = assert!(std::mem::size_of::<RcUni>() == 96);
const _: () = assert!(std::mem::offset_of!(RcUni, ambient) == 80);

/// Kopfzeile des Kaskadenfelds: Float-Anfang und Größe je Level —
/// dieselbe Layout-Formel wie der Kern (`((y·g + x)·n + z)·3 + k`).
struct LevelSpan {
    offs_floats: u32,
    floats: usize,
    invocations: u32,
}

fn level_spans(
    cfg: &re_render::gi::RcConfig,
    max_dim: usize,
    levels: usize,
) -> (Vec<LevelSpan>, usize) {
    let mut spans = Vec::with_capacity(levels);
    let mut total = 0usize;
    for l in 0..levels {
        let g = re_render::gi::grid_dim(cfg, max_dim, l);
        let n = cfg.angles[l].max(1);
        let floats = g * g * n * 3;
        spans.push(LevelSpan {
            offs_floats: total as u32,
            floats,
            invocations: (g * g * n) as u32,
        });
        total += floats;
    }
    (spans, total)
}

/// RGBA-Bytes → u32-Packing (r | g<<8 | b<<16 | a<<24) — der
/// Szenenvertrag von `rc.wgsl`.
fn pack_scene(scene: &re_render::gi::RcScene) -> Vec<u32> {
    scene
        .rgba
        .iter()
        .map(|p| p[0] as u32 | (p[1] as u32) << 8 | (p[2] as u32) << 16 | (p[3] as u32) << 24)
        .collect()
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface), ein
/// Compute-Pipeline, Buffer nur je Lauf — das Tor ist ein
/// Referenzvergleich, kein Echtzeitpfad.
pub struct RcGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl RcGpu {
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
            label: Some("rc-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rc-shader"),
            source: wgpu::ShaderSource::Wgsl(RC_SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rc-bgl"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rc-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cs-rc"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cs_rc_update"),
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

    /// Die Kaskaden zu Ende rechen wie der Kern: Start bei Null,
    /// `iterations` Züge, je Zug eine Verordnung pro Level vom
    /// grobsten abwärts. Rückgabe levelweise — dieselbe Form wie
    /// `RcCascades::levels`, damit das Tor Tap für Tap vergleicht.
    /// Volles Bild (Fenster `[0,0]·1`) — bitgenau der M6-Pfad.
    pub fn run(
        &self,
        scene: &re_render::gi::RcScene,
        cfg: &re_render::gi::RcConfig,
        iterations: usize,
    ) -> Result<Vec<Vec<[f32; 3]>>, GfxError> {
        self.run_with(scene, cfg, iterations, [0.0, 0.0], 1.0)
    }

    /// Wie `run`, aber das Kaskadenraster spannt — Spiegel von
    /// `RcCascades::anchored` — ein Weltfenster der Kantenlänge
    /// `weite` bei `fenster` (Szenen-Norm) über den Szenenbildern auf.
    pub fn run_anchored(
        &self,
        scene: &re_render::gi::RcScene,
        cfg: &re_render::gi::RcConfig,
        iterations: usize,
        fenster: [f32; 2],
        weite: f32,
    ) -> Result<Vec<Vec<[f32; 3]>>, GfxError> {
        self.run_with(scene, cfg, iterations, fenster, weite)
    }

    fn run_with(
        &self,
        scene: &re_render::gi::RcScene,
        cfg: &re_render::gi::RcConfig,
        iterations: usize,
        fenster: [f32; 2],
        weite: f32,
    ) -> Result<Vec<Vec<[f32; 3]>>, GfxError> {
        use re_render::gi::{pixel_size, step_texels, RcCascades};
        if scene.width == 0 || scene.height == 0 || cfg.angles.is_empty() {
            return Err(GfxError::Device("leere Szene oder Konfiguration".into()));
        }
        // Der Kern selbst definiert die Levelzahl — über ihn läuft die
        // Layout-Rechnung, damit Treiber und Referenz nie auseinander-
        // laufen können.
        let probe = RcCascades::anchored(cfg.clone(), scene.width, scene.height, fenster, weite);
        let max_dim = probe.max_dim;
        let lc = probe.level_count();
        let (spans, total_floats) = level_spans(cfg, max_dim, lc);

        let px = pack_scene(scene);
        let scene_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rc-scene"),
            size: (px.len() * 4).max(4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&scene_buf, 0, pod_vec_bytes(&px));
        let zeros = vec![0u8; total_floats * 4];
        let cas_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rc-cascades"),
            size: (total_floats * 4).max(4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&cas_buf, 0, &zeros);
        drop(zeros);

        // Richtungstabelle aus dem Kern — der Shader darf kein eigenes
        // cos/sin berechnen: Vendor-Approximationen (BUG-002) weichen
        // um ulps ab und kippen die Gitterindex-Quantisierung auf die
        // Nachbarzelle. Bitgenau dieselben Werte wie `update_level`.
        let mut dir_floats: Vec<f32> = Vec::new();
        let mut doffs: Vec<u32> = Vec::with_capacity(lc);
        for l in 0..lc {
            doffs.push(dir_floats.len() as u32);
            let n = cfg.angles[l].max(1);
            for z in 0..n {
                let (dx, dy) = re_render::gi::direction(n, z);
                dir_floats.push(dx);
                dir_floats.push(dy);
            }
        }
        let dirs_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rc-dirs"),
            size: (dir_floats.len() * 4).max(4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&dirs_buf, 0, pod_vec_bytes(&dir_floats));

        // Uniform + Bindungsgruppe je Level (die Level unterscheiden
        // sich nur im Uniform — Szene und Feld sind gemeinsam).
        let mut unis = Vec::with_capacity(lc);
        let mut binds = Vec::with_capacity(lc);
        for l in 0..lc {
            let last = l + 1 == lc;
            let uni = RcUni {
                width: scene.width as u32,
                height: scene.height as u32,
                max_dim: max_dim as u32,
                level: l as u32,
                n: cfg.angles[l].max(1) as u32,
                g: re_render::gi::grid_dim(cfg, max_dim, l) as u32,
                step: step_texels(cfg, l) as u32,
                offs: spans[l].offs_floats,
                n1: if last {
                    1
                } else {
                    cfg.angles[l + 1].max(1) as u32
                },
                g1: if last {
                    1
                } else {
                    re_render::gi::grid_dim(cfg, max_dim, l + 1) as u32
                },
                offs1: if last { 0 } else { spans[l + 1].offs_floats },
                is_last: last as u32,
                s: pixel_size(cfg, l, max_dim),
                doffs: doffs[l],
                fox: fenster[0],
                foy: fenster[1],
                ws: weite,
                _pad1: 0.0,
                _pad2: 0.0,
                _pad3: 0.0,
                ambient: cfg.ambient,
                _pad4: 0.0,
            };
            let ub = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("rc-uni"),
                size: std::mem::size_of::<RcUni>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&ub, 0, pod_bytes(&uni));
            let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("rc-bind"),
                layout: &self.pipe.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: ub.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: scene_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: cas_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: dirs_buf.as_entire_binding(),
                    },
                ],
            });
            unis.push(ub);
            binds.push(bg);
        }

        // Alle Züge in einen Encoder: je Zug je Level (grob → fein)
        // eine Verordnung — dieselbe Reihenfolge wie der Kern.
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("rc-run"),
            });
        for _ in 0..iterations {
            for l in (0..lc).rev() {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("cs-rc"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.pipe);
                pass.set_bind_group(0, &binds[l], &[]);
                pass.dispatch_workgroups(spans[l].invocations.div_ceil(WORKGROUP), 1, 1);
            }
        }
        drop(unis);
        drop(binds);
        self.queue.submit([enc.finish()]);

        // Readback und Rücktrennung in levelweise Dreier-Vektoren.
        let bytes = readback_buffer(
            &self.device,
            &self.queue,
            &cas_buf,
            (total_floats * 4) as u64,
        )?;
        let floats: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_bits(u32::from_le_bytes([b[0], b[1], b[2], b[3]])))
            .collect();
        let mut out = Vec::with_capacity(lc);
        for sp in &spans {
            let f = &floats[sp.offs_floats as usize..sp.offs_floats as usize + sp.floats];
            out.push(f.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect());
        }
        Ok(out)
    }
}
