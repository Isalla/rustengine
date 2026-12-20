//! Film-Kästchen auf der GPU — WGSL-Spiegel des CPU-Kerns
//! [`re_render::film`] (M18 Kiste 6).
//!
//! Sechs Compute-Pfade (`film.wgsl`): Blooms Zelt-Kreuz als zwei
//! Dispatches (`cs_bloomh`, `cs_bloomv`), Tiefenunschärfe (`cs_schaerfe`),
//! Bewegungsunschärfe (`cs_zug`), der Kantenauftritt (`cs_korn`) und
//! der FXAA-Boden (`cs_fxaa`). Jeder Pfad liest, was der Kern setzen
//! würde, und antwortet Zug für Zug dieselben Texel — Passivierung
//! und Fokalebene bleiben bitgleich, weil beide Seiten denselben
//! Durchgriff gehen. Ein einziges Eingabelager je Durchgang
//! (downlevel-genügig), compute-only, eigene headless-Gerätesätze —
//! dieselbe Doktrin wie `vsm.rs`.

use re_render::film::Bild;
use re_render::GfxError;

use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer};

const FILM_SHADER: &str = include_str!("../film.wgsl");

/// Arbeitsgruppen-Kanten — müssen zu `@workgroup_size(8, 8)` passen.
const WG: u32 = 8;

/// Uniform-Block — Feldfolge muss zu `FilmUni` in `film.wgsl` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct FilmUni {
    breite: u32,
    hohe: u32,
    rand: u32,
    pad0: u32,
    schwelle: f32,
    staeke: f32,
    fokus: f32,
    skala: f32,
    stoerung: f32,
    korn: f32,
    aberration: f32,
    saat: u32,
}

// Spiegel-Pflicht: 48 Bytes.
const _: () = assert!(std::mem::size_of::<FilmUni>() == 48);

fn nulluni(breite: u32, hohe: u32) -> FilmUni {
    FilmUni {
        breite,
        hohe,
        rand: 0,
        pad0: 0,
        schwelle: 0.0,
        staeke: 0.0,
        fokus: 0.0,
        skala: 0.0,
        stoerung: 0.0,
        korn: 0.0,
        aberration: 0.0,
        saat: 0,
    }
}

fn rgb_worte(bild: &Bild) -> Vec<f32> {
    let mut v = Vec::with_capacity(bild.texel.len() * 3);
    for c in &bild.texel {
        v.extend_from_slice(c);
    }
    v
}

fn aus_bild(breite: u32, hohe: u32, worte: Vec<f32>) -> Bild {
    let texel = worte.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
    Bild {
        breite,
        hohe,
        texel,
    }
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface).
pub struct FilmGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipes: [wgpu::ComputePipeline; 6],
}

