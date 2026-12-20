//! Screen-Space-Glanz auf der GPU — WGSL-Spiegel des CPU-Kerns
//! [`re_render::glanz`] (M18 Kiste 3: Spiegelung, Streuung, weiche
//! Umgebungsverdeckung).
//!
//! Zwei Compute-Pipelines in einem Shader-Modul: `cs_glantz` tritt
//! den Reflexionsmarsch (Modus 0 = Spiegelung, Modus 1 = Streuung mit
//! PCG-Versatz), `cs_daempfen` die Scheiben-Taster der Dämpfung —
//! jeweils Zug um Zug dieselbe Spur wie der Kern (festgelegte
//! Reihenfolge, vorberechnete Wörter, nächste Texel). Die Parity-Tore
//! (`tests/glanz.rs`) vergleichen gegen den CPU-Kern. Compute-only,
//! Puffer ein/aus, downlevel-Limits — dieselbe Doktrin wie
//! `godrays.rs` (Browser inklusive).

use re_render::glanz::{Dmpfung, Glanz, Szenefeld};
use re_render::GfxError;

use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer};

const GLANZ_SHADER: &str = include_str!("../glanz.wgsl");

/// Arbeitsgruppen-Kante — muss zu `@workgroup_size(8, 8)` in
/// `glanz.wgsl` passen.
const WG: u32 = 8;

/// Uniform-Block des Marsches — Feldfolge muss zu `GlanzUni` in
/// `glanz.wgsl` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct GlanzUni {
    breit: u32,
    hohe: u32,
    schritte: u32,
    modus: u32,
    samen: u32,
    _pad: u32,
    nah: f32,
    fern: f32,
    tangens: f32,
    format: f32,
    weite: f32,
    spreizung: f32,
    dicke: f32,
}

// Spiegel-Pflicht: 52 Bytes — weicht das Rust-Layout von `GlanzUni`
// in glanz.wgsl ab, melden die Nägel Alarm.
const _: () = assert!(std::mem::size_of::<GlanzUni>() == 52);
const _: () = assert!(std::mem::offset_of!(GlanzUni, nah) == 24);
const _: () = assert!(std::mem::offset_of!(GlanzUni, dicke) == 48);

/// Uniform-Block der Dämpfung — Feldfolge muss zu `DmpUni` in
/// `glanz.wgsl` passen.
#[repr(C)]
#[derive(Clone, Copy)]
struct DmpUni {
    breit: u32,
    hohe: u32,
    stiche: u32,
    samen: u32,
    nah: f32,
    fern: f32,
    tangens: f32,
    format: f32,
    radius: f32,
    staerke: f32,
}

const _: () = assert!(std::mem::size_of::<DmpUni>() == 40);
const _: () = assert!(std::mem::offset_of!(DmpUni, radius) == 32);

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface), zwei
/// Compute-Pipelines — die Tore sind Referenzvergleiche, kein
/// Echtzeitpfad.
pub struct GlanzGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pipe_marsch: wgpu::ComputePipeline,
    pipe_daempfen: wgpu::ComputePipeline,
}

/// Bindungs-Paare: (uniform, lesen, schreiben) — je Pipeline eine
/// eigene Layout, die Nummern folgen dem Shader.
fn bgl(device: &wgpu::Device, label: &str, nummern: [u32; 3]) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: nummern[0],
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: nummern[1],
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: nummern[2],
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: false },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            },
        ],
    })
}

