//! Beläge auf der GPU — WGSL-Spiegel des CPU-Kerns
//! [`re_render::belag`] (M18 Kiste 7).
//!
//! Zwei Compute-Pfade (`belag.wgsl`): `cs_deckung` schreibt die
//! Deckungs-Karte eines Wurfs (Kantenblende, Muster, Frische — Zug
//! für Zug wie [`re_render::belag::deckung_karte`]), `cs_abzug`
//! mischt den Wurf in die Albedo (bitgleicher Durchgriff, wo die
//! Deckung null ruht — Localität und Fugen-Gefälle bleiben auf beiden
//! Seiten dasselbe Wort). Ein einziges Eingabelager je Durchgang
//! (downlevel-genügig), compute-only, eigene headless-Gerätesätze —
//! dieselbe Doktrin wie `film.rs`.

use re_render::belag::{Abdruck, Art, Wand};
use re_render::GfxError;

use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer};

const BELAG_SHADER: &str = include_str!("../belag.wgsl");

/// Arbeitsgruppen-Kanten — müssen zu `@workgroup_size(8, 8)` passen.
const WG: u32 = 8;

/// Uniform-Block — Feldfolge muss zu `BelagUni` in `belag.wgsl`
/// passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct BelagUni {
    breite: u32,
    hohe: u32,
    rand: u32,
    teilung: u32,
    mitx: u32,
    mity: u32,
    art: u32,
    saat: u32,
    tiefe: f32,
    staeke: f32,
    frisch: f32,
    pad1: f32,
}

// Spiegel-Pflicht: 48 Bytes.
const _: () = assert!(std::mem::size_of::<BelagUni>() == 48);

fn art_zahl(a: Art) -> u32 {
    match a {
        Art::Blut => 0,
        Art::Russ => 1,
        Art::Spray => 2,
    }
}

fn uni_fuer(wand: &Wand, d: &Abdruck, teilung: u32, staeke: f32) -> BelagUni {
    BelagUni {
        breite: wand.breite,
        hohe: wand.hohe,
        rand: d.rand,
        teilung,
        mitx: d.mittelpunkt.0,
        mity: d.mittelpunkt.1,
        art: art_zahl(d.art),
        saat: d.saat,
        tiefe: d.tiefe,
        staeke,
        frisch: d.frisch(), // dieselbe Formel, vom Kern vorgeleistet
        pad1: 0.0,
    }
}

fn daten_worte(wand: &Wand) -> Vec<f32> {
    let mut v = Vec::with_capacity(wand.albedo.len() * 4);
    for c in &wand.albedo {
        v.extend_from_slice(c);
    }
    v.extend_from_slice(&wand.tiefe);
    v
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface).
pub struct BelagGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipes: [wgpu::ComputePipeline; 2],
}

impl BelagGpu {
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
            label: Some("belag-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("belag-shader"),
            source: wgpu::ShaderSource::Wgsl(BELAG_SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("belag-bgl"),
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
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("belag-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let names = ["cs_deckung", "cs_abzug"];
        let mut pipes = Vec::with_capacity(2);
        for name in names {
            pipes.push(
                device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    cache: None,
                }),
            );
        }
        let pipes: [wgpu::ComputePipeline; 2] = pipes.try_into().expect("zwei Pipelines");
        Ok(Self {
            device,
            queue,
            instance,
            pipes,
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

    /// Ein Durchgang: Uniform + Lager hinein, `3n` Worte heraus.
    fn durchgang(
        &self,
        pipeline: &wgpu::ComputePipeline,
        uni: &BelagUni,
        daten: &[f32],
        n_px: usize,
    ) -> Result<Vec<f32>, GfxError> {
        let uni_buf = self.buffer("belag-uni", 48, true, false, true)?;
        self.queue.write_buffer(&uni_buf, 0, pod_bytes(uni));
        let daten_buf = self.buffer("belag-daten", (daten.len() * 4) as u64, true, false, false)?;
        self.queue.write_buffer(&daten_buf, 0, pod_vec_bytes(daten));
        let aus_buf = self.buffer("belag-aus", (n_px * 3 * 4) as u64, false, true, false)?;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("belag-bind"),
            layout: &pipeline.get_bind_group_layout(0),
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
                    resource: aus_buf.as_entire_binding(),
                },
            ],
        });
        {
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("d-belag"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(pipeline);
                cp.set_bind_group(0, &bind, &[]);
                cp.dispatch_workgroups(uni.breite.div_ceil(WG), uni.hohe.div_ceil(WG), 1);
            }
            self.queue.submit(std::iter::once(enc.finish()));
        }
        let roh = readback_buffer(&self.device, &self.queue, &aus_buf, (n_px * 3 * 4) as u64)?;
        let mut worte = vec![0.0f32; n_px * 3];
        for (slot, byte) in worte.iter_mut().zip(roh.chunks_exact(4)) {
            *slot = f32::from_le_bytes(byte.try_into().unwrap());
        }
        Ok(worte)
    }

    /// Die Deckungs-Karte eines Wurfs — Zug für Zug wie
    /// [`re_render::belag::deckung_karte`] (Kern-Ausgabe gegen Kanal 0).
    pub fn deckung(&self, wand: &Wand, d: &Abdruck, teilung: u32) -> Result<Vec<f32>, GfxError> {
        let uni = uni_fuer(wand, d, teilung, 0.0);
        let n = wand.albedo.len();
        let worte = self.durchgang(&self.pipes[0], &uni, &daten_worte(wand), n)?;
        Ok((0..n).map(|i| worte[i * 3]).collect())
    }

    /// Den Wurf in die Albedo mischen — Zug für Zug wie
    /// [`re_render::belag::abziehen`]; die Tiefe wandert unverändert
    /// durch (der Pass mischt nur die Farbe).
    pub fn abzug(
        &self,
        wand: &Wand,
        d: &Abdruck,
        staeke: f32,
        teilung: u32,
    ) -> Result<Wand, GfxError> {
        let uni = uni_fuer(wand, d, teilung, staeke);
        let n = wand.albedo.len();
        let worte = self.durchgang(&self.pipes[1], &uni, &daten_worte(wand), n)?;
        let albedo = worte.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
        Ok(Wand {
            breite: wand.breite,
            hohe: wand.hohe,
            albedo,
            tiefe: wand.tiefe.clone(),
        })
    }
}
