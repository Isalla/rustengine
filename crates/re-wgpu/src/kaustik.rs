//! WGSL-Spiegel der Kaustiken — `kaustik.wgsl`, getrieben von
//! [`KaustikGpu`] (M25 Kiste 2: das Sonnenmuster auf dem Grund).
//!
//! Ein Compute-Pfad: [`KaustikGpu::boden`] schiebt das Höhenblatt
//! (f32, kanten²), Uniform (Kanten, Länge, Schiebung, Optik) und
//! Sonden (x, z, tiefe; drei f32) aufs Gerät und liest je Sonde vier
//! f32 zurück (Helligkeit, Farbe r/g/b). Das Parity-Tor
//! (`tests/kaustik.rs`) vergleicht gegen den CPU-Kern
//! (`re_render::kaustik`): ruhige Blätter treffen BITGENAU, krause
//! sitzen innerhalb der FMA-Ulps — dieselbe Doktrin wie
//! [`crate::BrechungGpu`]. Compute-only, browser-tauglich.

use re_render::backend::GfxError;
use re_render::brechung::BrechungOptik;

use crate::{block_on, pod_bytes, readback_buffer};

const KAUSTIK_SHADER: &str = include_str!("../kaustik.wgsl");

/// Arbeitsgruppen-Größe des Kernels — muss zu `@workgroup_size` passen.
const WORKGROUP: u32 = 64;

/// Uniform des Kaustik-Kerns — Feldfolge muss zu `Uni` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct Uni {
    anzahl: u32,
    kanten: i32,
    laenge: f32,
    sx: f32,
    sz: f32,
    rot: f32,
    gruen: f32,
    blau: f32,
    truebung: f32,
}

/// Eine Sonde: Grundstelle (x, z) und die Wasserhöhe darüber (tiefe).
#[derive(Clone, Copy, Debug)]
pub struct KaustikSonde {
    /// Grund-x (m).
    pub x: f32,
    /// Grund-z (m).
    pub z: f32,
    /// Wassertiefe über dem Punkt (m).
    pub tiefe: f32,
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz, eine Pipeline.
pub struct KaustikGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl KaustikGpu {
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
            label: Some("kaustik-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("kaustik-shader"),
            source: wgpu::ShaderSource::Wgsl(KAUSTIK_SHADER.into()),
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("kaustik-pipe"),
            layout: None,
            module: &module,
            entry_point: Some("cs_kaustik"),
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

    /// Die Sonden durch [`re_render::kaustik::kaustik_boden`] schieben —
    /// Spiegelfassung mit identischer Rechnung. `feld` ist das
    /// f32-Höhenblatt (kanten² Werte, zeilenweise), `kanten`/`laenge`
    /// beschreiben die Kachel, `schiebung` den Scrollvektor des
    /// Blattes, `optik` die Klarheit des Wassers. Die Rückgabe listet
    /// je Sonde vier f32: Helligkeit, Farbe rot/grün/blau.
    pub fn boden(
        &self,
        feld: &[f32],
        kanten: u32,
        laenge: f32,
        schiebung: (f32, f32),
        optik: &BrechungOptik,
        orte: &[KaustikSonde],
    ) -> Result<Vec<f32>, GfxError> {
        if kanten < 2 || kanten & kanten.saturating_sub(1) != 0 {
            return Err(GfxError::Device(format!(
                "kaustik: Kantenlaenge {kanten} keine Zweierpotenz >= 2"
            )));
        }
        if feld.len() != (kanten * kanten) as usize {
            return Err(GfxError::Device(format!(
                "kaustik: {} Werte passen nicht zur {}x{}-Kachel",
                feld.len(),
                kanten,
                kanten
            )));
        }
        if orte.is_empty() {
            return Ok(Vec::new());
        }
        // Die Kern-Waechter gelten auch auf dem Geraet: die Optik muss
        // sitzengelassen werden koennen, ehe der Kernel rechnet.
        optik.pruefe("kaustik").map_err(GfxError::Device)?;
        // array<vec3<f32>> im Storage-Raum hat 16 Byte Schrittweite —
        // das vierte Wort ist Polster.
        let mut bytes = Vec::with_capacity(orte.len() * 16);
        for s in orte {
            for v in [s.x, s.z, s.tiefe, 0.0] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let uni = Uni {
            anzahl: orte.len() as u32,
            kanten: kanten as i32,
            laenge,
            sx: schiebung.0,
            sz: schiebung.1,
            rot: optik.rot,
            gruen: optik.gruen,
            blau: optik.blau,
            truebung: optik.truebung,
        };
        let b_uni = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kaustik-uni"),
            size: std::mem::size_of::<Uni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&b_uni, 0, pod_bytes(&uni));
        let mut feld_bytes = Vec::with_capacity(feld.len() * 4);
        for w in feld {
            feld_bytes.extend_from_slice(&w.to_le_bytes());
        }
        let b_feld = self.speicher("kaustik-feld", &feld_bytes);
        let b_orte = self.speicher("kaustik-orte", &bytes);
        let groesse = (orte.len() * 4 * 4) as u64;
        let b_out = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("kaustik-out"),
            size: groesse,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("kaustik-bg"),
            layout: &self.pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: b_uni.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: b_feld.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: b_orte.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: b_out.as_entire_binding(),
                },
            ],
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("kaustik-enc"),
            });
        {
            let mut kp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("kaustik-pass"),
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
