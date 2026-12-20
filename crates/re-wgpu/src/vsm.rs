//! Virtuelle Schattenkarte auf der GPU — WGSL-Spiegel der
//! zustandslosen Stücke des CPU-Kerns [`re_render::vsm`] (M18 Kiste 5:
//! Adressierung und Seiten-PCF).
//!
//! Ein Compute-Pass (`cs_vsm`) liest Seiten-Tabelle und Depth-Pool,
//! wie der Kern sie gestellt hat, und antwortet je Anfrage Wort für
//! Wort dieselbe Spur (Platz, Kachel-Texel) und dieselbe Sichtbarkeit
//! (kachelbegrenzter 3×3-PCF). Der Einzug mit seiner LRU-Reihenfolge
//! bleibt Sache des Kerns — die GPU produziert nur, was der Kern
//! befohlen hat. Ein einziges Eingabelager (Anfragen, Tabellenwörter,
//! Pool-Depths — downlevel-genügig) und zwei Ausgänge, compute-only,
//! downlevel-Limits — dieselbe Doktrin wie `glanz.rs` (Browser
//! inklusive).

use re_render::vsm::{Seitentabelle, VirtuelleKarte, VERLETZT};
use re_render::GfxError;

use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer};

const VSM_SHADER: &str = include_str!("../vsm.wgsl");

/// Arbeitsgruppen-Kante — muss zu `@workgroup_size(64)` in `vsm.wgsl`
/// passen.
const WG: u32 = 64;

/// Uniform-Block — Feldfolge muss zu `VsmUni` in `vsm.wgsl` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct VsmUni {
    seite: u32,
    rand: u32,
    kanten: u32,
    anzahl: u32,
}

// Spiegel-Pflicht: 16 Bytes — weicht das Rust-Layout von `VsmUni` ab,
// melden die Nägel Alarm.
const _: () = assert!(std::mem::size_of::<VsmUni>() == 16);

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface).
pub struct VsmGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe: wgpu::ComputePipeline,
}

impl VsmGpu {
    /// Adapter ohne Surface (Software-Adapter inklusive) — Err, wenn
    /// keine GPU erreichbar ist; die Tests überspringen dann.
    pub fn neu() -> Result<Self, GfxError> {
        let instance = wgpu::Instance::default();
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|e| GfxError::Device(format!("adapter: {e}")))?;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("vsm-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vsm-shader"),
            source: wgpu::ShaderSource::Wgsl(VSM_SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vsm-bgl"),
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
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vsm-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("cs_vsm"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("cs_vsm"),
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

    fn buffer(
        &self,
        label: &str,
        bytes: u64,
        dst: bool,
        src: bool,
        uniform: bool,
    ) -> Result<wgpu::Buffer, GfxError> {
        let mut usage = wgpu::BufferUsages::empty();
        if dst {
            usage |= wgpu::BufferUsages::COPY_DST;
        }
        if src {
            usage |= wgpu::BufferUsages::COPY_SRC;
        }
        usage |= if uniform {
            wgpu::BufferUsages::UNIFORM
        } else {
            wgpu::BufferUsages::STORAGE
        };
        Ok(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes.max(4), // leere Puffer verbietet wgpu
            usage,
            mapped_at_creation: false,
        }))
    }

    /// Den Kern nachrechnen: je Anfrage `(uv.x, uv.y, referenz)` die
    /// Spur (Platz, Kachel-Texel) und die Sichtbarkeit. Die Tabellen-
    /// und Poolgrößen müssen zur Karte passen — sonst Err, kein Raten.
    /// Die Spur gibt der Kern als `(VERLETZT, 0, 0)` zurück, wenn die
    /// Seite nicht gestellt war.
    pub fn spiegel(
        &self,
        karte: &VirtuelleKarte,
        tabelle: &Seitentabelle,
        pool: &[f32],
        anfragen: &[[f32; 3]],
    ) -> Result<(Vec<f32>, Vec<[u32; 3]>), GfxError> {
        karte
            .pruefen()
            .map_err(|e| GfxError::Device(e.replace("vsm: ", "vsm-gpu: ")))?;
        if tabelle.platz.len() != karte.virtuelle_seiten() {
            return Err(GfxError::Device(format!(
                "vsm-gpu: Tabelle hat {} Worte, erwartet {}",
                tabelle.platz.len(),
                karte.virtuelle_seiten()
            )));
        }
        if pool.len() != karte.pool_texel() {
            return Err(GfxError::Device(format!(
                "vsm-gpu: Pool hat {} Texel, erwartet {}",
                pool.len(),
                karte.pool_texel()
            )));
        }
        let n = anfragen.len();
        let uni = VsmUni {
            seite: karte.seite,
            rand: karte.rand,
            kanten: karte.kanten,
            anzahl: n as u32,
        };
        // Ein Lager: Anfragen, dann die Tabellenwörter (-1 = unverletzt),
        // dann die Pool-Depths.
        let mut daten: Vec<f32> = Vec::with_capacity(3 * n + tabelle.platz.len() + pool.len());
        for a in anfragen {
            daten.extend_from_slice(a);
        }
        for &p in &tabelle.platz {
            daten.push(if p == VERLETZT { -1.0 } else { p as f32 });
        }
        daten.extend_from_slice(pool);
        let uni_buf = self.buffer(
            "vsm-uni",
            std::mem::size_of::<VsmUni>() as u64,
            true,
            false,
            true,
        )?;
        self.queue.write_buffer(&uni_buf, 0, pod_bytes(&uni));
        let daten_buf = self.buffer("vsm-daten", (daten.len() * 4) as u64, true, false, false)?;
        self.queue
            .write_buffer(&daten_buf, 0, pod_vec_bytes(&daten));
        let sicht_buf = self.buffer("vsm-sicht", (n * 4) as u64, false, true, false)?;
        let spur_buf = self.buffer("vsm-spur", (n * 3 * 4) as u64, false, true, false)?;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vsm-bind"),
            layout: &self.pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: daten_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: sicht_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: spur_buf.as_entire_binding(),
                },
            ],
        });
        {
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("d-vsm"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&self.pipe);
                cp.set_bind_group(0, &bind, &[]);
                cp.dispatch_workgroups(n.div_ceil(WG as usize) as u32, 1, 1);
            }
            self.queue.submit(std::iter::once(enc.finish()));
        }
        let roh = readback_buffer(&self.device, &self.queue, &sicht_buf, (n * 4) as u64)?;
        let mut sicht = vec![0.0f32; n];
        for (slot, byte) in sicht.iter_mut().zip(roh.chunks_exact(4)) {
            *slot = f32::from_le_bytes(byte.try_into().unwrap());
        }
        let roh = readback_buffer(&self.device, &self.queue, &spur_buf, (n * 3 * 4) as u64)?;
        let mut worte = vec![0.0f32; n * 3];
        for (slot, byte) in worte.iter_mut().zip(roh.chunks_exact(4)) {
            *slot = f32::from_le_bytes(byte.try_into().unwrap());
        }
        let mut spur = vec![[0u32; 3]; n];
        for (k, wort) in spur.iter_mut().zip(worte.chunks_exact(3)) {
            k[0] = if wort[0] < 0.0 {
                VERLETZT
            } else {
                wort[0] as u32
            };
            k[1] = wort[1] as u32;
            k[2] = wort[2] as u32;
        }
        Ok((sicht, spur))
    }
}
