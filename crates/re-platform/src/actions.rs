//! Die Aktions-Naht (M21-1) — Spiele fragen nach Aktionen, nie nach Geräten.
//!
//! Das Modell aus [`crate::input`] liefert physische Ereignisse (Taste,
//! Maustaste, Gamepad-Knopf/Achse, Finger). Diese Schicht legt darüber eine
//! benannte Aktions-Zuordnung: `jump` ist `Space` **oder** der Südknopf **oder**
//! ein Bildschirm-Tipp — welches Gerät gerade sprach, weiß das Spiel nicht.
//! Genau das meint „geräte-freie Aktions-Naht": dieselben Türen für Maus,
//! Tastatur, Gamepad und Touch, und alle Türen sind zur Laufzeit umbelegbar
//! ([`ActionMap::set`], Textformat über [`ActionMap::to_text`] /
//! [`ActionMap::from_text`] für Einstellungs- und Spielstand-Dokumente).
//!
//! Pro Frame sampelt ein [`Seam`] den [`InputState`] und bietet
//! [`Seam::value`] (analog, 0..=1), [`Seam::down`], sowie die Flanken
//! [`Seam::pressed`] / [`Seam::released`]. Sticks bekommen eine Achsen-
//! Totzone, Trigger einen kleinen Abschnitt; digitale Atome zählen als 1.0.

use std::collections::HashMap;

use crate::input::{GamepadAxis, GamepadButton, InputState, Key, MouseButton};

/// Totzone für Sticks (pro Achse), Abschnitt für Trigger.
pub const STICK_DEADZONE: f32 = 0.2;
pub const TRIGGER_CUTOFF: f32 = 0.02;

/// Welche Hälfte einer Achse die Aktion zieht (z. B. links = Minus von `left_x`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pole {
    Pos,
    Neg,
}

/// Ein physikalisches Einzelwerkzeug — die kleinste Belegungs-Körnung.
///
/// `pad: None` bedeutet „jedes Gamepad" (geräte-frei); `Some(n)` bindet an
/// die Treiber-Laufnummer n (Spieler 1 an Pad 0 usf.).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Atom {
    Key(Key),
    Mouse(MouseButton),
    Pad {
        pad: Option<u32>,
        button: GamepadButton,
    },
    Axis {
        pad: Option<u32>,
        axis: GamepadAxis,
        pole: Pole,
    },
    /// Irgendein Finger auf dem Schirm.
    AnyTouch,
}

impl Atom {
    /// Momentan wirksam? Der Rückgabewert ist 0.0..=1.0 (analog) und
    /// `down` ist, streng, `wert > 0`.
    fn sample(&self, s: &InputState) -> f32 {
        match *self {
            Atom::Key(k) => f32::from(s.pressed(k)),
            Atom::Mouse(b) => f32::from(s.button(b)),
            Atom::Pad { pad, button } => match pad {
                Some(n) => f32::from(s.pad_button(n, button)),
                None => f32::from(s.pad_button_any(button)),
            },
            Atom::Axis { pad, axis, pole } => {
                let mut best = 0.0f32;
                for (id, p) in &s.pads {
                    if let Some(n) = pad {
                        if *id != n {
                            continue;
                        }
                    }
                    let v = shaped(p.axis(axis), axis);
                    let half = match pole {
                        Pole::Pos => v.max(0.0),
                        Pole::Neg => -v.min(0.0),
                    };
                    best = best.max(half);
                }
                best
            }
            Atom::AnyTouch => f32::from(s.any_touch()),
        }
    }
}

/// Totzone/Abschnitt auf den rohen Achswert (Sticks -1..=1, Trigger 0..=1).
fn shaped(v: f32, axis: GamepadAxis) -> f32 {
    let dead = match axis {
        GamepadAxis::LeftTrigger | GamepadAxis::RightTrigger => TRIGGER_CUTOFF,
        _ => STICK_DEADZONE,
    };
    if v.abs() < dead {
        0.0
    } else {
        v
    }
}

/// Eine Aktion existiert auch ohne Belegung — dann bleibt sie still.
#[derive(Debug, Clone)]
pub struct ActionMap {
    entries: Vec<(String, Vec<Atom>)>,
}

impl Default for ActionMap {
    fn default() -> Self {
        Self::new()
    }
}

impl ActionMap {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Aktionsnamen: Buchstaben, Ziffern, `_`, nicht leer — damit das
    /// Textformat ohneescaping auskommt.
    fn valid_name(name: &str) -> bool {
        !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    }

