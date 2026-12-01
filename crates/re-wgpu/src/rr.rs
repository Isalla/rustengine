//! Treiber für den Rekonstruktor-Spiegel `rr.wgsl` (M7 Box 2).
//!
//! Bildet den CPU-Kern `re_render::rr` Zug für Zug ab: ein
//! Führungs-Kernel (`cs_rr_guide`) schreibt je Pixel den Ersttreffer
//! des Kamerastrahls, dann schiebt ein Stufen-Kernel (`cs_rr_level`)
//! die À-Trous-Kette — Stufe für Stufe mit Doppel-Puffer in den zwei
//! Hälften eines `pix`-Feldes, exakt wie der Swap des Kerns. Wie beim
//! Path-Tracer-Treiber: eigener headless-Gerätesatz, Buffer nur je
//! Lauf; das Tor ist der Referenzvergleich, kein Echtzeitpfad.

use crate::sdf::pack_prims;
use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer, GfxError};
use re_render::pt::{PtAccum, PtCam, PtScene};
use re_render::rr::RrCfg;

const RR_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/rr_stitched.wgsl"));

/// Uniform-Spiegel zu `struct RrParams` in `rr.wgsl`. Die Felder
/// n_prims … ambient verlangt der genähte SDF-Kern; der Rest gehört
/// dem Rekonstruktor.
#[repr(C)]
#[derive(Clone, Copy)]
struct RrUni {
    n_prims: u32,
    n_pixels: u32,
    w: u32,
    h: u32,
    max_steps: u32,
    n_dirs: u32,
    level: u32,
    pass_no: u32,
    eps_hit: f32,
    eps_step: f32,
    tmax: f32,
    seed: u32,
    sn2: f32,
    sp2: f32,
    sa2: f32,
    tau0: f32,
    flr: f32,
    _pad1: f32,
    _pad2: f32,
    _pad3: f32,
    ambient: [f32; 3],
    _pad4: f32,
    cam_pos: [f32; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    cam_fwd: [f32; 4],
}

// Spiegel-Pflicht: 40 Words = 160 Bytes, Kameras ab Wort 24 — weicht
// das Rust-Layout ab, kompiliert das nicht.
const _: () = assert!(std::mem::size_of::<RrUni>() == 160);
const _: () = assert!(std::mem::offset_of!(RrUni, cam_pos) == 96);

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface), zwei
/// Compute-Zweige (Führung, Stufe).
pub struct RrGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe_guide: wgpu::ComputePipeline,
    pipe_level: wgpu::ComputePipeline,
}

