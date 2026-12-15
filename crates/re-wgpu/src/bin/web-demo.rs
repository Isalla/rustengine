//! web-demo — die Runtime im Browser (M9: WebGPU-Web-Build).
//!
//! Dieselbe Deferred-Kette wie die nativen Demos: Kamera, `DrawBatch`-
//! Liste und `WgpuBackend` sind geteilt — nur die Fenster-Schicht ist
//! eine andere: statt winit-Fenster das `<canvas id="canvas">` der
//! Seite, requestAnimationFrame-Takt, Ziehen = Orbit, Rad = Zoom, und
//! in Ruhe dreht die Kamera von selbst (Bank-PC-Beweisbilder ohne
//! Klick). Kein winit: dessen Web-Loop lässt sich nur `spawn`en, und
//! die dunste DOM-Ansteuerung gehört an diesen Rand.
//!
//! Bau und Aufbau: docs/web.md. Ohne WEBGPU im Browser meldet
//! `init_async` sauber in die Konsole — kein Bild ist ehrlicher als
//! ein gefälschtes.

use std::cell::RefCell;
use std::rc::Rc;

use glam::{Mat4, Quat, Vec3};
use re_core::material::Material;
use re_core::mesh::Mesh;
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::spawn_local;

/// Zustand, den DOM-Listener und RAF-Schleife teilen (ein Faden ⇒
/// RefCell genügt — Rc/RefCell sind auf wasm die ordentlichen Zellien).
struct State {
    yaw: f32,
    pitch: f32,
    dist: f32,
    center: Vec3,
    dragging: bool,
    last_mouse: Option<(f64, f64)>,
}

impl State {
    /// Orbit-Kamera — dieselbe Mathematik wie im nativen Live-Modus.
    fn camera(&self, width: u32, height: u32) -> Camera {
        let dir = Vec3::new(
            self.pitch.cos() * self.yaw.sin(),
            self.pitch.sin(),
            self.pitch.cos() * self.yaw.cos(),
        );
        let mut cam = Camera::perspective(
            self.center + dir * self.dist,
            self.center,
            Vec3::Y,
            45f32.to_radians(),
            width.max(1) as f32 / height.max(1) as f32,
        );
        cam.clear_color = [0.52, 0.68, 0.85, 1.0];
        cam
    }
}