    /// Legt an (überschreibt eine bestehende Belegung). Still ignoriert bei
    /// ungültigem Namen — [`Self::try_bind`] ist die redliche Tür.
    pub fn bind(&mut self, name: &str, atoms: impl IntoIterator<Item = Atom>) {
        let _ = self.try_bind(name, atoms);
    }

    pub fn try_bind(
        &mut self,
        name: &str,
        atoms: impl IntoIterator<Item = Atom>,
    ) -> Result<(), String> {
        if !Self::valid_name(name) {
            return Err(format!("ungueltiger Aktionsname: {name:?}"));
        }
        self.set(name, atoms);
        Ok(())
    }

    /// Setzt die Belegung einer vorhandenen oder neuen Aktion.
    pub fn set(&mut self, name: &str, atoms: impl IntoIterator<Item = Atom>) {
        if let Some(e) = self.entries.iter_mut().find(|(n, _)| n == name) {
            e.1 = atoms.into_iter().collect();
        } else {
            self.entries
                .push((name.to_string(), atoms.into_iter().collect()));
        }
    }

    pub fn binding(&self, name: &str) -> Option<&[Atom]> {
        self.entries
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, a)| a.as_slice())
    }

    pub fn remove(&mut self, name: &str) {
        self.entries.retain(|(n, _)| n != name);
    }

    pub fn actions(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(n, _)| n.as_str())
    }

    /// Belegungsvorschlag für einen typischen Spiel-Kreislauf (M21-Demos):
    /// Bewegung analog (WASD und linker Stick), Sprung, Pause, Aufnehmen.
    pub fn starter() -> Self {
        let mut m = Self::new();
        m.set(
            "forward",
            [
                Atom::Key(Key::W),
                Atom::Axis {
                    pad: None,
                    axis: GamepadAxis::LeftY,
                    pole: Pole::Neg,
                },
            ],
        );
        m.set(
            "back",
            [
                Atom::Key(Key::S),
                Atom::Axis {
                    pad: None,
                    axis: GamepadAxis::LeftY,
                    pole: Pole::Pos,
                },
            ],
        );
        m.set(
            "left",
            [
                Atom::Key(Key::A),
                Atom::Axis {
                    pad: None,
                    axis: GamepadAxis::LeftX,
                    pole: Pole::Neg,
                },
            ],
        );
        m.set(
            "right",
            [
                Atom::Key(Key::D),
                Atom::Axis {
                    pad: None,
                    axis: GamepadAxis::LeftX,
                    pole: Pole::Pos,
                },
            ],
        );
        m.set(
            "jump",
            [
                Atom::Key(Key::Space),
                Atom::Pad {
                    pad: None,
                    button: GamepadButton::South,
                },
                Atom::AnyTouch,
            ],
        );
        m.set(
            "pause",
            [
                Atom::Key(Key::Escape),
                Atom::Pad {
                    pad: None,
                    button: GamepadButton::Start,
                },
            ],
        );
        m.set(
            "interact",
            [
                Atom::Key(Key::E),
                Atom::Pad {
                    pad: None,
                    button: GamepadButton::North,
                },
            ],
        );
        m
    }

    /// Textformat für Einstellungs-Dokumente (ein Kind des savegame-Pfads):
    /// zeilenweise `name=atom;atom`, `#` leitet Kommentare.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for (name, atoms) in &self.entries {
            out.push_str(name);
            out.push('=');
            for (i, a) in atoms.iter().enumerate() {
                if i > 0 {
                    out.push(';');
                }
                out.push_str(&atom_token(a));
            }
            out.push('\n');
        }
        out
    }

    /// Liest [`Self::to_text`]-Text zurück; Fehler nennen Zeile und Grund.
    pub fn from_text(text: &str) -> Result<Self, String> {
        let mut m = Self::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (name, rest) = line
                .split_once('=')
                .ok_or_else(|| format!("Zeile {}: erwartet name=...: {line:?}", i + 1))?;
            if !Self::valid_name(name) {
                return Err(format!("Zeile {}: ungueltiger Aktionsname {name:?}", i + 1));
            }
            let mut atoms = Vec::new();
            if !rest.trim().is_empty() {
                for tok in rest.split(';') {
                    atoms.push(parse_atom(tok.trim()).ok_or_else(|| {
                        format!("Zeile {}: unbekanntes Belegungs-Wort {tok:?}", i + 1)
                    })?);
                }
            }
            m.entries.push((name.to_string(), atoms));
        }
        Ok(m)
    }
}

