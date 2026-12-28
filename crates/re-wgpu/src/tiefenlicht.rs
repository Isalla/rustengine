//! WGSL-Spiegel des Tiefenlichts — `tiefenlicht.wgsl`, getrieben von
//! [`TiefenlichtGpu`] (M25 Kiste 3: Extinktion und Tiefen-Gefälle).
//!
//! Ein Compute-Pfad: [`TiefenlichtGpu::blick`] schiebt Uniform
//! (Kameratiefe, Optik) und Sonden (Blick x/y/z, Strecke; vier f32)
//! aufs Gerät und liest je Sonde zwölf f32 zurück (Fenster, Dämpfung
//! r/g/b, Umgebung r/g/b, Haut r/g/b, zwei Polsterwörter). Das
//! Parity-Tor (`tests/tiefenlicht.rs`) vergleicht gegen den CPU-Kern
//! (`re_render::tiefenlicht`): saubere Achs-Sonden treffen BITGENAU,
//! wilde Richtungen sitzen innerhalb der FMA-Ulps — dieselbe Doktrin
//! wie [`crate::KaustikGpu`]. Compute-only, browser-tauglich.

use re_render::backend::GfxError;
use re_render::brechung::BrechungOptik;

use crate::{block_on, pod_bytes, readback_buffer};

const TIEFENLICHT_SHADER: &str = include_str!("../tiefenlicht.wgsl");

/// Arbeitsgruppen-Größe des Kernels — muss zu `@workgroup_size` passen.
const WORKGROUP: u32 = 64;

/// Uniform des Tiefenlicht-Kerns — Feldfolge muss zu `Uni` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct Uni {
    anzahl: u32,
    polster: u32,
    kameratiefe: f32,
    rot: f32,
    gruen: f32,
    blau: f32,
    truebung: f32,
    polster2: f32,
}

/// Eine Sonde: Blickrichtung `[x,y,z]` mit y als Lot und die Distanz
/// zum getroffenen Grund in Metern.
#[derive(Clone, Copy, Debug)]
pub struct TiefenSonde {
    /// Blick-x.
    pub blick_x: f32,
    /// Blick-y (Lot, nach oben positiv).
    pub blick_y: f32,
    /// Blick-z.
    pub blick_z: f32,
    /// Strecke zum Grund (m).
    pub strecke: f32,
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz, eine Pipeline.
pub struct TiefenlichtGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl TiefenlichtGpu {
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
            label: Some("tiefenlicht-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tiefenlicht-shader"),
            source: wgpu::ShaderSource::Wgsl(TIEFENLICHT_SHADER.into()),
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("tiefenlicht-pipe"),
            layout: None,
            module: &module,
            entry_point: Some("cs_tiefenlicht"),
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

    fn speicher(&self, label: &str, bytes: &[u8]) -> wgpu::Buffer {
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (bytes.len() as u64).max(4),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buf, 0, bytes);
        buf
    }

    /// Die Sonden durch [`re_render::tiefenlicht::tiefen_blick`]
    /// schieben — Spiegelfassung mit identischer Rechnung. `tiefe`
    /// ist die Wassertiefe der Kamera (m), `optik` dieselbe Klarheit,
    /// die den CPU-Kern regiert. Die Rückgabe listet je Sonde zwölf
    /// f32: Fenster, Dämpfung r/g/b, Umgebung r/g/b, Haut r/g/b und
    /// zwei Polsterwörter.
    pub fn blick(
        &self,
        tiefe: f32,
        optik: &BrechungOptik,
        orte: &[TiefenSonde],
    ) -> Result<Vec<f32>, GfxError> {
        if orte.is_empty() {
            return Ok(Vec::new());
        }
        // Die Kern-Waechter gelten auch auf dem Geraet: Optik und
        // Kameratiefe muessen sitzen, ehe der Kernel rechnet.
        optik.pruefe("tiefenlicht").map_err(GfxError::Device)?;
        if !re_render::tiefenlicht::kamera_zulaessig(tiefe) {
            return Err(GfxError::Device(format!(
                "tiefenlicht: Kameratiefe {tiefe} ausser Erlaubnis"
            )));
        }
        let mut bytes = Vec::with_capacity(orte.len() * 16);
        for s in orte {
            if !(s.blick_x.is_finite()
                && s.blick_y.is_finite()
                && s.blick_z.is_finite()
                && s.strecke.is_finite())
                || s.blick_x * s.blick_x + s.blick_y * s.blick_y + s.blick_z * s.blick_z == 0.0
            {
                return Err(GfxError::Device(
                    "tiefenlicht: Blickrichtung nicht endlich oder Nullvektor".into(),
                ));
            }
            for v in [s.blick_x, s.blick_y, s.blick_z, s.strecke] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let uni = Uni {
            anzahl: orte.len() as u32,
            polster: 0,
            kameratiefe: tiefe,
            rot: optik.rot,
            gruen: optik.gruen,
            blau: optik.blau,
            truebung: optik.truebung,
            polster2: 0.0,
        };
        let b_uni = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tiefenlicht-uni"),
            size: std::mem::size_of::<Uni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&b_uni, 0, pod_bytes(&uni));
        let b_orte = self.speicher("tiefenlicht-orte", &bytes);
        let groesse = (orte.len() * 12 * 4) as u64;
        let b_out = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("tiefenlicht-out"),
            size: groesse,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tiefenlicht-bg"),
            layout: &self.pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: b_uni.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: b_orte.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: b_out.as_entire_binding(),
                },
            ],
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("tiefenlicht-enc"),
            });
        {
            let mut kp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("tiefenlicht-pass"),
                timestamp_writes: None,
            });
            kp.set_pipeline(&self.pipe);
            kp.set_bind_group(0, &bg, &[]);
            kp.dispatch_workgroups(orte.len().div_ceil(WORKGROUP as usize) as u32, 1, 1);
        }
        self.queue.submit([enc.finish()]);
        let roh = readback_buffer(&self.device, &self.queue, &b_out, groesse)?;
        Ok(roh
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect())
    }
}
