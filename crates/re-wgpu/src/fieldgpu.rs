//! Euler-Windfeld auf der GPU — WGSL-Spiegel des CPU-Kerns
//! `re_fields::Field` (M17, Kasten 1, Box C).
//!
//! Der Treiber legt das Sieben-Felder-Paket (vel/omega/div/solid/
//! druckA/druckB in einem Storage-Buffer, die Advektionsquelle als
//! zweiter Buffer — wgpu verbietet Selbstkopien) an und verordnet je
//! Takt dieselbe Schrittfolge wie der Kern: Anheften+Relaxation,
//! Wirbelstärke, Drallkraft, Divergenz, `iters` Jacobi-Schritte im
//! PingPong über zwei Druckregionen, Gradientenabzug, semi-Lagrangische
//! Advektion, Anheften. Das Parity-Tor (`tests/field.rs`) vergleicht
//! Takt für Takt gegen den CPU-Kern. Turbulenz (der Zufallsbrunnen)
//! ist noch nicht gespiegelt — der Spiegel läuft bei turbulence = 0.
//! Compute-only, downlevel-Limits — dieselbe Doktrin wie `rc.rs`.

use re_render::GfxError;

use crate::{block_on, pod_bytes, pod_vec_bytes, readback_buffer};

const FIELD_SHADER: &str = include_str!("../field.wgsl");

/// Arbeitsgruppen-Kante — muss zu `@workgroup_size(8, 8)` in
/// `field.wgsl` passen.
const WG: u32 = 8;

// Regionen im Hauptpaket — dieselben Vervielfacher wie im Shader
// (o_so…o_pb). n = w·h, alles f32. Die Advektionsquelle wohnt in
// einem eigenen Buffer (wgpu verbietet Selbstkopien).
fn r_solid(n: u32) -> u32 {
    n * 4
}
fn r_pa(n: u32) -> u32 {
    n * 5
}
fn r_pb(n: u32) -> u32 {
    n * 6
}

/// Uniform-Block — Feldfolge muss zu `Uni` in `field.wgsl` passen
/// (wind bei Wort 4 = Byte 16, Druck-Regionen bei Wort 12/13).
#[repr(C)]
#[derive(Clone, Copy)]
struct FieldUni {
    w: u32,
    h: u32,
    n: u32,
    _pad: u32,
    wind: [f32; 2],
    dt: f32,
    cell: f32,
    vort: f32,
    eps: f32,
    relax: f32,
    turb: f32,
    b_src: u32,
    b_dst: u32,
    _pad2: [f32; 2],
}

// Spiegel-Pflicht: 16 Words = 64 Bytes — weicht das Rust-Layout von
// `Uni` in field.wgsl ab, kompiliert das nicht.
const _: () = assert!(std::mem::size_of::<FieldUni>() == 64);
const _: () = assert!(std::mem::offset_of!(FieldUni, wind) == 16);
const _: () = assert!(std::mem::offset_of!(FieldUni, turb) == 44);
const _: () = assert!(std::mem::offset_of!(FieldUni, b_src) == 48);

/// Anfangszustand des Spiegellaufs — dieselben Werte, mit denen ein
/// [`re_fields::Field`] gebaut wird, plus die fertige Feststoffmaske.
/// Turbulenz > 0 verlangt den Lauf über [`FieldGpu::run_with_noise`]:
/// Der Brunnen wohnt auf der CPU, die Matten kommen von außen.
#[derive(Clone, Debug)]
pub struct FieldInit {
    pub w: usize,
    pub h: usize,
    pub cell: f32,
    pub dt: f32,
    pub wind: [f32; 2],
    pub vorticity: f32,
    pub turbulence: f32,
    pub iters: u32,
    /// dichte Maske (1 = Feststoff), Zeilenmajor, Länge w·h.
    pub solid: Vec<u8>,
}

/// Der GPU-Spiegel: eigener headless-Gerätesatz (kein Surface), acht
/// Compute-Pipelines (eine je Schritt), ein Daten-Buffer je Lauf —
/// das Tor ist ein Referenzvergleich, kein Echtzeitpfad.
pub struct FieldGpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// bleibt alive, damit der Adapter intern gültige Referenzen hält
    #[allow(dead_code)]
    instance: wgpu::Instance,
    pin_force: wgpu::ComputePipeline,
    omega: wgpu::ComputePipeline,
    vortex: wgpu::ComputePipeline,
    div: wgpu::ComputePipeline,
    jacobi: wgpu::ComputePipeline,
    grad: wgpu::ComputePipeline,
    advect: wgpu::ComputePipeline,
    pin: wgpu::ComputePipeline,
}