// ---------------------------------------------------------------------------
// Textformat-Atome
// ---------------------------------------------------------------------------

fn atom_token(a: &Atom) -> String {
    match *a {
        Atom::Key(k) => format!("key:{}", key_name(k)),
        Atom::Mouse(b) => format!("mouse:{}", mouse_name(b)),
        Atom::Pad { pad, button } => match pad {
            Some(n) => format!("pad@{n}:{}", button_name(button)),
            None => format!("pad:{}", button_name(button)),
        },
        Atom::Axis { pad, axis, pole } => {
            let p = match pad {
                Some(n) => format!("axis@{n}"),
                None => "axis".to_string(),
            };
            let pol = match pole {
                Pole::Pos => '+',
                Pole::Neg => '-',
            };
            format!("{p}:{}{pol}", axis_name(axis))
        }
        Atom::AnyTouch => "touch".to_string(),
    }
}

fn parse_atom(tok: &str) -> Option<Atom> {
    let (kind, rest) = match tok.split_once(':') {
        // "touch" hat keinen Doppelpunkt.
        None => {
            return if tok == "touch" {
                Some(Atom::AnyTouch)
            } else {
                None
            };
        }
        Some(kv) => kv,
    };
    let (kind, pad) = match kind.split_once('@') {
        Some((k, n)) => (k, Some(n.parse::<u32>().ok()?)),
        None => (kind, None),
    };
    match kind {
        "key" => Some(Atom::Key(key_by_name(rest)?)),
        "mouse" => Some(Atom::Mouse(mouse_by_name(rest)?)),
        "pad" => Some(Atom::Pad {
            pad,
            button: button_by_name(rest)?,
        }),
        "axis" => {
            let (name, pole) = match rest.strip_suffix('+') {
                Some(n) => (n, Pole::Pos),
                None => (rest.strip_suffix('-')?, Pole::Neg),
            };
            Some(Atom::Axis {
                pad,
                axis: axis_by_name(name)?,
                pole,
            })
        }
        _ => None,
    }
}

fn key_name(k: Key) -> &'static str {
    KEY_NAMES
        .iter()
        .find(|(_, x)| *x == k)
        .map(|(n, _)| *n)
        .unwrap_or("?")
}

fn key_by_name(n: &str) -> Option<Key> {
    KEY_NAMES.iter().find(|(x, _)| *x == n).map(|(_, k)| *k)
}

fn mouse_name(b: MouseButton) -> String {
    match b {
        MouseButton::Left => "Left".into(),
        MouseButton::Right => "Right".into(),
        MouseButton::Middle => "Middle".into(),
        MouseButton::Back => "Back".into(),
        MouseButton::Forward => "Forward".into(),
        MouseButton::Other(n) => format!("Other({n})"),
    }
}

fn mouse_by_name(n: &str) -> Option<MouseButton> {
    Some(match n {
        "Left" => MouseButton::Left,
        "Right" => MouseButton::Right,
        "Middle" => MouseButton::Middle,
        "Back" => MouseButton::Back,
        "Forward" => MouseButton::Forward,
        o => {
            let inner = o.strip_prefix("Other(")?.strip_suffix(')')?;
            MouseButton::Other(inner.parse().ok()?)
        }
    })
}

fn button_name(b: GamepadButton) -> &'static str {
    match b {
        GamepadButton::South => "South",
        GamepadButton::East => "East",
        GamepadButton::North => "North",
        GamepadButton::West => "West",
        GamepadButton::LeftShoulder => "LShoulder",
        GamepadButton::RightShoulder => "RShoulder",
        GamepadButton::LeftThumb => "LThumb",
        GamepadButton::RightThumb => "RThumb",
        GamepadButton::Select => "Select",
        GamepadButton::Start => "Start",
        GamepadButton::Guide => "Guide",
        GamepadButton::DPadUp => "DPadUp",
        GamepadButton::DPadDown => "DPadDown",
        GamepadButton::DPadLeft => "DPadLeft",
        GamepadButton::DPadRight => "DPadRight",
    }
}