fn main() {
    let window = web_sys::window().expect("browser: window");
    let document = window.document().expect("browser: document");
    let canvas = document
        .get_element_by_id("canvas")
        .and_then(|el| el.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        .expect("seite braucht <canvas id=\"canvas\">");

    let state = Rc::new(RefCell::new(State {
        yaw: std::f32::consts::FRAC_PI_4,
        pitch: 0.55,
        dist: 9.7,
        center: Vec3::new(0.0, 0.9, 0.0),
        dragging: false,
        last_mouse: None,
    }));

    // ── Eingabe: dunste DOM-Ansteuerung statt re-platform-Fenster ──────
    {
        let s = state.clone();
        let c = Closure::wrap(Box::new(move |e: web_sys::MouseEvent| {
            let mut st = s.borrow_mut();
            st.dragging = true;
            st.last_mouse = Some((e.client_x() as f64, e.client_y() as f64));
        }) as Box<dyn FnMut(web_sys::MouseEvent)>);
        let _ = canvas.add_event_listener_with_callback("mousedown", c.as_ref().unchecked_ref());
        c.forget(); // lebt, solange die Seite lebt — absichtlich
    }
    {
        // Ziehen über das Canvas hinaus verfolgen: am Window lauschen.
        let s = state.clone();
        let c = Closure::wrap(Box::new(move |e: web_sys::MouseEvent| {
            let mut st = s.borrow_mut();
            let now = (e.client_x() as f64, e.client_y() as f64);
            if st.dragging {
                if let Some((px, py)) = st.last_mouse {
                    st.yaw -= (now.0 - px) as f32 * 0.005;
                    st.pitch = (st.pitch + (now.1 - py) as f32 * 0.005).clamp(-0.05, 1.45);
                }
            }
            st.last_mouse = Some(now);
        }) as Box<dyn FnMut(web_sys::MouseEvent)>);
        let _ = window.add_event_listener_with_callback("mousemove", c.as_ref().unchecked_ref());
        c.forget();
    }
    {
        let s = state.clone();
        let c = Closure::wrap(Box::new(move |_e: web_sys::MouseEvent| {
            s.borrow_mut().dragging = false;
        }) as Box<dyn FnMut(web_sys::MouseEvent)>);
        let _ = window.add_event_listener_with_callback("mouseup", c.as_ref().unchecked_ref());
        c.forget();
    }
    {
        let s = state.clone();
        let c = Closure::wrap(Box::new(move |e: web_sys::WheelEvent| {
            e.prevent_default();
            let mut st = s.borrow_mut();
            let f = (1.0 - e.delta_y() as f32 * 0.0015).clamp(0.5, 2.0);
            st.dist = (st.dist * f).clamp(2.0, 40.0);
        }) as Box<dyn FnMut(web_sys::WheelEvent)>);
        let _ = canvas.add_event_listener_with_callback("wheel", c.as_ref().unchecked_ref());
        c.forget();
    }

    // ── Boot: Backend auf wasm-Art (Promises erwarten, nicht erspinnen) ──
    spawn_local(async move {
        let mut backend = WgpuBackend::new();
        if let Err(e) = backend.attach_canvas(canvas.clone()) {
            return versage(&format!("canvas: {e}"));
        }
        match backend.init_async().await {
            Ok(()) => {}
            Err(e) => return versage(&format!("WEBGPU nicht verfügbar: {e}")),
        }
        let batches = scene();
        log(&format!(
            "web-demo: {} über {} läuft",
            backend.name(),
            backend.adapter_name()
        ));
        fit_canvas(&window, &canvas, &mut backend);
        let mut last = now();
        let mut erst_gemalt = false;
        loop {
            let t = now();
            let dt = (t - last).max(0.0);
            last = t;
            fit_canvas(&window, &canvas, &mut backend);
            {
                let mut st = state.borrow_mut();
                if !st.dragging {
                    st.yaw += dt as f32 * 0.18; // sanfte Ruhe-Drehung
                }
            }
            let cam = state.borrow().camera(canvas.width(), canvas.height());
            if let Err(e) = backend.render(&cam, &batches) {
                return versage(&format!("render: {e}"));
            }
            next_frame().await;
            // Beweis-Anker für den CI-Pixelbeweis: ab hier ist
            // mindestens ein Rahmen gemalt und am Compositor vorbei —
            // der Screenshot-Lauf weiß dann, daß Malen möglich ist.
            if !erst_gemalt {
                erst_gemalt = true;
                log("web-demo: frame 1 gemalt");
            }
        }
    });
}

/// Würfel mit Haut wie der glTF-Import: Positionen, Normalen, UV,
/// Indizes — 24 Eckpunkte, sechs eben orientierte Flächen.
fn cube() -> Mesh {
    const FL: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [
                [-0.5, -0.5, 0.5],
                [0.5, -0.5, 0.5],
                [0.5, 0.5, 0.5],
                [-0.5, 0.5, 0.5],
            ],
        ),
        (
            [0.0, 0.0, -1.0],
            [
                [0.5, -0.5, -0.5],
                [-0.5, -0.5, -0.5],
                [-0.5, 0.5, -0.5],
                [0.5, 0.5, -0.5],
            ],
        ),
        (
            [1.0, 0.0, 0.0],
            [
                [0.5, -0.5, 0.5],
                [0.5, -0.5, -0.5],
                [0.5, 0.5, -0.5],
                [0.5, 0.5, 0.5],
            ],
        ),
        (
            [-1.0, 0.0, 0.0],
            [
                [-0.5, -0.5, -0.5],
                [-0.5, -0.5, 0.5],
                [-0.5, 0.5, 0.5],
                [-0.5, 0.5, -0.5],
            ],
        ),
        (
            [0.0, 1.0, 0.0],
            [
                [-0.5, 0.5, 0.5],
                [0.5, 0.5, 0.5],
                [0.5, 0.5, -0.5],
                [-0.5, 0.5, -0.5],
            ],
        ),
        (
            [0.0, -1.0, 0.0],
            [
                [-0.5, -0.5, -0.5],
                [0.5, -0.5, -0.5],
                [0.5, -0.5, 0.5],
                [-0.5, -0.5, 0.5],
            ],
        ),
    ];
    const UV: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let mut m = Mesh::default();
    m.name = "cube".into();
    for (n, vs) in FL {
        let base = m.positions.len() as u32;
        for (i, v) in vs.into_iter().enumerate() {
            m.positions.push(v);
            m.normals.get_or_insert_with(Vec::new).push(n);
            m.uvs.get_or_insert_with(Vec::new).push(UV[i]);
        }
        m.indices.get_or_insert_with(Vec::new).extend_from_slice(&[
            base,
            base + 1,
            base + 2,
            base,
            base + 2,
            base + 3,
        ]);
    }
    m
}