impl GlanzGpu {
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
            label: Some("glanz-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("glanz-shader"),
            source: wgpu::ShaderSource::Wgsl(GLANZ_SHADER.into()),
        });
        let pipe_marsch = {
            let l = bgl(&device, "glanz-bgl-marsch", [0, 1, 2]);
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("glanz-layout-marsch"),
                bind_group_layouts: &[Some(&l)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("cs_glantz"),
                layout: Some(&layout),
                module: &module,
                entry_point: Some("cs_glantz"),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let pipe_daempfen = {
            let l = bgl(&device, "glanz-bgl-daempfen", [3, 4, 5]);
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("glanz-layout-daempfen"),
                bind_group_layouts: &[Some(&l)],
                immediate_size: 0,
            });
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("cs_daempfen"),
                layout: Some(&layout),
                module: &module,
                entry_point: Some("cs_daempfen"),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        Ok(Self {
            device,
            queue,
            instance,
            pipe_marsch,
            pipe_daempfen,
        })
    }

    fn buffer(
        &self,
        label: &str,
        bytes: u64,
        dst: bool,
        src: bool,
    ) -> Result<wgpu::Buffer, GfxError> {
        let mut usage = wgpu::BufferUsages::empty();
        if dst {
            usage |= wgpu::BufferUsages::COPY_DST;
        }
        if src {
            usage |= wgpu::BufferUsages::COPY_SRC;
        }
        usage |= if label.ends_with("-uni") {
            wgpu::BufferUsages::UNIFORM
        } else {
            wgpu::BufferUsages::STORAGE
        };
        Ok(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes,
            usage,
            mapped_at_creation: false,
        }))
    }

    /// Der gemeinsame Tritt: Szenefeld (7 Regionen) hinein, planare
    /// RGB (3 Regionen) hinaus — modus 0 = Spiegelung, 1 = Streuung.
    fn march(
        &self,
        feld: &Szenefeld,
        g: &Glanz,
        spreizung: f32,
        samen: u32,
        modus: u32,
    ) -> Result<Vec<[f32; 3]>, GfxError> {
        g.pruefen()
            .map_err(|e| GfxError::Device(e.replace("glanz: ", "glanz-gpu: ")))?;
        let n = (g.breit * g.hohe) as usize;
        if feld.tiefe.len() != n || feld.farbe.len() != n || feld.normalen.len() != n {
            return Err(GfxError::Device(format!(
                "glanz-gpu: Szenefeld hat {} Worte, erwartet {n}",
                feld.tiefe.len()
            )));
        }
        // `ein`: 0=tiefe, n=nx, 2n=ny, 3n=nz, 4n=r, 5n=g, 6n=b.
        let mut ein = Vec::with_capacity(7 * n);
        ein.extend(feld.tiefe.iter().copied());
        for k in 0..n {
            ein.push(feld.normalen[k][0]);
        }
        for k in 0..n {
            ein.push(feld.normalen[k][1]);
        }
        for k in 0..n {
            ein.push(feld.normalen[k][2]);
        }
        for k in 0..n {
            ein.push(feld.farbe[k][0]);
        }
        for k in 0..n {
            ein.push(feld.farbe[k][1]);
        }
        for k in 0..n {
            ein.push(feld.farbe[k][2]);
        }
        let uni = GlanzUni {
            breit: g.breit,
            hohe: g.hohe,
            schritte: g.schritte,
            modus,
            samen,
            _pad: 0,
            nah: g.nah,
            fern: g.fern,
            tangens: g.tangens,
            format: g.format,
            weite: g.weite,
            spreizung,
            dicke: g.dicke,
        };
        let uni_buf = self.buffer(
            "glanz-uni",
            std::mem::size_of::<GlanzUni>() as u64,
            true,
            false,
        )?;
        self.queue.write_buffer(&uni_buf, 0, pod_bytes(&uni));
        let ein_buf = self.buffer("glanz-ein", (n * 7 * 4) as u64, true, false)?;
        self.queue.write_buffer(&ein_buf, 0, pod_vec_bytes(&ein));
        let aus_buf = self.buffer("glanz-ausgang", (n * 3 * 4) as u64, false, true)?;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glanz-bind-marsch"),
            layout: &self.pipe_marsch.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: ein_buf.as_entire_binding(),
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
                    label: Some("d-glantz"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&self.pipe_marsch);
                cp.set_bind_group(0, &bind, &[]);
                cp.dispatch_workgroups(g.breit.div_ceil(WG), g.hohe.div_ceil(WG), 1);
            }
            self.queue.submit(std::iter::once(enc.finish()));
        }
        let out = readback_buffer(&self.device, &self.queue, &aus_buf, (n * 3 * 4) as u64)?;
        let mut werte = vec![0.0f32; 3 * n];
        for (slot, byte) in werte.iter_mut().zip(out.chunks_exact(4)) {
            *slot = f32::from_le_bytes(byte.try_into().unwrap());
        }
        let mut aus = vec![[0.0f32; 3]; n];
        for k in 0..n {
            aus[k] = [werte[k], werte[n + k], werte[2 * n + k]];
        }
        Ok(aus)
    }

    /// Den Reflexionsmarsch nachrechnen — dieselbe Form wie
    /// [`re_render::glanz::spiegelung`].
    pub fn spiegelung(&self, feld: &Szenefeld, g: &Glanz) -> Result<Vec<[f32; 3]>, GfxError> {
        self.march(feld, g, 0.0, 0, 0)
    }

    /// Die Streuung mit Spreizung und Samen — dieselbe Form wie
    /// [`re_render::glanz::ausleuchtung`].
    pub fn streuung(
        &self,
        feld: &Szenefeld,
        g: &Glanz,
        spreizung: f32,
        samen: u32,
    ) -> Result<Vec<[f32; 3]>, GfxError> {
        if !(spreizung.is_finite() && (0.0..=1.0).contains(&spreizung)) {
            return Err(GfxError::Device(
                "glanz-gpu: spreizung muss zwischen 0 und 1 liegen".into(),
            ));
        }
        self.march(feld, g, spreizung, samen, 1)
    }

    /// Die weiche Umgebungsverdeckung nachrechnen — dieselbe Form wie
    /// [`re_render::glanz::dmpfen`].
    pub fn daempfen(&self, tiefen: &[f32], d: &Dmpfung) -> Result<Vec<f32>, GfxError> {
        d.pruefen()
            .map_err(|e| GfxError::Device(e.replace("glanz: ", "glanz-gpu: ")))?;
        let n = (d.breit * d.hohe) as usize;
        if tiefen.len() != n {
            return Err(GfxError::Device(format!(
                "glanz-gpu: Tiefenfeld hat {} Worte, erwartet {n}",
                tiefen.len()
            )));
        }
        let uni = DmpUni {
            breit: d.breit,
            hohe: d.hohe,
            stiche: d.stiche,
            samen: d.samen,
            nah: d.nah,
            fern: d.fern,
            tangens: d.tangens,
            format: d.format,
            radius: d.radius,
            staerke: d.staerke,
        };
        let uni_buf = self.buffer(
            "glanz-dmp-uni",
            std::mem::size_of::<DmpUni>() as u64,
            true,
            false,
        )?;
        self.queue.write_buffer(&uni_buf, 0, pod_bytes(&uni));
        let tiefen_buf = self.buffer("glanz-tiefen", (n * 4) as u64, true, false)?;
        self.queue
            .write_buffer(&tiefen_buf, 0, pod_vec_bytes(tiefen));
        let ao_buf = self.buffer("glanz-ao", (n * 4) as u64, false, true)?;
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("glanz-bind-daempfen"),
            layout: &self.pipe_daempfen.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: uni_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: tiefen_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: ao_buf.as_entire_binding(),
                },
            ],
        });
        {
            let mut enc = self.device.create_command_encoder(&Default::default());
            {
                let mut cp = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("d-daempfen"),
                    timestamp_writes: None,
                });
                cp.set_pipeline(&self.pipe_daempfen);
                cp.set_bind_group(0, &bind, &[]);
                cp.dispatch_workgroups(d.breit.div_ceil(WG), d.hohe.div_ceil(WG), 1);
            }
            self.queue.submit(std::iter::once(enc.finish()));
        }
        let out = readback_buffer(&self.device, &self.queue, &ao_buf, (n * 4) as u64)?;
        let mut werte = vec![0.0f32; n];
        for (slot, byte) in werte.iter_mut().zip(out.chunks_exact(4)) {
            *slot = f32::from_le_bytes(byte.try_into().unwrap());
        }
        Ok(werte)
    }
}