fn button_by_name(n: &str) -> Option<GamepadButton> {
    Some(match n {
        "South" => GamepadButton::South,
        "East" => GamepadButton::East,
        "North" => GamepadButton::North,
        "West" => GamepadButton::West,
        "LShoulder" => GamepadButton::LeftShoulder,
        "RShoulder" => GamepadButton::RightShoulder,
        "LThumb" => GamepadButton::LeftThumb,
        "RThumb" => GamepadButton::RightThumb,
        "Select" => GamepadButton::Select,
        "Start" => GamepadButton::Start,
        "Guide" => GamepadButton::Guide,
        "DPadUp" => GamepadButton::DPadUp,
        "DPadDown" => GamepadButton::DPadDown,
        "DPadLeft" => GamepadButton::DPadLeft,
        "DPadRight" => GamepadButton::DPadRight,
        _ => return None,
    })
}

fn axis_name(a: GamepadAxis) -> &'static str {
    match a {
        GamepadAxis::LeftX => "left_x",
        GamepadAxis::LeftY => "left_y",
        GamepadAxis::RightX => "right_x",
        GamepadAxis::RightY => "right_y",
        GamepadAxis::LeftTrigger => "l_trigger",
        GamepadAxis::RightTrigger => "r_trigger",
    }
}

fn axis_by_name(n: &str) -> Option<GamepadAxis> {
    Some(match n {
        "left_x" => GamepadAxis::LeftX,
        "left_y" => GamepadAxis::LeftY,
        "right_x" => GamepadAxis::RightX,
        "right_y" => GamepadAxis::RightY,
        "l_trigger" => GamepadAxis::LeftTrigger,
        "r_trigger" => GamepadAxis::RightTrigger,
        _ => return None,
    })
}

/// Debug-/Text-Namen aller Tasten (physische Tasten, layout-frei).
/// Eine Tabelle — Schreiben und Lesen greifen auf dieselbe zu.
const KEY_NAMES: &[(&str, Key)] = &[
    ("A", Key::A),
    ("B", Key::B),
    ("C", Key::C),
    ("D", Key::D),
    ("E", Key::E),
    ("F", Key::F),
    ("G", Key::G),
    ("H", Key::H),
    ("I", Key::I),
    ("J", Key::J),
    ("K", Key::K),
    ("L", Key::L),
    ("M", Key::M),
    ("N", Key::N),
    ("O", Key::O),
    ("P", Key::P),
    ("Q", Key::Q),
    ("R", Key::R),
    ("S", Key::S),
    ("T", Key::T),
    ("U", Key::U),
    ("V", Key::V),
    ("W", Key::W),
    ("X", Key::X),
    ("Y", Key::Y),
    ("Z", Key::Z),
    ("Digit0", Key::Digit0),
    ("Digit1", Key::Digit1),
    ("Digit2", Key::Digit2),
    ("Digit3", Key::Digit3),
    ("Digit4", Key::Digit4),
    ("Digit5", Key::Digit5),
    ("Digit6", Key::Digit6),
    ("Digit7", Key::Digit7),
    ("Digit8", Key::Digit8),
    ("Digit9", Key::Digit9),
    ("F1", Key::F1),
    ("F2", Key::F2),
    ("F3", Key::F3),
    ("F4", Key::F4),
    ("F5", Key::F5),
    ("F6", Key::F6),
    ("F7", Key::F7),
    ("F8", Key::F8),
    ("F9", Key::F9),
    ("F10", Key::F10),
    ("F11", Key::F11),
    ("F12", Key::F12),
    ("Escape", Key::Escape),
    ("Enter", Key::Enter),
    ("Space", Key::Space),
    ("Tab", Key::Tab),
    ("Backspace", Key::Backspace),
    ("Delete", Key::Delete),
    ("Insert", Key::Insert),
    ("Home", Key::Home),
    ("End", Key::End),
    ("PageUp", Key::PageUp),
    ("PageDown", Key::PageDown),
    ("ArrowUp", Key::ArrowUp),
    ("ArrowDown", Key::ArrowDown),
    ("ArrowLeft", Key::ArrowLeft),
    ("ArrowRight", Key::ArrowRight),
    ("ControlLeft", Key::ControlLeft),
    ("ControlRight", Key::ControlRight),
    ("ShiftLeft", Key::ShiftLeft),
    ("ShiftRight", Key::ShiftRight),
    ("AltLeft", Key::AltLeft),
    ("AltRight", Key::AltRight),
    ("SuperLeft", Key::SuperLeft),
    ("SuperRight", Key::SuperRight),
    ("CapsLock", Key::CapsLock),
    ("NumLock", Key::NumLock),
    ("ScrollLock", Key::ScrollLock),
    ("Numpad0", Key::Numpad0),
    ("Numpad1", Key::Numpad1),
    ("Numpad2", Key::Numpad2),
    ("Numpad3", Key::Numpad3),
    ("Numpad4", Key::Numpad4),
    ("Numpad5", Key::Numpad5),
    ("Numpad6", Key::Numpad6),
    ("Numpad7", Key::Numpad7),
    ("Numpad8", Key::Numpad8),
    ("Numpad9", Key::Numpad9),
    ("NumpadAdd", Key::NumpadAdd),
    ("NumpadSubtract", Key::NumpadSubtract),
    ("NumpadMultiply", Key::NumpadMultiply),
    ("NumpadDivide", Key::NumpadDivide),
    ("NumpadEnter", Key::NumpadEnter),
    ("NumpadDecimal", Key::NumpadDecimal),
    ("Minus", Key::Minus),
    ("Equal", Key::Equal),
    ("LeftBracket", Key::LeftBracket),
    ("RightBracket", Key::RightBracket),
    ("Backslash", Key::Backslash),
    ("IntlBackslash", Key::IntlBackslash),
    ("Semicolon", Key::Semicolon),
    ("Apostrophe", Key::Apostrophe),
    ("Comma", Key::Comma),
    ("Dot", Key::Dot),
    ("Slash", Key::Slash),
    ("GraveAccent", Key::GraveAccent),
];

