//! Desktop-Treiber: winit 0.30 Event-Loop → [`PlatformEvent`].
//!
//! Nur hinter Feature `window`. Der Treiber erzeugt das Fenster, hält es als
//! `Arc<Window>` und gibt es via [`App::attach_window`] an die App — die
//! Surface-Lebensdauer koppelt sich dadurch an [`WindowHandleSource`]
//! (wgpu sichert das Handle-Source-Feld selbst).
//!
//! Seit M17-B4 hängt am selben Fenster ein AccessKit-Adapter
//! ([`accesskit_winit::Adapter`]): nach jedem Takt baut die Treiberseite
//! aus [`App::access_nodes`] den vollständigen `accesskit::TreeUpdate` und schiebt
//! ihn in den Adapter, solange ein Lesegerät aktiv ist. Headless bleibt
//! die Tür unbenutzt; ohne Bildschirm-Adapter passiert nichts.
//!
//! Timing: `ControlFlow::Poll` + `Instant`-Differenzen (winit liefert kein
//! Frame-Budget; vsync-artige Drossel kommt später über Present-Modes).

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use accesskit::{Node, NodeId, Rect, Role, Toggled, TreeId, TreeInfo, TreeUpdate};
use accesskit_winit::Adapter;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{
    ElementState, MouseButton as WMouseButton, MouseScrollDelta, TouchPhase as WTouchPhase,
    WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, KeyCode, PhysicalKey};
use winit::window::{Icon, Window, WindowId};

use crate::a11y::{AccessAction, AccessNode, AccessRole};
use crate::app::{App, AppResponse, PlatformEvent, WindowOptions};
use crate::input::{InputEvent, Key, MouseButton, TouchPhase};

/// Gamepad-Lauscher (Linux): Ereigniskanal aus den evdev-Leser-Fäden
/// plus Abmelde-Klingel, die den Uberwachungsfaden beim Loop-Ende entlaesst.
/// (Das ganze Modul haelt schon hinter `feature = "window"`.)
#[cfg(target_os = "linux")]
struct GamepadHook {
    rx: std::sync::mpsc::Receiver<InputEvent>,
    ping: std::sync::mpsc::Receiver<()>,
    _monitor: std::thread::JoinHandle<()>,
}

/// Fenster-Handle-Quelle als `Arc` — hält das Fenster lebendig, solange eine
/// Surface (oder sonstiger Consumer) es referenziert.
///
/// wgpu speichert das übergebene Source-Objekt in `Surface::_handle_source`,
/// damit überlebt das Fenster die Surface-Erzeugung, ohne dass unser
/// Session-State sich selbst referenzieren muss.
#[derive(Clone)]
pub struct WindowHandleSource(Arc<Window>);

impl WindowHandleSource {
    /// Titel zur Laufzeit ändern (Statusanzeigen im Demo/Editor).
    pub fn set_title(&self, title: &str) {
        self.0.set_title(title);
    }
    /// Innere Größe in physischen Pixeln.
    pub fn inner_size(&self) -> (u32, u32) {
        let s = self.0.inner_size();
        (s.width, s.height)
    }
    /// HiDPI-Faktor (1.0 = 100 %).
    pub fn scale_factor(&self) -> f64 {
        self.0.scale_factor()
    }
    /// Typgelöschtes Handle für Backend-Traits (`GfxBackend::set_window_source`):
    /// ein `Arc<re_wgpu::winit::window::Window>`, das der Empfänger
    /// zurück-downcastet — so kennt diese Schicht kein wgpu und umgekehrt.
    pub fn as_any(&self) -> Arc<dyn std::any::Any + Send + Sync> {
        Arc::clone(&self.0) as Arc<dyn std::any::Any + Send + Sync>
    }
}

impl HasWindowHandle for WindowHandleSource {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.0.window_handle()
    }
}

impl HasDisplayHandle for WindowHandleSource {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.0.display_handle()
    }
}

