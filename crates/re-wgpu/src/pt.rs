//! Treiber für den Path-Tracer-Spiegel `pt.wgsl` (M7 Box 1).
//!
//! Bildet den CPU-Kern `re_render::pt` Zug für Zug ab: eine
//! Compute-Pipeline, deren Kernel je Aufruf einen progressiven Pass
//! rechnet und das laufende Mittel im Storage-Feld weiterführt. Der
//! Treiber schiebt Kameras, Himmel und Suchkonditionen als Datum im
//! Uniform nach — der Shader leitet nichts davon selbst ab. Wie beim
//! SDF-Treiber: eigener headless-Gerätesatz, Buffer nur je Lauf; das
//! Tor ist der Referenzvergleich, kein Echtzeitpfad.

use crate::sdf::pack_prims;
use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer, GfxError};
use re_render::pt::{PtCam, PtCfg, PtScene, PT_OFF};
use re_render::sdf::SdfScene;

const PT_SHADER: &str = include_str!(concat!(env!("OUT_DIR"), "/pt_stitched.wgsl"));

/// Uniform-Spiegel zu `struct PtParams` in `pt.wgsl`. Die Feldnamen
/// n_prims … ambient verlangt der genähte SDF-Kern; der Rest gehört
/// dem Tracer.
#[repr(C)]
#[derive(Clone, Copy)]
struct PtUni {
    n_prims: u32,
    n_pixels: u32,
    max_steps: u32,
    n_dirs: u32,
    pass_no: u32,
    seed: u32,
    max_depth: u32,
    w: u32,
    eps_hit: f32,
    eps_step: f32,
    tmax: f32,
    pt_off: f32,
    ambient: [f32; 3],
    _pad0: f32,
    cam_pos: [f32; 4],
    cam_right: [f32; 4],
    cam_up: [f32; 4],
    cam_fwd: [f32; 4],
}

// Spiegel-Pflicht: 32 Words = 128 Bytes, Ambient bei Wort 12, Kamera
// ab Wort 16 — weicht das Rust-Layout ab, kompiliert das nicht.
const _: () = assert!(std::mem::size_of::<PtUni>() == 128);
const _: () = assert!(std::mem::offset_of!(PtUni, ambient) == 48);
const _: () = assert!(std::mem::offset_of!(PtUni, cam_pos) == 64);

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface), ein
/// Compute-Pipeline-Zweig — Pässe werden auf demselben Ausgabefeld
/// fortgeschaltet.
pub struct PtGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl PtGpu {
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
            label: Some("pt-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("pt-shader"),
            source: wgpu::ShaderSource::Wgsl(PT_SHADER.into()),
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
            label: Some("pt-bgl"),
            entries: &[
                eintrag(0, wgpu::BufferBindingType::Uniform),
                eintrag(1, wgpu::BufferBindingType::Storage { read_only: true }),
                eintrag(2, wgpu::BufferBindingType::Storage { read_only: true }),
                eintrag(3, wgpu::BufferBindingType::Storage { read_only: false }),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("pt-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cs-pt-pass"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cs_pt_pass"),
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

    /// `passes` progressive Durchgänge über der Szene; liefert das
    /// accumulierte Mittel je Pixel (3 × `w*h` Fließkommas) — vergleichbar
    /// mit `PtAccum::rgb` derselben Passzahl. Konditionen und Albedo
    /// kommen aus der Szene selbst — ein Datenträger, kein Argumentwald.
    pub fn render(
        &self,
        sc: &PtScene,
        cam: &PtCam,
        w: u32,
        h: u32,
        passes: u32,
    ) -> Result<Vec<f32>, GfxError> {
        if passes == 0 || w == 0 || h == 0 {
            return Err(GfxError::Device("leere Verordnung".into()));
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
            "pt-uni",
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            std::mem::size_of::<PtUni>() / 4,
        );
        let pb = make(
            "pt-prims",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            prims.len(),
        );
        let ab = make(
            "pt-albedo",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            alb.len(),
        );
        let ob = make(
            "pt-out",
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            npix * 4,
        );
        self.queue.write_buffer(&pb, 0, pod_vec_bytes(&prims));
        self.queue.write_buffer(&ab, 0, pod_vec_bytes(&alb));
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pt-bind"),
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
                    resource: ab.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: ob.as_entire_binding(),
                },
            ],
        });
        for pass_no in 1..=passes {
            let uni = uni_for(sc.sdf, cam, &sc.cfg, w, npix as u32, pass_no);
            self.queue.write_buffer(&ub, 0, pod_bytes(&uni));
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("pt-pass"),
                });
            {
                let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("pt-pass"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&self.pipe);
                cp.set_bind_group(0, &bg, &[]);
                cp.dispatch_workgroups((npix as u32).div_ceil(64), 1, 1);
            }
            self.queue.submit(std::iter::once(enc.finish()));
        }
        let bytes = readback_buffer(&self.device, &self.queue, &ob, (npix * 16) as u64)?;
        let words: Vec<f32> = bytes
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let mut rgb = Vec::with_capacity(npix * 3);
        for i in 0..npix {
            rgb.extend_from_slice(&[words[i * 4], words[i * 4 + 1], words[i * 4 + 2]]);
        }
        Ok(rgb)
    }
}

/// Uniform-Satz für Pass `pass_no`.
fn uni_for(
    scene: &SdfScene,
    cam: &PtCam,
    cfg: &PtCfg,
    w: u32,
    n_pixels: u32,
    pass_no: u32,
) -> PtUni {
    PtUni {
        n_prims: scene.prims.len() as u32,
        n_pixels,
        max_steps: cfg.max_steps,
        n_dirs: 0,
        pass_no,
        seed: cfg.seed,
        max_depth: cfg.max_depth,
        w,
        eps_hit: cfg.eps_hit,
        eps_step: cfg.eps_step,
        tmax: cfg.tmax,
        pt_off: PT_OFF,
        ambient: cfg.sky,
        _pad0: 0.0,
        cam_pos: [cam.pos[0], cam.pos[1], cam.pos[2], cam.pxscale],
        cam_right: [cam.right[0], cam.right[1], cam.right[2], 0.0],
        cam_up: [cam.up[0], cam.up[1], cam.up[2], 0.0],
        cam_fwd: [cam.fwd[0], cam.fwd[1], cam.fwd[2], 0.0],
    }
}