impl FilmGpu {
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
            label: Some("film-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("film-shader"),
            source: wgpu::ShaderSource::Wgsl(FILM_SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("film-bgl"),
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
            label: Some("film-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let names = [
            "cs_bloomh",
            "cs_bloomv",
            "cs_schaerfe",
            "cs_zug",
            "cs_korn",
            "cs_fxaa",
        ];
        let mut pipes = Vec::with_capacity(6);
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
        let pipes: [wgpu::ComputePipeline; 6] = pipes.try_into().expect("sechs Pipelines");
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

    /// Ein Durchgang: Uniform + Lager hinein, RGB-Ausgabe heraus.
    fn durchgang(
        &self,
        pipeline: &wgpu::ComputePipeline,
        uni: &FilmUni,
        daten: &[f32],
        n_px: usize,
    ) -> Result<Vec<f32>, GfxError> {
        let uni_buf = self.buffer("film-uni", 48, true, false, true)?;
        self.queue.write_buffer(&uni_buf, 0, pod_bytes(uni));
        let daten_buf = self.buffer("film-daten", (daten.len() * 4) as u64, true, false, false)?;
        self.queue.write_buffer(&daten_buf, 0, pod_vec_bytes(daten));
        let aus_buf = self.buffer("film-aus", (n_px * 3 * 4) as u64, false, true, false)?;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("film-bind"),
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
                    label: Some("d-film"),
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

    /// Bloom: Zelt-Kreuz über Leuchtpass, verstärkt aufs Original —
    /// Zug für Zug wie [`re_render::film::bloom`].
    pub fn bloom(
        &self,
        bild: &Bild,
        schwelle: f32,
        rand: u32,
        staeke: f32,
    ) -> Result<Bild, GfxError> {
        let uni = FilmUni {
            rand,
            schwelle,
            staeke,
            ..nulluni(bild.breite, bild.hohe)
        };
        let rgb = rgb_worte(bild);
        let n = bild.texel.len();
        let zw = self.durchgang(&self.pipes[0], &uni, &rgb, n)?;
        let mut daten = rgb;
        daten.extend_from_slice(&zw);
        let worte = self.durchgang(&self.pipes[1], &uni, &daten, n)?;
        Ok(aus_bild(bild.breite, bild.hohe, worte))
    }

    /// Tiefenunschärfe gegen eine Tiefenrampe.
    pub fn schaerfe(
        &self,
        bild: &Bild,
        tiefe: &[f32],
        fokus: f32,
        skala: f32,
        max_rand: u32,
    ) -> Result<Bild, GfxError> {
        if tiefe.len() != bild.texel.len() {
            return Err(GfxError::Device(format!(
                "film-gpu: Tiefe hat {} Worte, erwartet {}",
                tiefe.len(),
                bild.texel.len()
            )));
        }
        let uni = FilmUni {
            rand: max_rand,
            fokus,
            skala,
            ..nulluni(bild.breite, bild.hohe)
        };
        let mut daten = rgb_worte(bild);
        daten.extend_from_slice(tiefe);
        let n = bild.texel.len();
        let worte = self.durchgang(&self.pipes[2], &uni, &daten, n)?;
        Ok(aus_bild(bild.breite, bild.hohe, worte))
    }

    /// Bewegungsunschärfe entlang eines Geschwindigkeitsfeldes.
    pub fn zug(&self, bild: &Bild, gesch: &[[f32; 2]], schritte: u32) -> Result<Bild, GfxError> {
        if gesch.len() != bild.texel.len() {
            return Err(GfxError::Device(format!(
                "film-gpu: Geschwindigkeit hat {} Worte, erwartet {}",
                gesch.len(),
                bild.texel.len()
            )));
        }
        let uni = FilmUni {
            rand: schritte,
            ..nulluni(bild.breite, bild.hohe)
        };
        let mut daten = rgb_worte(bild);
        for v in gesch {
            daten.extend_from_slice(v);
        }
        let n = bild.texel.len();
        let worte = self.durchgang(&self.pipes[3], &uni, &daten, n)?;
        Ok(aus_bild(bild.breite, bild.hohe, worte))
    }

    /// Kantenauftritt: Aberration, Vignette, Korn.
    pub fn korn(
        &self,
        bild: &Bild,
        stoerung: f32,
        korn: f32,
        saat: u32,
        aberration: f32,
    ) -> Result<Bild, GfxError> {
        let uni = FilmUni {
            stoerung,
            korn,
            aberration,
            saat,
            ..nulluni(bild.breite, bild.hohe)
        };
        let n = bild.texel.len();
        let worte = self.durchgang(&self.pipes[4], &uni, &rgb_worte(bild), n)?;
        Ok(aus_bild(bild.breite, bild.hohe, worte))
    }

    /// Der FXAA-Boden.
    pub fn fxaa(&self, bild: &Bild) -> Result<Bild, GfxError> {
        let uni = nulluni(bild.breite, bild.hohe);
        let n = bild.texel.len();
        let worte = self.durchgang(&self.pipes[5], &uni, &rgb_worte(bild), n)?;
        Ok(aus_bild(bild.breite, bild.hohe, worte))
    }
}