// ---------------------------------------------------------------------------
// Der Sampler
// ---------------------------------------------------------------------------

/// Ein Aktiosblatt nach einem Sample.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Frame {
    /// Analoge Stärke 0..=1 (digital: 0 oder 1).
    pub value: f32,
    /// Wirksam, solange value > 0.
    pub down: bool,
}

/// Der Sampler über einer [`ActionMap`]: [`Self::poll`] einmal pro Takt,
/// dann Fragen stellen. Flanken ([`Self::pressed`]) vergleichen zwei Polls.
#[derive(Debug, Default)]
pub struct Seam {
    map: ActionMap,
    now: HashMap<String, Frame>,
    was: HashMap<String, Frame>,
}

impl Seam {
    pub fn new(map: ActionMap) -> Self {
        Self {
            map,
            now: HashMap::new(),
            was: HashMap::new(),
        }
    }

    pub fn map(&self) -> &ActionMap {
        &self.map
    }

    /// Belegung zur Laufzeit umbiegen (Optionen-Menü, M21-5). Die Flanken
    /// bleiben sauber: der nächste Poll vergleicht gegen das letzte Jetzt.
    pub fn map_mut(&mut self) -> &mut ActionMap {
        &mut self.map
    }

    /// Zustand einsammeln; war/weiter rücken die Flanken-Fenster.
    pub fn poll(&mut self, s: &InputState) {
        std::mem::swap(&mut self.now, &mut self.was);
        self.now.clear();
        for (name, atoms) in &self.map.entries {
            let value = atoms.iter().map(|a| a.sample(s)).fold(0.0f32, f32::max);
            self.now.insert(
                name.clone(),
                Frame {
                    value,
                    down: value > 0.0,
                },
            );
        }
    }

    fn frame(&self, name: &str) -> Frame {
        self.now.get(name).copied().unwrap_or_default()
    }

    pub fn value(&self, name: &str) -> f32 {
        self.frame(name).value
    }

    pub fn down(&self, name: &str) -> bool {
        self.frame(name).down
    }

    /// Flanke: in diesem Takt wirksam geworden.
    pub fn pressed(&self, name: &str) -> bool {
        self.frame(name).down && !self.was.get(name).is_some_and(|f| f.down)
    }

