//! WGSL-Spiegel des Brechungs-Abtasters — `brechung.wgsl`, getrieben
//! von [`BrechungGpu`] (M25, Kiste 1: die Szene unter dem Wasser).
//!
//! Ein Compute-Pfad: [`BrechungGpu::brechung`] schiebt Sonden
//! (Oberflächennormale, Wasserhöhe, Einfallskosinus je Sonde, fünf
//! f32 dicht gepackt) samt Optik-Uniform aufs Gerät und liest je
//! Sonde sechs f32 zurück (Versatz x/z, Fresnel, Durchlässigkeit
//! rot/grün/blau). Das Parity-Tor (`tests/brechung.rs`) vergleicht
//! gegen den CPU-Kern (`re_render::brechung`): ebene Normale und
//! Nulltiefe treffen BITGENAU (die Brüche sind dort Identitäten),
//! geneigte Sonden sitzen innerhalb der FMA-Ulps — dieselbe Doktrin
//! wie [`crate::MeerGpu`]. Compute-only, browser-tauglich.

use re_render::GfxError;

use crate::{block_on, readback_buffer};

const BRECHUNG_SHADER: &str = include_str!("../brechung.wgsl");

/// Arbeitsgruppen-Größe des Kernels — muss zu `@workgroup_size` passen.
const WORKGROUP: u32 = 64;

/// Uniform des Abtasters — Feldfolge muss zu `Uni` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct Uni {
    anzahl: u32,
    rot: f32,
    gruen: f32,
    blau: f32,
    truebung: f32,
}

/// Eine Sonde: Oberflächennormale, Wasserhöhe, Einfallskosinus.
#[derive(Clone, Copy, Debug)]
pub struct Sonden {
    /// Oberflächennormale (y ist das Lot) — muss kein Einheitsvektor
    /// sein, der Kern und der Spiegel normieren.
    pub normale: [f32; 3],
    /// Wasserhöhe über dem Grund (Meter).
    pub tiefe: f32,
    /// Kosinus des Blickwinkels gegen das Lot (0.02..=1).
    pub cos: f32,
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz, eine Pipeline.
pub struct BrechungGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl BrechungGpu {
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
            label: Some("brechung-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("brechung-shader"),
            source: wgpu::ShaderSource::Wgsl(BRECHUNG_SHADER.into()),
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("brechung-pipe"),
            layout: None,
            module: &module,
            entry_point: Some("cs_brechung"),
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

    /// Die Sonden durch [`re_render::brechung`] schieben — Spiegelfassung
    /// mit identischer Rechnung. `optik` trägt die Extinktion und die
    /// Trübung; die Rückgabe listet je Sonde sechs f32: Versatz x,
    /// Versatz z, Fresnel, Durchlässigkeit rot/grün/blau.
    pub fn brechung(
        &self,
        optik: &re_render::brechung::BrechungOptik,
        orte: &[Sonden],
    ) -> Result<Vec<f32>, GfxError> {
        if orte.is_empty() {
            return Ok(Vec::new());
        }
        let mut bytes = Vec::with_capacity(orte.len() * 20);
        for s in orte {
            for w in s.normale.iter().chain([s.tiefe, s.cos].iter()) {
                bytes.extend_from_slice(&w.to_le_bytes());
            }
        }
        let uni = Uni {
            anzahl: orte.len() as u32,
            rot: optik.rot,
            gruen: optik.gruen,
            blau: optik.blau,
            truebung: optik.truebung,
        };
        let b_uni = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brechung-uni"),
            size: std::mem::size_of::<Uni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&b_uni, 0, crate::pod_bytes(&uni));
        let b_orte = self.speicher("brechung-orte", &bytes);
        let groesse = (orte.len() * 6 * 4) as u64;
        let b_out = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("brechung-out"),
            size: groesse,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brechung-bg"),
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
                label: Some("brechung-enc"),
            });
        {
            let mut kp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("brechung-pass"),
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