fn map_button(b: WMouseButton) -> MouseButton {
    match b {
        WMouseButton::Left => MouseButton::Left,
        WMouseButton::Right => MouseButton::Right,
        WMouseButton::Middle => MouseButton::Middle,
        WMouseButton::Back => MouseButton::Back,
        WMouseButton::Forward => MouseButton::Forward,
        WMouseButton::Other(n) => MouseButton::Other(n),
    }
}

/// winit-`KeyCode` (portabler physischer Code) → RE-[`Key`].
///
/// Plattform-Keys ohne RE-Gegenstück (Medientasten, F13+, IME) werden zu
/// `None` — sie tauchen höchstens noch als [`InputEvent::Char`] auf.
fn map_key(code: KeyCode) -> Option<Key> {
    let k = match code {
        KeyCode::KeyA => Key::A,
        KeyCode::KeyB => Key::B,
        KeyCode::KeyC => Key::C,
        KeyCode::KeyD => Key::D,
        KeyCode::KeyE => Key::E,
        KeyCode::KeyF => Key::F,
        KeyCode::KeyG => Key::G,
        KeyCode::KeyH => Key::H,
        KeyCode::KeyI => Key::I,
        KeyCode::KeyJ => Key::J,
        KeyCode::KeyK => Key::K,
        KeyCode::KeyL => Key::L,
        KeyCode::KeyM => Key::M,
        KeyCode::KeyN => Key::N,
        KeyCode::KeyO => Key::O,
        KeyCode::KeyP => Key::P,
        KeyCode::KeyQ => Key::Q,
        KeyCode::KeyR => Key::R,
        KeyCode::KeyS => Key::S,
        KeyCode::KeyT => Key::T,
        KeyCode::KeyU => Key::U,
        KeyCode::KeyV => Key::V,
        KeyCode::KeyW => Key::W,
        KeyCode::KeyX => Key::X,
        KeyCode::KeyY => Key::Y,
        KeyCode::KeyZ => Key::Z,
        KeyCode::Digit0 => Key::Digit0,
        KeyCode::Digit1 => Key::Digit1,
        KeyCode::Digit2 => Key::Digit2,
        KeyCode::Digit3 => Key::Digit3,
        KeyCode::Digit4 => Key::Digit4,
        KeyCode::Digit5 => Key::Digit5,
        KeyCode::Digit6 => Key::Digit6,
        KeyCode::Digit7 => Key::Digit7,
        KeyCode::Digit8 => Key::Digit8,
        KeyCode::Digit9 => Key::Digit9,
        KeyCode::F1 => Key::F1,
        KeyCode::F2 => Key::F2,
        KeyCode::F3 => Key::F3,
        KeyCode::F4 => Key::F4,
        KeyCode::F5 => Key::F5,
        KeyCode::F6 => Key::F6,
        KeyCode::F7 => Key::F7,
        KeyCode::F8 => Key::F8,
        KeyCode::F9 => Key::F9,
        KeyCode::F10 => Key::F10,
        KeyCode::F11 => Key::F11,
        KeyCode::F12 => Key::F12,
        KeyCode::Escape => Key::Escape,
        KeyCode::Enter => Key::Enter,
        KeyCode::NumpadEnter => Key::NumpadEnter,
        KeyCode::Space => Key::Space,
        KeyCode::Tab => Key::Tab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Delete => Key::Delete,
        KeyCode::Insert => Key::Insert,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::ArrowUp => Key::ArrowUp,
        KeyCode::ArrowDown => Key::ArrowDown,
        KeyCode::ArrowLeft => Key::ArrowLeft,
        KeyCode::ArrowRight => Key::ArrowRight,
        KeyCode::ControlLeft => Key::ControlLeft,
        KeyCode::ControlRight => Key::ControlRight,
        KeyCode::ShiftLeft => Key::ShiftLeft,
        KeyCode::ShiftRight => Key::ShiftRight,
        KeyCode::AltLeft => Key::AltLeft,
        KeyCode::AltRight => Key::AltRight,
        KeyCode::SuperLeft => Key::SuperLeft,
        KeyCode::SuperRight => Key::SuperRight,
        KeyCode::CapsLock => Key::CapsLock,
        KeyCode::NumLock => Key::NumLock,
        KeyCode::ScrollLock => Key::ScrollLock,
        KeyCode::Numpad0 => Key::Numpad0,
        KeyCode::Numpad1 => Key::Numpad1,
        KeyCode::Numpad2 => Key::Numpad2,
        KeyCode::Numpad3 => Key::Numpad3,
        KeyCode::Numpad4 => Key::Numpad4,
        KeyCode::Numpad5 => Key::Numpad5,
        KeyCode::Numpad6 => Key::Numpad6,
        KeyCode::Numpad7 => Key::Numpad7,
        KeyCode::Numpad8 => Key::Numpad8,
        KeyCode::Numpad9 => Key::Numpad9,
        KeyCode::NumpadAdd => Key::NumpadAdd,
        KeyCode::NumpadSubtract => Key::NumpadSubtract,
        KeyCode::NumpadMultiply => Key::NumpadMultiply,
        KeyCode::NumpadDivide => Key::NumpadDivide,
        KeyCode::NumpadDecimal => Key::NumpadDecimal,
        KeyCode::NumpadComma => Key::NumpadDecimal, // DE-Dezimaltrenner auf dem Block
        KeyCode::Minus => Key::Minus,
        KeyCode::Equal => Key::Equal,
        KeyCode::BracketLeft => Key::LeftBracket,
        KeyCode::BracketRight => Key::RightBracket,
        KeyCode::Backslash => Key::Backslash,
        KeyCode::IntlBackslash => Key::IntlBackslash,
        KeyCode::Semicolon => Key::Semicolon,
        KeyCode::Quote => Key::Apostrophe,
        KeyCode::Comma => Key::Comma,
        KeyCode::Period => Key::Dot,
        KeyCode::Slash => Key::Slash,
        KeyCode::Backquote => Key::GraveAccent,
        _ => return None,
    };
    Some(k)
}