    /// Flanke: in diesem Takt freigeworden.
    pub fn released(&self, name: &str) -> bool {
        !self.frame(name).down && self.was.get(name).is_some_and(|f| f.down)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::{GamepadButton, InputEvent, TouchPhase};

    fn state_with(events: &[InputEvent]) -> InputState {
        let mut s = InputState::default();
        for e in events {
            s.apply(e);
        }
        s
    }

    #[test]
    fn eine_aktion_viele_tueren() {
        let mut map = ActionMap::new();
        map.bind(
            "jump",
            [
                Atom::Key(Key::Space),
                Atom::Pad {
                    pad: None,
                    button: GamepadButton::South,
                },
                Atom::AnyTouch,
            ],
        );
        let mut seam = Seam::new(map);

        // Tastatur oeffnet dieselbe Tuer wie Gamepad und Finger.
        for probe in [
            state_with(&[InputEvent::Key {
                key: Key::Space,
                pressed: true,
                repeat: false,
            }]),
            state_with(&[InputEvent::PadButton {
                pad: 3,
                button: GamepadButton::South,
                pressed: true,
            }]),
            state_with(&[InputEvent::Touch {
                id: 1,
                phase: TouchPhase::Started,
                x: 4.0,
                y: 8.0,
            }]),
        ] {
            seam.poll(&probe);
            assert!(seam.down("jump"), "Tuer klemmt");
            assert_eq!(seam.value("jump"), 1.0);
        }
        seam.poll(&state_with(&[]));
        assert!(seam.released("jump"));
    }

    #[test]
    fn stick_analog_mit_totzone_und_pol() {
        let mut map = ActionMap::new();
        map.bind(
            "left",
            [Atom::Axis {
                pad: None,
                axis: GamepadAxis::LeftX,
                pole: Pole::Neg,
            }],
        );
        map.bind(
            "right",
            [Atom::Axis {
                pad: None,
                axis: GamepadAxis::LeftX,
                pole: Pole::Pos,
            }],
        );
        let mut seam = Seam::new(map);

        let halb_links = state_with(&[InputEvent::PadAxis {
            pad: 0,
            axis: GamepadAxis::LeftX,
            value: -0.6,
        }]);
        seam.poll(&halb_links);
        assert!((seam.value("left") - 0.6).abs() < 1e-6);
        assert_eq!(seam.value("right"), 0.0);

        // Innerhalb der Totzone regt sich nichts.
        let pieps = state_with(&[InputEvent::PadAxis {
            pad: 0,
            axis: GamepadAxis::LeftX,
            value: -0.1,
        }]);
        seam.poll(&pieps);
        assert_eq!(seam.value("left"), 0.0);

        // Zwei Pads, zwei Spieler: pad@1 bindet nur das zweite.
        let mut map2 = ActionMap::new();
        map2.bind(
            "p2",
            [Atom::Pad {
                pad: Some(1),
                button: GamepadButton::East,
            }],
        );
        let mut seam2 = Seam::new(map2);
        let probe = state_with(&[InputEvent::PadButton {
            pad: 0,
            button: GamepadButton::East,
            pressed: true,
        }]);
        seam2.poll(&probe);
        assert!(!seam2.down("p2"));
    }

    #[test]
    fn belegung_text_roundtrip() {
        let mut map = ActionMap::starter();
        // Nach dem Ruckspielen muss jede Tur wortgleich wiederkommen.
        let text = map.to_text();
        let back = ActionMap::from_text(&text).expect("Roundtrip");
        for name in map
            .actions()
            .collect::<Vec<_>>()
            .iter()
            .map(|s| s.to_string())
        {
            assert_eq!(back.binding(&name), map.binding(&name), "Aktion {name}");
        }
        // Umbelegen von Hand — genau das tut das spaetere Optionen-Menue.
        map.set(
            "jump",
            [Atom::Pad {
                pad: Some(0),
                button: GamepadButton::West,
            }],
        );
        let t = map.to_text();
        assert!(t.contains("jump=pad@0:West"), "{t}");
        let seam_probe = state_with(&[InputEvent::PadButton {
            pad: 0,
            button: GamepadButton::West,
            pressed: true,
        }]);
        let mut seam = Seam::new(ActionMap::from_text(&t).unwrap());
        seam.poll(&seam_probe);
        assert!(seam.down("jump"));
        assert!(seam.pressed("jump"));
    }

    #[test]
    fn textfehler_nennen_zeile() {
        assert!(ActionMap::from_text("jump Space").is_err());
        let e = ActionMap::from_text("jump=key:Space\nhalt=key:Unmoeglich").unwrap_err();
        assert!(e.contains("Zeile 2"), "{e}");
        // Kommentare und Leerraum sind erlaubt.
        let m = ActionMap::from_text("# starter\n\n solo=touch\n").unwrap();
        assert_eq!(m.binding("solo"), Some([Atom::AnyTouch].as_slice()));
        // Ungueltige Namen werden abgewehrt, nicht verschluckt.
        let mut m2 = ActionMap::new();
        assert!(m2.try_bind("mit leer", []).is_err());
        assert!(m2.try_bind("sauber_1", [Atom::AnyTouch]).is_ok());
    }
}