/// Kleine Insel: Bodenplatte, drei Körper mit Drehung. Deterministisch
/// wie alles hier — gleiche Zahlen, gleiches Bild, Zug für Zug.
fn scene() -> Vec<DrawBatch<'static>> {
    let mesh: &'static Mesh = Box::leak(Box::new(cube()));
    let mats: &'static [Material] = Box::leak(Box::new([
        Material::colored("boden", [0.25, 0.55, 0.30, 1.0]),
        Material::colored("ziegel", [0.72, 0.33, 0.25, 1.0]),
        Material::colored("metall", [0.55, 0.62, 0.70, 1.0]),
    ]));
    let drehe = |grad: f32| Quat::from_rotation_y(grad.to_radians());
    let stelle = |s: Vec3, r: Quat, t: Vec3| Mat4::from_scale_rotation_translation(s, r, t);
    let welten = [
        (
            0usize,
            stelle(
                Vec3::new(9.0, 0.2, 9.0),
                Quat::IDENTITY,
                Vec3::new(0.0, 0.0, 0.0),
            ),
        ),
        (
            1,
            stelle(Vec3::splat(2.0), drehe(20.0), Vec3::new(0.0, 1.1, 0.0)),
        ),
        (
            2,
            stelle(
                Vec3::new(1.0, 3.0, 1.0),
                drehe(-35.0),
                Vec3::new(2.6, 1.6, -1.8),
            ),
        ),
        (
            1,
            stelle(
                Vec3::new(1.4, 0.6, 1.4),
                drehe(60.0),
                Vec3::new(-2.3, 0.4, 2.1),
            ),
        ),
    ];
    welten
        .into_iter()
        .map(|(m, world)| DrawBatch {
            mesh,
            material: &mats[m],
            world,
            sprite: None,
            cell: None,
            bones: None,
            terrain: false,
        })
        .collect()
}

/// Canvas-Pixel an Layout-Größe und devicePixelRatio koppeln; bei
/// Änderung das Backend umkonfigurieren (wie Resize im Live-Modus).
fn fit_canvas(
    window: &web_sys::Window,
    canvas: &web_sys::HtmlCanvasElement,
    backend: &mut WgpuBackend,
) {
    let dpr = window.device_pixel_ratio().max(1.0);
    let w = ((canvas.client_width() as f64) * dpr).round().max(1.0) as u32;
    let h = ((canvas.client_height() as f64) * dpr).round().max(1.0) as u32;
    if canvas.width() != w || canvas.height() != h {
        canvas.set_width(w);
        canvas.set_height(h);
        backend.resize(w, h);
    }
}

fn now() -> f64 {
    js_sys::Date::now() / 1000.0
}

fn log(text: &str) {
    web_sys::console::log_1(&text.into());
}

fn versage(text: &str) {
    web_sys::console::error_1(&text.into());
    if let Some(d) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|doc| doc.get_element_by_id("hint"))
    {
        d.set_text_content(Some(text));
    }
}

/// Bis zum nächsten Repaint warten — das Versprechen des Browsers,
/// nicht ein Spinner.
fn raf_versprechen() -> js_sys::Promise {
    js_sys::Promise::new(&mut |resolve, _reject| {
        let cb = Closure::once_into_js(move |_: f64| {
            let _ = resolve.call0(&JsValue::undefined());
        });
        let _ = web_sys::window()
            .expect("window")
            .request_animation_frame(cb.unchecked_ref::<js_sys::Function>());
    })
}

async fn next_frame() {
    let _ = wasm_bindgen_futures::JsFuture::from(raf_versprechen()).await;
}