/// Knoten-Nummer der Fensterswurzel; App-Knoten nummerieren ab 2.
const WURZEL: NodeId = NodeId(1);

/// Die neutrale Rolle in AccessKit-Sprache (M17-B4 Tritt 1).
fn rolle(r: AccessRole) -> Role {
    match r {
        AccessRole::Group => Role::Group,
        AccessRole::Label => Role::Label,
        AccessRole::Button => Role::Button,
        AccessRole::CheckBox => Role::CheckBox,
        AccessRole::RadioButton => Role::RadioButton,
        AccessRole::TextInput => Role::TextInput,
        AccessRole::Slider => Role::Slider,
        AccessRole::Tab => Role::Tab,
        AccessRole::ListItem => Role::ListItem,
        AccessRole::ScrollArea => Role::ScrollView,
    }
}

/// Den Frame-Baum bauen: Wurzel (Rolle Fenster, Name = Titel) trägt die
/// App-Knoten als flache Kinder, Id-Reihenfolge nummeriert stabil ab 2.
/// Ein vollstaendiger Update — der Proxy-Adapter kennt keinen Diff-Anfang.
fn baum_bauen(knoten: &[AccessNode], titel: &str) -> TreeUpdate {
    let mut netz = Vec::with_capacity(knoten.len() + 1);
    let mut kinder = Vec::with_capacity(knoten.len());
    for i in 0..knoten.len() {
        kinder.push(NodeId(i as u64 + 2));
    }
    let mut wurzel = Node::new(Role::Window);
    wurzel.set_label(titel.to_string());
    wurzel.set_children(kinder.clone());
    netz.push((WURZEL, wurzel));
    let mut fokus = WURZEL;
    for (k, id) in knoten.iter().zip(kinder) {
        let mut n = Node::new(rolle(k.role));
        if !k.name.is_empty() {
            n.set_label(k.name.clone());
        }
        if let Some(v) = k.value {
            n.set_numeric_value(v);
        }
        if let Some(t) = &k.text {
            n.set_value(t.clone());
        }
        if let Some(c) = k.checked {
            // Der ausgefuellt-Zustand heißt am Lesegeraet je Rolle anders:
            // Tabs und Listenzeilen sind ausgewaehlt, Schalter und
            // Sektionskoepfe geprueft/gedrueckt.
            match k.role {
                AccessRole::Tab | AccessRole::ListItem if c => n.set_selected(true),
                AccessRole::Tab | AccessRole::ListItem => {}
                _ => n.set_toggled(Toggled::from(c)),
            }
        }
        n.set_bounds(Rect::new(k.rect[0], k.rect[1], k.rect[2], k.rect[3]));
        if k.focused {
            fokus = id;
        }
        netz.push((id, n));
    }
    TreeUpdate {
        nodes: netz,
        tree: Some(TreeInfo::new(WURZEL)),
        tree_id: TreeId::ROOT,
        focus: fokus,
    }
}

