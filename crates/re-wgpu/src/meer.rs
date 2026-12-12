//! WGSL-Spiegel des See-Abtasters — `meer.wgsl`, getrieben von
//! [`MeerGpu`] (M14, Kasten 4b: das scrollende Spektralblatt).
//!
//! Ein Compute-Pfad: [`MeerGpu::abtasten`] schiebt die vom CPU-Kern
//! (`re_render::ocean`) geleerte Kachel und einen Schwung Sonden
//! (Weltstellen als vec2 f32) aufs Gerät und liest die Höhen tap für
//! tap zurück. Das Parity-Tor (`tests/meer.rs`) vergleicht gegen den
//! CPU-Kern: auf dem Gitter bit-exakt (mix-Form bei Faktor 0 ist die
//! Identität), abseits des Gitters innerhalb der FMA-Ulps — dieselbe
//! Doktrin wie [`crate::ClipGpu`]. Compute-only, browser-tauglich.

use re_render::GfxError;

use crate::{block_on, pod_bytes, readback_buffer};

const MEER_SHADER: &str = include_str!("../meer.wgsl");

/// Arbeitsgruppen-Größe des Kernels — muss zu `@workgroup_size` passen.
const WORKGROUP: u32 = 64;

/// Uniform des Abtasters — Feldfolge muss zu `Uni` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct Uni {
    kanten: i32,
    anzahl: u32,
    laenge: f32,
    sx: f32,
    sz: f32,
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz, eine Pipeline.
pub struct MeerGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl MeerGpu {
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
            label: Some("meer-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("meer-shader"),
            source: wgpu::ShaderSource::Wgsl(MEER_SHADER.into()),
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("meer-pipe"),
            layout: None,
            module: &module,
            entry_point: Some("cs_abtasten"),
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

    fn speicher(&self, label: &str, bytes: &[u8], extra: wgpu::BufferUsages) -> wgpu::Buffer {
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: (bytes.len() as u64).max(4),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | extra,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&buf, 0, bytes);
        buf
    }

    /// Die Sonden `orte` (Weltstellen in Metern) durch das Blatt
    /// [`abtasten`](re_render::ocean::abtasten) schieben — Spiegelfassung
    /// mit identischer Rechnung. `feld` ist die Kachel (kanten² f32,
    /// zeilenweise), `schiebung` der Schiebevektor des Blattes.
    pub fn abtasten(
        &self,
        feld: &[f32],
        kanten: u32,
        laenge: f32,
        schiebung: (f32, f32),
        orte: &[[f32; 2]],
    ) -> Result<Vec<f32>, GfxError> {
        if kanten < 2 || kanten & kanten.saturating_sub(1) != 0 {
            return Err(GfxError::Device(format!(
                "meer: Kantenlaenge {kanten} keine Zweierpotenz >= 2"
            )));
        }
        if feld.len() != (kanten * kanten) as usize {
            return Err(GfxError::Device(format!(
                "meer: {} Hohen passen nicht zur {}x{}-Kachel",
                feld.len(),
                kanten,
                kanten
            )));
        }
        if orte.is_empty() {
            return Ok(Vec::new());
        }
        let bytes = bytemuck_orte(orte);
        let uni = Uni {
            kanten: kanten as i32,
            anzahl: orte.len() as u32,
            laenge,
            sx: schiebung.0,
            sz: schiebung.1,
        };
        let b_uni = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meer-uni"),
            size: std::mem::size_of::<Uni>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&b_uni, 0, pod_bytes(&uni));
        let b_feld = self.speicher(
            "meer-feld",
            bytemuck_feld(feld),
            wgpu::BufferUsages::empty(),
        );
        let b_orte = self.speicher("meer-orte", &bytes, wgpu::BufferUsages::empty());
        let groesse = (orte.len() * 4) as u64;
        let b_out = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meer-out"),
            size: groesse,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meer-bg"),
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
                label: Some("meer-enc"),
            });
        {
            let mut kp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("meer-pass"),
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

/// f32-Feld als Bytes (dicht, keine Padding-Lücken).
fn bytemuck_feld(werte: &[f32]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(werte.as_ptr() as *const u8, std::mem::size_of_val(werte)) }
}

/// Sondenliste als Bytes — [f32; 2] ist dicht und repr(C)-artig.
fn bytemuck_orte(orte: &[[f32; 2]]) -> Vec<u8> {
    orte.iter()
        .flat_map(|p| p[0].to_le_bytes().into_iter().chain(p[1].to_le_bytes()))
        .collect()
}