impl RrGpu {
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
            label: Some("rr-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rr-shader"),
            source: wgpu::ShaderSource::Wgsl(RR_SHADER.into()),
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
        let ro = wgpu::BufferBindingType::Storage { read_only: true };
        let rw = wgpu::BufferBindingType::Storage { read_only: false };
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("rr-bgl"),
            entries: &[
                eintrag(0, wgpu::BufferBindingType::Uniform),
                eintrag(1, ro),
                eintrag(2, ro),
                eintrag(3, rw),
                eintrag(4, rw),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("rr-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe_guide = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cs-rr-guide"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cs_rr_guide"),
            compilation_options: Default::default(),
            cache: None,
        });
        let pipe_level = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cs-rr-level"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cs_rr_level"),
            compilation_options: Default::default(),
            cache: None,
        });
        Ok(Self {
            device,
            queue,
            instance,
            pipe_guide,
            pipe_level,
        })
    }

    /// Eine Rekonstruktion: entrauscht den Fortschritt `acc` des
    /// Path-Tracers — Breite, Höhe und Passzahl (`acc.n`, woraus die
    /// Filterstärke `1/sqrt(pass)` folgt) liest der Treiber aus dem
    /// Akkumulator selbst. Führung aus dem SDF-Feld (derselbe
    /// Pass-Jitter wie `PtAccum::pass`), dann `cfg.levels`
    /// À-Trous-Stufen. Liefert das gefilterte Bild (interleaved RGB)
    /// — vergleichbar mit `re_render::rr::reconstruct`.
    pub fn render(
        &self,
        sc: &PtScene,
        cam: &PtCam,
        acc: &PtAccum,
        cfg: &RrCfg,
    ) -> Result<Vec<f32>, GfxError> {
        let (w, h, pass_no, noisy) = (acc.w, acc.h, acc.n, &acc.rgb[..]);
        if pass_no == 0 || w == 0 || h == 0 {
            return Err(GfxError::Device("kein Fortschritt zum Entrauschen".into()));
        }
        if !(1..=16).contains(&cfg.levels) {
            return Err(GfxError::Device("Stufenzahl außerhalb 1..=16".into()));
        }
        if noisy.len() != (w * h) as usize * 3 {
            return Err(GfxError::Device("Rauschbild != Pixelzahl".into()));
        }
        if sc.albedo.len() != sc.sdf.prims.len() {
            return Err(GfxError::Device("Albedo-Tabelle != Primitivzahl".into()));
        }
        let npix = (w * h) as usize;
        let prims = pack_prims(sc.sdf);
        let mut alb: Vec<f32> = Vec::with_capacity(sc.albedo.len() * 4);
        for a in sc.albedo {
            alb.extend_from_slice(&[a[0], a[1], a[2], 0.0]);
        }
        let make = |label: &str, usage: wgpu::BufferUsages, floats: usize| {
            self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (floats * 4).max(4) as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let ub = make(
            "rr-uni",
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            std::mem::size_of::<RrUni>() / 4,
        );
        let pb = make(
            "rr-prims",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            prims.len(),
        );
        let ab = make(
            "rr-albedo",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            alb.len(),
        );
        let gb = make("rr-guide", wgpu::BufferUsages::STORAGE, npix * 12);
        // Doppel-Puffer: zwei Bildhälften à npix vec4 in einem Feld —
        // das Downlevel-Limit kennt nur vier Storage-Buffer je Stufe.
        let pix = make(
            "rr-pix",
            wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            npix * 8,
        );
        self.queue.write_buffer(&pb, 0, pod_vec_bytes(&prims));
        self.queue.write_buffer(&ab, 0, pod_vec_bytes(&alb));
        // Rauschbild als vec4-Feld packen (rgb + Brache) und in
        // Hälfte 0 legen — das dichte Bildformat des Spiegels.
        let mut nbv: Vec<f32> = Vec::with_capacity(npix * 4);
        for i in 0..npix {
            nbv.extend_from_slice(&[noisy[i * 3], noisy[i * 3 + 1], noisy[i * 3 + 2], 0.0]);
        }
        self.queue.write_buffer(&pix, 0, pod_vec_bytes(&nbv));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("rr-bind"),
            layout: &self.pipe_level.get_bind_group_layout(0),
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
                    resource: ab.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: gb.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: pix.as_entire_binding(),
                },
            ],
        });
        let dispatch = |pipe: &wgpu::ComputePipeline, uni: &RrUni, label: &str| {
            self.queue.write_buffer(&ub, 0, pod_bytes(uni));
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some(label) });
            {
                let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(label),
                    timestamp_writes: None,
                });
                cp.set_pipeline(pipe);
                cp.set_bind_group(0, &bg, &[]);
                cp.dispatch_workgroups((npix as u32).div_ceil(64), 1, 1);
            }
            self.queue.submit(std::iter::once(enc.finish()));
        };
        // Führung: ein Durchgang (Stufe 0 genügt als Uniform-Rumpf).
        dispatch(
            &self.pipe_guide,
            &uni_for(sc, cam, cfg, w, h, pass_no, 0),
            "rr-guide",
        );
        // À-Trous-Kette: Stufe für Stufe, Doppel-Puffer im Shader.
        for k in 0..cfg.levels {
            dispatch(
                &self.pipe_level,
                &uni_for(sc, cam, cfg, w, h, pass_no, k),
                "rr-level",
            );
        }
        // Das Endfeld sitzt je nach Stufenzahl in Hälfte 1 (ungerade
        // Ketten) oder Hälfte 0 — genau wie der Swap des Kerns.
        let half = (cfg.levels & 1) as usize;
        let bytes = readback_buffer(&self.device, &self.queue, &pix, (npix * 32) as u64)?;
        let words: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let base = half * npix * 4;
        let mut rgb = Vec::with_capacity(npix * 3);
        for i in 0..npix {
            rgb.extend_from_slice(&[
                words[base + i * 4],
                words[base + i * 4 + 1],
                words[base + i * 4 + 2],
            ]);
        }
        Ok(rgb)
    }
}

/// Uniform-Satz für Stufe `level`.
fn uni_for(
    sc: &PtScene,
    cam: &PtCam,
    cfg: &RrCfg,
    w: u32,
    h: u32,
    pass_no: u32,
    level: u32,
) -> RrUni {
    RrUni {
        n_prims: sc.sdf.prims.len() as u32,
        n_pixels: w * h,
        w,
        h,
        max_steps: sc.cfg.max_steps,
        n_dirs: 0,
        level,
        pass_no,
        eps_hit: sc.cfg.eps_hit,
        eps_step: sc.cfg.eps_step,
        tmax: sc.cfg.tmax,
        seed: sc.cfg.seed,
        sn2: cfg.sn2,
        sp2: cfg.sp2,
        sa2: cfg.sa2,
        tau0: cfg.tau0,
        flr: cfg.floor,
        _pad1: 0.0,
        _pad2: 0.0,
        _pad3: 0.0,
        ambient: sc.cfg.sky,
        _pad4: 0.0,
        cam_pos: [cam.pos[0], cam.pos[1], cam.pos[2], cam.pxscale],
        cam_right: [cam.right[0], cam.right[1], cam.right[2], 0.0],
        cam_up: [cam.up[0], cam.up[1], cam.up[2], 0.0],
        cam_fwd: [cam.fwd[0], cam.fwd[1], cam.fwd[2], 0.0],
    }
}