/// Die zuletzt gebauten App-Knoten — Giftigkeit ignorieren: ein Paniker
/// hinterlaesst eine valide Liste (nur `Vec::push` steht unter dem Schloss).
fn feste(g: &Mutex<Vec<AccessNode>>) -> MutexGuard<'_, Vec<AccessNode>> {
    g.lock().unwrap_or_else(|p| p.into_inner())
}

/// Einem AccessKit-Knoten (`NodeId(i+2)` aus `baum_bauen`) die
/// Widget-Id zuordnen — Rueckweg fuer Aktionen des Lesegeraets
/// (M17-B4 Tritt 3).
fn knoten_id(knoten: &[AccessNode], ziel: NodeId) -> Option<&str> {
    let idx = ziel.0.checked_sub(2)? as usize;
    knoten.get(idx).map(|k| k.id.as_str())
}

/// winit-Session, die eine [`App`] antreibt.
struct Session<'a> {
    app: &'a mut dyn App,
    options: WindowOptions,
    window: Option<Arc<Window>>,
    scale: f64,
    start: Instant,
    last: Option<Instant>,
    exit: bool,
    /// AccessKit-Adapter am Fenster (M17-B4); entsteht in `resumed`.
    access: Option<Adapter>,
    /// Haengt gerade ein Lesegeraet am Fenster (M17-B4 Tritt 2)? Aus
    /// den Adapter-Events abgeleitet; steuert `App::access_enabled`.
    a11y_an: bool,
    /// Schleifen-Proxy, mit dem der Adapter seine Anfragen einwirft.
    proxy: EventLoopProxy<accesskit_winit::Event>,
    /// Die aktuellsten App-Knoten — der Adapter-Leser holt sie hier.
    knoten: Arc<Mutex<Vec<AccessNode>>>,
    /// Gamepad-Lauscher (Linux, M21-1) — entsteht in `resumed`.
    #[cfg(target_os = "linux")]
    gamepads: Option<GamepadHook>,
}

/// Programm-Icon (RGBA, bei der Kompilierung aus `media/icons/` eingebettet).
/// Nutzen X11/Wayland-Taskbar und Windows-Taskbar; die Datei-Icon-Verknuepfung
/// der EXE entsteht separat ueber `media/icons/icon.res` (siehe build.rs von
/// re-wgpu). Kein Icon statt Fehler, falls die Rohdaten je anders skaliert
/// werden — der Desktop zeigt dann sein Platzhalterbild.
fn app_icon() -> Option<Icon> {
    const RGBA: &[u8] = include_bytes!("../../../media/icons/icon-128.rgba");
    Icon::from_rgba(RGBA.to_vec(), 128, 128).ok()
}