impl FieldGpu {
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
            label: Some("field-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| GfxError::Device(e.to_string()))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("field-shader"),
            source: wgpu::ShaderSource::Wgsl(FIELD_SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("field-bgl"),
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
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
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
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("field-layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipe = |name: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let pin_force = pipe("cs_pin_force");
        let omega = pipe("cs_omega");
        let vortex = pipe("cs_vortex");
        let div = pipe("cs_div");
        let jacobi = pipe("cs_jacobi");
        let grad = pipe("cs_grad");
        let advect = pipe("cs_advect");
        let pin = pipe("cs_pin");
        Ok(Self {
            device,
            queue,
            instance,
            pin_force,
            omega,
            vortex,
            div,
            jacobi,
            grad,
            advect,
            pin,
        })
    }

    /// Den Kern Takt für Takt nachrechnen: `ticks` Schritte über das
    /// Anfangspaket bei Brunnenruhe, Rückgabe der Zellgeschwindigkeiten
    /// (Zeilenmajor, Länge w·h) — dieselbe Form wie
    /// [`re_fields::Field::cell_vel`]. Mit Turbulenz: [`FieldGpu::run_with_noise`].
    pub fn run(&self, init: &FieldInit, ticks: usize) -> Result<Vec<[f32; 2]>, GfxError> {
        self.run_inner(init, ticks, None)
    }

    /// Wie [`FieldGpu::run`], aber Takt für Takt mit vorgezogener
    /// Rauschmatte — dieselben Frames, die [`re_fields::Field::next_noise`]
    /// auf der CPU zieht. `ticks` ist die Zahl der Frames; bei
    /// turbulence = 0 werden sie ignoriert (Brunnenruhe wie im Kern).
    pub fn run_with_noise(
        &self,
        init: &FieldInit,
        frames: &[Vec<[f32; 2]>],
    ) -> Result<Vec<[f32; 2]>, GfxError> {
        self.run_inner(init, frames.len(), Some(frames))
    }

    fn run_inner(
        &self,
        init: &FieldInit,
        ticks: usize,
        frames: Option<&[Vec<[f32; 2]>]>,
    ) -> Result<Vec<[f32; 2]>, GfxError> {
        if init.w < 3 || init.h < 3 {
            return Err(GfxError::Device("Gitter zu klein".into()));
        }
        let (w, h) = (init.w as u32, init.h as u32);
        let n = w * h;
        if init.solid.len() != n as usize {
            return Err(GfxError::Device(format!(
                "Maske {} != Gitter {n}",
                init.solid.len()
            )));
        }
        if init.cell <= 0.0 || init.dt <= 0.0 {
            return Err(GfxError::Device("cell und dt müssen positiv sein".into()));
        }
        if init.turbulence > 0.0 && frames.is_none() {
            return Err(GfxError::Device(
                "Turbulenz braucht Rauschmatten — run_with_noise rufen".into(),
            ));
        }

        // Anfangspaket: vel auf Grundwind (pin im ersten Takt korrigiert
        // Rand und Feststoff), Rest null — wie Field::new.
        let total = (r_pb(n) + n) as usize;
        let mut data = vec![0.0f32; total];
        for i in 0..n as usize {
            data[i * 2] = init.wind[0];
            data[i * 2 + 1] = init.wind[1];
            data[r_solid(n) as usize + i] = if init.solid[i] != 0 { 1.0 } else { 0.0 };
        }
        let field_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("field-data"),
            size: (total * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&field_buf, 0, pod_vec_bytes(&data));
        // Advektionsquelle: eigener Buffer (Kopie Ziel für Ziel aus vel).
        let src_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("field-src"),
            size: (n * 2 * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&src_buf, 0, &vec![0u8; (n * 2 * 4) as usize]);
        // Rauschmatte des laufenden Takts (binding 3): wird je Takt
        // neu hochgeladen; ohne Turbulenz bleibt sie null.
        let noise_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("field-noise"),
            size: (n * 2 * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue
            .write_buffer(&noise_buf, 0, &vec![0u8; (n * 2 * 4) as usize]);

        // Uniforms: Haupt (Regionen gleichgültig), Jacobi vorwärts/rückwärts
        // (PingPong) und Gradient je Leseregion A/B. Der Treiber führt die
        // Leseregion als Zustand über die Takte — gespiegeltes swap: nach
        // jeder Jacobi-Iteration stehen Druck und Arbeitspuffer vertauscht,
        // bei ungerader Iterationszahl flippen die Rollen daher je Takt.
        let mut unis: Vec<wgpu::Buffer> = Vec::new();
        let mut binds: Vec<wgpu::BindGroup> = Vec::new();
        let layout0 = self.pin_force.get_bind_group_layout(0);
        let mk = |name: &'static str,
                  b_src: u32,
                  b_dst: u32,
                  device: &wgpu::Device,
                  queue: &wgpu::Queue| {
            let uni = FieldUni {
                w,
                h,
                n,
                _pad: 0,
                wind: init.wind,
                dt: init.dt,
                cell: init.cell,
                vort: init.vorticity,
                eps: re_fields::DRALL_EPS,
                relax: re_fields::RELAX,
                turb: init.turbulence,
                b_src,
                b_dst,
                _pad2: [0.0; 2],
            };
            let ub = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(name),
                size: std::mem::size_of::<FieldUni>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&ub, 0, pod_bytes(&uni));
            (
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(name),
                    layout: &layout0,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: ub.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: field_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: src_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: noise_buf.as_entire_binding(),
                        },
                    ],
                }),
                ub,
            )
        };
        let mut push = |name: &'static str, b_src: u32, b_dst: u32| {
            let (bg, ub) = mk(name, b_src, b_dst, &self.device, &self.queue);
            binds.push(bg);
            unis.push(ub);
        };
        push("field-uni-main", 0, 0);
        push("field-uni-ja", r_pa(n), r_pb(n));
        push("field-uni-jb", r_pb(n), r_pa(n));
        push("field-uni-grad-a", r_pa(n), 0);
        push("field-uni-grad-b", r_pb(n), 0);
        let (bg_main, bg_ja, bg_jb, bg_grad_a, bg_grad_b) =
            (&binds[0], &binds[1], &binds[2], &binds[3], &binds[4]);

        let gx = w.div_ceil(WG);
        let gy = h.div_ceil(WG);
        // Rollen-Zustand: Welche Region die nächste Jacobi-Iteration liest
        // (Takt 0: beide null, A ist Konvention wie self.pressure im Kern).
        let mut read_a = true;
        for t in 0..ticks {
            // Matte vor dem eigenen Takt hochladen — write_buffer und
            // submit sind in Aufrufreihenfolge, der Takt sieht genau
            // seine Zugwerte.
            if init.turbulence > 0.0 {
                if let Some(frames) = frames {
                    let f = &frames[t];
                    if f.len() != n as usize {
                        return Err(GfxError::Device(format!(
                            "Matte {t}: {} != Gitter {n}",
                            f.len()
                        )));
                    }
                    self.queue.write_buffer(&noise_buf, 0, pod_vec_bytes(f));
                }
            }
            let mut enc = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("field-tick"),
                });
            // Ein Pass bis zum Kopie-Schnitt: pin+Relaxation, ω, Drall,
            // Divergenz, Jacobi-PingPong, Gradientenabzug.
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("field-step"),
                    timestamp_writes: None,
                });
                let mut go = |pipe: &wgpu::ComputePipeline, bg: &wgpu::BindGroup| {
                    pass.set_pipeline(pipe);
                    pass.set_bind_group(0, bg, &[]);
                    pass.dispatch_workgroups(gx, gy, 1);
                };
                go(&self.pin_force, bg_main);
                go(&self.omega, bg_main);
                go(&self.vortex, bg_main);
                go(&self.div, bg_main);
                for _ in 0..init.iters {
                    go(&self.jacobi, if read_a { bg_ja } else { bg_jb });
                    read_a = !read_a;
                }
                // Nach der letzten Iteration zeigt read_a auf die Region
                // des Endergebnisses — der Gradient liest genau die.
                go(&self.grad, if read_a { bg_grad_a } else { bg_grad_b });
            }
            // src ← vel (Tiefkopie der Advektionsquelle, ganzer Block).
            enc.copy_buffer_to_buffer(&field_buf, 0, &src_buf, 0, (n * 2 * 4) as u64);
            {
                let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("field-advect"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.advect);
                pass.set_bind_group(0, bg_main, &[]);
                pass.dispatch_workgroups(gx, gy, 1);
                pass.set_pipeline(&self.pin);
                pass.set_bind_group(0, bg_main, &[]);
                pass.dispatch_workgroups(gx, gy, 1);
            }
            self.queue.submit([enc.finish()]);
        }
        drop(unis);
        drop(binds);

        let raw = readback_buffer(&self.device, &self.queue, &field_buf, (total * 4) as u64)?;
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n as usize {
            let x = f32::from_le_bytes(raw[i * 8..i * 8 + 4].try_into().unwrap());
            let z = f32::from_le_bytes(raw[i * 8 + 4..i * 8 + 8].try_into().unwrap());
            out.push([x, z]);
        }
        Ok(out)
    }
}
