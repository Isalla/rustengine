//! WGSL-Spiegel der Wolkenverformung — `wolkenform.wgsl`, getrieben
//! von [`WolkenformGpu`] (Wolkenkasten, erster Schlag: Wind formt die
//! Decke).
//!
//! Ein Compute-Pfad: [`WolkenformGpu::bild`] schiebt Sonden (Welt-
//! punkt x/y/z, drei f32) samt Wind-, Schicht- und Wirbel-Uniform aufs
//! Gerät und liest je Sonde neun f32 zurück (Feldpunkt x/z, Drall,
//! Loch, Auge, Trichter, Bedeckung, Bedeckung roh, Dichte). Das
//! Parity-Tor (`tests/wolkenform.rs`) vergleicht gegen den CPU-Kern
//! (`re_render::wolkenform`): ruhige Sonden treffen BITGENAU,
//! gestürmte sitzen innerhalb der FMA-Ulps — dieselbe Doktrin wie
//! [`crate::BrechungGpu`]. Compute-only, browser-tauglich.

use re_render::backend::GfxError;
use re_render::clouds::CloudLayer;
use re_render::wolkenform::Wolkenwind;

use crate::{block_on, pod_bytes, readback_buffer};

const WOLKENFORM_SHADER: &str = include_str!("../wolkenform.wgsl");

/// Arbeitsgruppen-Größe des Kernels — muss zu `@workgroup_size` passen.
const WORKGROUP: u32 = 64;

/// Uniform des Verformers — Feldfolge muss zu `Uni` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct Uni {
    anzahl: u32,
    samen: u32,
    flag: u32,
    pad0: u32,
    wx: f32,
    wz: f32,
    zeit: f32,
    zieh: f32,
    streckung: f32,
    risse: f32,
    scale: f32,
    coverage: f32,
    dichte: f32,
    base: f32,
    top: f32,
    band: f32,
    staerke: f32,
    radius: f32,
    auge_l: f32,
    trichter_l: f32,
    kernx: f32,
    kernz: f32,
    pad1: f32,
    pad2: f32,
}

/// Eine Sonde: der Weltpunkt, dessen Wolkenbild der Spiegel malt.
#[derive(Clone, Copy, Debug)]
pub struct WolkenSonde {
    /// Punkt-x (m).
    pub x: f32,
    /// Punkt-y (m) — Höhe in der Schicht.
    pub y: f32,
    /// Punkt-z (m).
    pub z: f32,
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz, eine Pipeline.
pub struct WolkenformGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl WolkenformGpu {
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
            label: Some("wolkenform-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wolkenform-shader"),
            source: wgpu::ShaderSource::Wgsl(WOLKENFORM_SHADER.into()),
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("wolkenform-pipe"),
            layout: None,
            module: &module,
            entry_point: Some("cs_wolkenform"),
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

    /// Die Sonden durch [`re_render::wolkenform::wolken_bild`] schieben —
    /// Spiegelfassung mit identischer Rechnung. `wind` trägt Wind, Zeit,
    /// Zug, Streckung, Risse und optional den Wirbel; `schicht` die
    /// Hülle. Die Rückgabe listet je Sonde neun f32: Feld-x, Feld-z,
    /// Drall, Loch, Auge, Trichter, Bedeckung, Bedeckung roh, Dichte.
    pub fn bild(
        &self,
        wind: &Wolkenwind,
        schicht: &CloudLayer,
        orte: &[WolkenSonde],
    ) -> Result<Vec<f32>, GfxError> {
        if orte.is_empty() {
            return Ok(Vec::new());
        }
        let mut bytes = Vec::with_capacity(orte.len() * 12);
        for s in orte {
            for v in [s.x, s.y, s.z] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        let wirbel = wind.wirbel;
        let uni = Uni {
            anzahl: orte.len() as u32,
            samen: schicht.seed,
            flag: u32::from(wirbel.is_some()),
            pad0: 0,
            wx: wind.wx,
            wz: wind.wz,
            zeit: wind.zeit as f32,
            zieh: wind.zieh,
            streckung: wind.streckung,
            risse: wind.risse,
            scale: schicht.scale,
            coverage: schicht.coverage,
            dichte: schicht.density,
            base: schicht.base_y,
            top: schicht.top_y,
            band: schicht.band,
            staerke: wirbel.map_or(0.0, |w| w.staerke),
            radius: wirbel.map_or(1.0, |w| w.radius),
            auge_l: wirbel.map_or(0.0, |w| w.auge),
            trichter_l: wirbel.map_or(0.0, |w| w.trichter),
            kernx: wirbel.map_or(0.0, |w| w.x),
            kernz: wirbel.map_or(0.0, |w| w.z),
            pad1: 0.0,
            pad2: 0.0,
        };
        let b_uni = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wolkenform-uni"),
            size: std::mem::size_of::<Uni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&b_uni, 0, pod_bytes(&uni));
        let b_orte = self.speicher("wolkenform-orte", &bytes);
        let groesse = (orte.len() * 9 * 4) as u64;
        let b_out = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wolkenform-out"),
            size: groesse,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wolkenform-bg"),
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
                label: Some("wolkenform-enc"),
            });
        {
            let mut kp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("wolkenform-pass"),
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