impl Session<'_> {
    /// Event an die App; `Exit` beendet die Schleife (docs: kein Closing mehr).
    fn dispatch(&mut self, el: &ActiveEventLoop, ev: PlatformEvent) -> AppResponse {
        let r = self.app.on_event(ev);
        if r == AppResponse::Exit {
            self.exit = true;
            el.exit();
        }
        r
    }
}

impl ApplicationHandler<accesskit_winit::Event> for Session<'_> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        // Nach suspend/resume (mobil/Displaywechsel) nicht zweites Fenster.
        if self.window.is_some() || self.exit {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(&self.options.title)
            .with_window_icon(app_icon())
            .with_visible(false)
            .with_inner_size(PhysicalSize::new(
                self.options.width.max(1),
                self.options.height.max(1),
            ));
        let window = match el.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                eprintln!("Fenster konnte nicht erzeugt werden: {e}");
                self.exit = true;
                el.exit();
                return;
            }
        };
        // AccessKit-Adapter vor dem ersten Sichtbarwerden anhaengen —
        // ohne Lesegerat bleibt er taetigkeitslos (update_if_active).
        self.access = Some(Adapter::with_event_loop_proxy(
            el,
            &window,
            self.proxy.clone(),
        ));
        window.set_visible(true);
        self.scale = window.scale_factor();
        let size = window.inner_size();
        el.set_control_flow(ControlFlow::Poll);
        // Gamepad-Lauscher anwerfen (M21-1, Linux): evdev-Ereignisse laufen
        // ab jetzt in dieselbe Input-Tuer wie Maus und Tastatur. Der
        // Haptik-Griff (M21-2) kommt aus demselben Lauscher — unten, nach
        // dem Fenster, durch die eigene Tuer zur App.
        #[cfg(target_os = "linux")]
        let haptics = if self.gamepads.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let (ping_tx, ping_rx) = std::sync::mpsc::sync_channel(1);
            let (monitor, haptics) = crate::gpads::spawn(tx, ping_tx);
            self.gamepads = Some(GamepadHook {
                rx,
                ping: ping_rx,
                _monitor: monitor,
            });
            Some(haptics)
        } else {
            None
        };
        let src = WindowHandleSource(Arc::clone(&window));
        self.app.attach_window(src);
        #[cfg(target_os = "linux")]
        if let Some(haptics) = haptics {
            self.app.attach_haptics(Box::new(haptics));
        }
        self.window = Some(window);
        self.last = Some(Instant::now());
        self.dispatch(
            el,
            PlatformEvent::Created {
                width: size.width.max(1),
                height: size.height.max(1),
                scale_factor: self.scale,
            },
        );
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.exit {
            return;
        }
        // Der Adapter sieht jedes Fenster-Ereignis zuerst (Fokus, Tastatur
        // für die a11y-Schicht) — die App-Übersetzung unten läuft davon
        // unberührt weiter.
        if let (Some(access), Some(w)) = (self.access.as_mut(), self.window.clone()) {
            access.process_event(&w, &event);
        }
        match event {
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    let sf = self
                        .window
                        .as_ref()
                        .map(|w| w.scale_factor())
                        .unwrap_or(self.scale);
                    self.dispatch(
                        el,
                        PlatformEvent::Resized {
                            width: size.width,
                            height: size.height,
                            scale_factor: sf,
                        },
                    );
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor;
                if let Some(w) = &self.window {
                    let s = w.inner_size();
                    self.dispatch(
                        el,
                        PlatformEvent::Resized {
                            width: s.width,
                            height: s.height,
                            scale_factor,
                        },
                    );
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                // Physische Taste (Gaming-Pfad) …
                if let PhysicalKey::Code(code) = event.physical_key {
                    if let Some(key) = map_key(code) {
                        self.dispatch(
                            el,
                            PlatformEvent::Input(InputEvent::Key {
                                key,
                                pressed,
                                repeat: event.repeat,
                            }),
                        );
                    }
                }
                // … und gedrucktes Zeichen (Texteingabe-Pfad) separat.
                if pressed {
                    if let WKey::Character(s) = &event.logical_key {
                        if let Some(c) = s.chars().next() {
                            self.dispatch(el, PlatformEvent::Input(InputEvent::Char(c)));
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.dispatch(
                    el,
                    PlatformEvent::Input(InputEvent::MouseButton {
                        button: map_button(button),
                        pressed: state == ElementState::Pressed,
                    }),
                );
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.dispatch(
                    el,
                    PlatformEvent::Input(InputEvent::MouseMove {
                        x: position.x,
                        y: position.y,
                    }),
                );
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (dx, dy) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => (x as f64, y as f64),
                    MouseScrollDelta::PixelDelta(p) => (p.x / 100.0, p.y / 100.0),
                };
                self.dispatch(el, PlatformEvent::Input(InputEvent::Wheel { dx, dy }));
            }
            WindowEvent::Touch(te) => {
                // Finger auf dem Schirm (M21-1) — Koordinaten wie CursorMoved.
                let phase = match te.phase {
                    WTouchPhase::Started => TouchPhase::Started,
                    WTouchPhase::Moved => TouchPhase::Moved,
                    WTouchPhase::Ended => TouchPhase::Ended,
                    WTouchPhase::Cancelled => TouchPhase::Canceled,
                };
                self.dispatch(
                    el,
                    PlatformEvent::Input(InputEvent::Touch {
                        id: te.id,
                        phase,
                        x: te.location.x,
                        y: te.location.y,
                    }),
                );
            }
            WindowEvent::CloseRequested => {
                // Schließen kann die App nicht mehr verhindern; Closing dient
                // als letzter Aufräum-Haken.
                self.exit = true;
                self.app.on_event(PlatformEvent::Closing);
                el.exit();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.exit || self.window.is_none() {
            return;
        }
        // Gamepad-Ereignisse aus den evdev-Faeden (M21-1) vor dem Takt
        // durchlassen — dieselbe Tuer, derselbe Frame.
        #[cfg(target_os = "linux")]
        if let Some(gp) = &self.gamepads {
            let mut satchel = Vec::new();
            while let Ok(ev) = gp.rx.try_recv() {
                satchel.push(ev);
            }
            let _ = gp.ping.try_recv(); // Klingel freilegen fuer den Lauscher
            for ev in satchel {
                if self.dispatch(el, PlatformEvent::Input(ev)) == AppResponse::Exit {
                    return;
                }
            }
        }
        let now = Instant::now();
        let last = *self.last.get_or_insert(now);
        let dt = now.duration_since(last).as_secs_f32().max(0.0);
        self.last = Some(now);
        let elapsed = now.duration_since(self.start).as_secs_f32();
        // Der App vor dem Takt melden, ob sich ihr Semantic-Pass lohnt
        // (M17-B4 Tritt 2) — sie stellt ihre UI-Sammlung darauf ein.
        self.app.access_enabled(self.a11y_an);
        if self.dispatch(el, PlatformEvent::Tick { dt, elapsed }) == AppResponse::Exit {
            return; // dispatch hat el.exit() schon gerufen
        }
        // a11y-Baum fuellen (M17-B4): die App beschreibt ihre Tueren,
        // der Adapter nimmt sie nur, wenn ein Lesegeraet aktiv ist.
        let knoten = self.app.access_nodes();
        *feste(&self.knoten) = knoten;
        if let Some(access) = self.access.as_mut() {
            let baum = Arc::clone(&self.knoten);
            let titel = self.options.title.clone();
            access.update_if_active(move || baum_bauen(&feste(&baum), &titel));
        }
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// AccessKit-Anfragen laufen ueber den Event-Loop-Proxy ein
    /// (M17-B4): das Lesegeraet verlangt den Anfangsbaum — wir liefern
    /// den letzten Frame und merken uns, dass jetzt einer zuhoert
    /// (`a11y_an`, Tritt 2); beim Abschalten endet das. Aktionen
    /// (Tritt 3) werden auf die Widget-Id des letzten Frames rueck-
    /// uebersetzt und der App gemeldet; Increment/Decrement und
    /// Co. zaehlen als Aktivierung, Feinheiten folgen mit echten Skalen.
    fn user_event(&mut self, _el: &ActiveEventLoop, ev: accesskit_winit::Event) {
        match ev.window_event {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.a11y_an = true;
                if let Some(access) = self.access.as_mut() {
                    let baum = Arc::clone(&self.knoten);
                    let titel = self.options.title.clone();
                    access.update_if_active(move || baum_bauen(&feste(&baum), &titel));
                }
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                self.a11y_an = false;
            }
            accesskit_winit::WindowEvent::ActionRequested(req) => {
                // Das Lesegeraet hat eine Tuer gewaehlt: Knoten-Nummer
                // auf die Widget-Id des letzten Frames rueckuebersetzen
                // und der App melden (M17-B4 Tritt 3).
                let id = knoten_id(&feste(&self.knoten), req.target_node).map(str::to_string);
                if let Some(id) = id {
                    let aktion = if matches!(req.action, accesskit::Action::Focus) {
                        AccessAction::Focus
                    } else {
                        AccessAction::Activate
                    };
                    self.app.access_action(&id, aktion);
                }
            }
        }
    }

    fn exiting(&mut self, _el: &ActiveEventLoop) {
        self.exit = true;
    }
}

/// Fenster-Event-Loop ausführen; Fehler als String (App-Code ist sync).
/// Der Loop traegt den AccessKit-Event-Typ mit (M17-B4) — ohne
/// Lesegeraet liefert er nie einen solchen Event.
pub fn run(app: &mut dyn App, options: WindowOptions) -> Result<(), String> {
    let event_loop = EventLoop::<accesskit_winit::Event>::with_user_event()
        .build()
        .map_err(|e| format!("EventLoop: {e}"))?;
    let proxy = event_loop.create_proxy();
    let mut session = Session {
        app,
        options,
        window: None,
        scale: 1.0,
        start: Instant::now(),
        last: None,
        exit: false,
        access: None,
        a11y_an: false,
        proxy,
        knoten: Arc::new(Mutex::new(Vec::new())),
        #[cfg(target_os = "linux")]
        gamepads: None,
    };
    event_loop
        .run_app(&mut session)
        .map_err(|e| format!("Event-Loop: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mappt_mausbutton_und_scrolledeltas() {
        assert_eq!(map_button(WMouseButton::Left), MouseButton::Left);
        assert_eq!(map_button(WMouseButton::Other(9)), MouseButton::Other(9));
    }

    #[test]
    fn mappt_tastencodes() {
        assert_eq!(map_key(KeyCode::KeyW), Some(Key::W));
        assert_eq!(map_key(KeyCode::Escape), Some(Key::Escape));
        assert_eq!(map_key(KeyCode::NumpadEnter), Some(Key::NumpadEnter));
        assert_eq!(map_key(KeyCode::Quote), Some(Key::Apostrophe));
        assert_eq!(map_key(KeyCode::MediaPlayPause), None);
    }

    #[test]
    fn a11y_baum_traegt_knoten_unter_der_fensterwurzel() {
        let knoten = vec![
            AccessNode::new("k", AccessRole::Button, "Speichern", [0.0, 0.0, 8.0, 4.0]),
            AccessNode::new("c", AccessRole::CheckBox, "Raster", [0.0, 6.0, 4.0, 10.0])
                .checked(true),
            AccessNode::new("s", AccessRole::Slider, "Zeit", [0.0, 12.0, 20.0, 14.0])
                .value(3.5)
                .focused(true),
            AccessNode::new(
                "b",
                AccessRole::ScrollArea,
                "Ansicht",
                [24.0, 0.0, 300.0, 200.0],
            ),
        ];
        let update = baum_bauen(&knoten, "RE-Editor");
        assert_eq!(update.nodes.len(), 5);
        assert_eq!(update.nodes[0].0, WURZEL);
        assert_eq!(update.nodes[0].1.role(), Role::Window);
        assert_eq!(update.nodes[0].1.label(), Some("RE-Editor"));
        assert_eq!(
            update.nodes[0].1.children(),
            &[NodeId(2), NodeId(3), NodeId(4), NodeId(5)]
        );
        assert_eq!(update.nodes[1].1.role(), Role::Button);
        assert_eq!(update.nodes[1].1.label(), Some("Speichern"));
        assert_eq!(update.nodes[2].1.toggled(), Some(Toggled::True));
        assert_eq!(update.nodes[3].1.numeric_value(), Some(3.5));
        assert_eq!(update.nodes[4].1.role(), Role::ScrollView);
        assert_eq!(
            update.nodes[1].1.bounds(),
            Some(Rect::new(0.0, 0.0, 8.0, 4.0))
        );
        // Der Fokus wandert zum markierten Knoten, nicht zur Wurzel.
        assert_eq!(update.focus, NodeId(4));
    }

    #[test]
    fn aktion_findet_die_widget_id_ihres_knotens() {
        let knoten = vec![
            AccessNode::new("a", AccessRole::Button, "A", [0.0, 0.0, 1.0, 1.0]),
            AccessNode::new("b", AccessRole::Button, "B", [0.0, 0.0, 1.0, 1.0]),
        ];
        assert_eq!(knoten_id(&knoten, NodeId(2)), Some("a"));
        assert_eq!(knoten_id(&knoten, NodeId(3)), Some("b"));
        assert_eq!(
            knoten_id(&knoten, WURZEL),
            None,
            "die Wurzel hat keine Tuer"
        );
        assert_eq!(
            knoten_id(&knoten, NodeId(9)),
            None,
            "ueber dem Ring ist Ruhe"
        );
    }

    #[test]
    fn leerer_frame_haelt_nur_wurzel_und_wurzelfokus() {
        let update = baum_bauen(&[], "Kahl");
        assert_eq!(update.nodes.len(), 1);
        assert_eq!(update.nodes[0].0, WURZEL);
        assert!(update.nodes[0].1.children().is_empty());
        assert_eq!(update.focus, WURZEL);
        assert_eq!(update.tree_id, TreeId::ROOT);
    }

    #[test]
    fn checked_heisst_bei_tabs_und_zeilen_ausgewaehlt() {
        let knoten = vec![
            AccessNode::new("t", AccessRole::Tab, "Datei", [0.0, 0.0, 4.0, 2.0]).checked(true),
            AccessNode::new(
                "z",
                AccessRole::ListItem,
                "Entitaet 3",
                [0.0, 3.0, 9.0, 5.0],
            )
            .checked(true),
            AccessNode::new("f", AccessRole::TextInput, "", [0.0, 6.0, 20.0, 9.0]).text("hallo"),
        ];
        let update = baum_bauen(&knoten, "T");
        assert_eq!(update.nodes[1].1.role(), Role::Tab);
        assert_eq!(update.nodes[1].1.is_selected(), Some(true));
        assert_eq!(update.nodes[1].1.toggled(), None);
        assert_eq!(update.nodes[2].1.role(), Role::ListItem);
        assert_eq!(update.nodes[2].1.is_selected(), Some(true));
        // Der Textinhalt eines Editierfelds landet im Wert, nicht im Namen.
        assert_eq!(update.nodes[3].1.role(), Role::TextInput);
        assert_eq!(update.nodes[3].1.value(), Some("hallo"));
    }
}
