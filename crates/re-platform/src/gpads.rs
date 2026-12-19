//! Gamepad-Treiber für Linux: rohes evdev → [`InputEvent`] — ohne Zusatz-Abhängigkeit.
//!
//! winit kennt Gamepads nur über das `gamepad`-Feature (gilrs), und das
//! gehört nicht zu unserer eingefrorenen Werkzeugkette (AGENTS.md: nichts
//! nachinstallieren). Der Linux-Kern spricht aber ohnehin evdev: jedes
//! Gamepad liegt als `/dev/input/eventN` mit 24-Byte-Datensätzen aus.
//! Die Erkennung liest sysfs (Name + Capability-Masken, reine Datei-Lektüre),
//! das Lesen geschieht in einem Leser-Faden je Pad und wandert über einen
//! mpsc-Kanal in die winit-Schleife ([`crate::desktop`]) — dieselbe Tür wie
//! die Maus: [`PlatformEvent::Input`](crate::app::PlatformEvent::Input).
//!
//! Die Übersetzungs-Funktionen unten sind pur und auf jedem Zielpfad testbar;
//! nur [`spawn`] existiert wirklich auf Linux.

use crate::input::{GamepadAxis, GamepadButton, InputEvent};

/// evdev-Ereignistypen (linux/input-event-codes.h).
pub const EV_KEY: u16 = 0x01;
pub const EV_ABS: u16 = 0x03;

/// Achscodes: Hüte (D-Pads älterer Pads) kommen als ABS_HAT0X/Y daher.
pub const ABS_HAT0X: u16 = 0x10;
pub const ABS_HAT0Y: u16 = 0x11;

/// Knopf-Code → RE-Knopf. Die 0x13x-Familie ist der Standard-Gamepad-Satz
/// (BTN_SOUTH..BTN_THUMBR), D-Pad-Knöpfe laufen ab 0x258.
pub fn button_from_code(code: u16) -> Option<GamepadButton> {
    Some(match code {
        0x130 => GamepadButton::South, // BTN_SOUTH / BTN_A
        0x131 => GamepadButton::East,  // BTN_EAST / BTN_B
        0x133 => GamepadButton::North, // BTN_NORTH / BTN_Y
        0x134 => GamepadButton::West,  // BTN_WEST / BTN_X
        0x136 => GamepadButton::LeftShoulder,
        0x137 => GamepadButton::RightShoulder,
        0x13A => GamepadButton::Select,
        0x13B => GamepadButton::Start,
        0x13C => GamepadButton::Guide,
        0x13D => GamepadButton::LeftThumb,
        0x13E => GamepadButton::RightThumb,
        0x258 => GamepadButton::DPadUp,
        0x259 => GamepadButton::DPadDown,
        0x25A => GamepadButton::DPadLeft,
        0x25B => GamepadButton::DPadRight,
        _ => return None,
    })
}

/// Achs-Code → RE-Achse (Standard-Achsen; Hüte separat).
pub fn axis_from_code(code: u16) -> Option<GamepadAxis> {
    Some(match code {
        0x00 => GamepadAxis::LeftX,  // ABS_X
        0x01 => GamepadAxis::LeftY,  // ABS_Y
        0x03 => GamepadAxis::RightX, // ABS_RX
        0x04 => GamepadAxis::RightY, // ABS_RY
        0x02 => GamepadAxis::LeftTrigger,
        0x05 => GamepadAxis::RightTrigger,
        _ => return None,
    })
}

fn is_trigger(a: GamepadAxis) -> bool {
    matches!(a, GamepadAxis::LeftTrigger | GamepadAxis::RightTrigger)
}

/// Rohe Achsgröße (sysfs-Minimum bis Maximum) → genormt:
/// Sticks -1..=1 (Mitte = Ruhelage), Trigger 0..=1.
pub fn normalize(raw: i32, lo: i32, hi: i32, axis: GamepadAxis) -> f32 {
    let span = (hi - lo).max(1) as f32;
    let t = (raw - lo) as f32 / span;
    if is_trigger(axis) {
        t.clamp(0.0, 1.0)
    } else {
        (t * 2.0 - 1.0).clamp(-1.0, 1.0)
    }
}

/// Ein roher evdev-Datensatz (Zeitstempel bewusst weggeworfen).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Evdev {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

/// 24-Byte-Datensatz (x86_64: 16 Byte Zeitstempel + u16 + u16 + i32, LE).
pub fn parse_record(b: &[u8]) -> Option<Evdev> {
    if b.len() < 24 {
        return None;
    }
    Some(Evdev {
        kind: u16::from_le_bytes([b[16], b[17]]),
        code: u16::from_le_bytes([b[18], b[19]]),
        value: i32::from_le_bytes([b[20], b[21], b[22], b[23]]),
    })
}

/// sysfs-Capability-Maske ("ffffffff ffffffff 0000000f"-Worte, höchstes
/// Wort zuerst, weggelassene Höchstworte sind Null) — Bit gesetzt?
pub fn mask_has(mask: &str, bit: u32) -> bool {
    let words: Vec<u32> = mask
        .split_whitespace()
        .filter_map(|w| u32::from_str_radix(w, 16).ok())
        .collect();
    let high = words.len();
    if high == 0 {
        return false;
    }
    let want = (bit / 32) as usize;
    if want >= high {
        return false;
    }
    (words[high - 1 - want] >> (bit % 32)) & 1 == 1
}

/// Pad-Erkennung: Süd-Knopf im Key-Satz und Achsen im Ev-Satz — damit
/// bleiben Mäuse und Tastaturen (auch mit Extra-Knöpfen) außen vor.
pub fn looks_like_gamepad(ev_mask: &str, key_mask: &str) -> bool {
    mask_has(ev_mask, EV_ABS as u32) && mask_has(key_mask, 0x130)
}

/// Ein Hütelchen (Hut-Achse) zerlegt sich in zwei Knopf-Übergänge:
/// Wert -1/0/+1 → (Erster gedrückt?, Zweiter gedrückt?).
pub fn hat_to_buttons(hat_x: bool, value: i32) -> (GamepadButton, GamepadButton, bool, bool) {
    if hat_x {
        (
            GamepadButton::DPadLeft,
            GamepadButton::DPadRight,
            value < 0,
            value > 0,
        )
    } else {
        (
            GamepadButton::DPadUp,
            GamepadButton::DPadDown,
            value < 0,
            value > 0,
        )
    }
}

// ---------------------------------------------------------------------------
// Linux-Rückseite: sysfs-Erkennung + Leser-Faden pro Pad
// ---------------------------------------------------------------------------

/// Achswerte-Bereiche aus sysfs (sonst Standard-Annahmen). Die Einträge
/// heißen "axis-<hex>"; die Ziffernzahl variiert nach Kernel, darum wird
/// der Suffix tolerant als Hex gelesen statt starr formatiert.
#[cfg(target_os = "linux")]
fn axis_range(device_dir: &std::path::Path, code: u16) -> (i32, i32) {
    let read = |dir: &std::path::Path, f: &str| {
        std::fs::read_to_string(dir.join(f))
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
    };
    if let Ok(rd) = std::fs::read_dir(device_dir.join("abs")) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Some(suffix) = name.strip_prefix("axis-") else {
                continue;
            };
            if u32::from_str_radix(suffix, 16).ok() != Some(code as u32) {
                continue;
            }
            if let (Some(lo), Some(hi)) = (read(&e.path(), "minimum"), read(&e.path(), "maximum")) {
                if hi > lo {
                    return (lo, hi);
                }
            }
            break;
        }
    }
    match axis_from_code(code) {
        Some(a) if is_trigger(a) => (0, 255),
        _ => (-32768, 32767),
    }
}

/// Pad-Klartextname (fürs Protokoll im Fehlerfall).
#[cfg(target_os = "linux")]
fn device_name(device_dir: &std::path::Path) -> String {
    std::fs::read_to_string(device_dir.join("name"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn read_mask(device_dir: &std::path::Path, cap: &str) -> String {
    std::fs::read_to_string(device_dir.join("capabilities").join(cap))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Ein Datensatz-Strom → InputEvents; der Hut-Zustand lebt im Decoder,
/// damit die Knopf-Übergänge korrekt herauskommen.
#[derive(Debug, Default)]
pub struct PadDecoder {
    hat_x: i32,
    hat_y: i32,
}

impl PadDecoder {
    /// Rohe evdev-Ereignisse (ein Lese-Vorgang) → Engine-Ereignisse.
    /// `axis_range` liefert je Achscode den sysfs-Bereich.
    pub fn decode(
        &mut self,
        pad: u32,
        bytes: &[u8],
        axis_range: impl Fn(u16) -> (i32, i32),
    ) -> Vec<InputEvent> {
        let mut out = Vec::new();
        for rec in bytes.chunks_exact(24) {
            let Some(ev) = parse_record(rec) else {
                continue;
            };
            match ev.kind {
                EV_KEY => {
                    if let Some(b) = button_from_code(ev.code) {
                        out.push(InputEvent::PadButton {
                            pad,
                            button: b,
                            pressed: ev.value != 0,
                        });
                    }
                }
                EV_ABS => match ev.code {
                    ABS_HAT0X | ABS_HAT0Y => {
                        let hat_x = ev.code == ABS_HAT0X;
                        let cur = if hat_x {
                            &mut self.hat_x
                        } else {
                            &mut self.hat_y
                        };
                        *cur = ev.value;
                        let (a, b, a_on, b_on) = hat_to_buttons(hat_x, ev.value);
                        out.push(InputEvent::PadButton {
                            pad,
                            button: a,
                            pressed: a_on,
                        });
                        out.push(InputEvent::PadButton {
                            pad,
                            button: b,
                            pressed: b_on,
                        });
                    }
                    code => {
                        if let Some(ax) = axis_from_code(code) {
                            let (lo, hi) = axis_range(code);
                            out.push(InputEvent::PadAxis {
                                pad,
                                axis: ax,
                                value: normalize(ev.value, lo, hi, ax),
                            });
                        }
                    }
                },
                _ => {}
            }
        }
        out
    }
}

/// Treiber-Faden starten: erkannter Zu-/Abgang wandert in `tx`.
/// `ping` ist die Abmelde-Klingel (sync_channel(1)): die Fensterschleife
/// leert sie pro Takt; geht das Klingeln nicht mehr, ist sie fort — und
/// alle Fäden enden. Ohne Abmelder bliebe ein lauschender Faden übrig.
#[cfg(target_os = "linux")]
pub fn spawn(
    tx: std::sync::mpsc::Sender<InputEvent>,
    ping: std::sync::mpsc::SyncSender<()>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("re-gamepads".into())
        .spawn(move || monitor(tx, ping))
        .expect("Gamepad-Erkennungsfaden")
}

#[cfg(target_os = "linux")]
fn monitor(tx: std::sync::mpsc::Sender<InputEvent>, ping: std::sync::mpsc::SyncSender<()>) {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::time::Duration;

    // Sysfs-Pfad -> Pad-Laufnummer (stabil für die Programmdauer).
    let mut known: BTreeMap<std::path::PathBuf, u32> = BTreeMap::new();
    let mut next_pad = 0u32;
    loop {
        let Ok(rd) = std::fs::read_dir("/sys/class/input") else {
            return; // kein evdev auf dieser Maschine — ruhig bleiben
        };
        for sys in rd.flatten().map(|e| e.path()) {
            let device = sys.join("device");
            if !known.contains_key(&sys)
                && looks_like_gamepad(&read_mask(&device, "ev"), &read_mask(&device, "key"))
            {
                let pad = next_pad;
                next_pad += 1;
                known.insert(sys.clone(), pad);
                let Some(name) = sys.file_name() else {
                    continue;
                };
                reader_thread(Path::new("/dev/input").join(name), device, pad, tx.clone());
            }
        }
        // Weggezogene Pads: der Leser meldet sein PadLost selbst (ENODEV);
        // hier fällt nur die Merkliste, damit ein Neuanstecken neu zählt.
        known.retain(|sys, _| sys.exists());
        match ping.try_send(()) {
            Ok(()) | Err(std::sync::mpsc::TrySendError::Full(())) => {}
            Err(std::sync::mpsc::TrySendError::Disconnected(())) => return,
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Lese-Faden: blockierendes Read auf dem Geräteknoten, jeder Satz → tx.
/// Fehler (abgestöpselt) melden PadLost und beenden den Faden.
#[cfg(target_os = "linux")]
fn reader_thread(
    node: std::path::PathBuf,
    device: std::path::PathBuf,
    pad: u32,
    tx: std::sync::mpsc::Sender<InputEvent>,
) {
    use std::io::Read;
    std::thread::Builder::new()
        .name(format!("re-gamepad-{pad}"))
        .spawn(move || {
            let mut file = match std::fs::File::open(&node) {
                Ok(f) => f,
                Err(e) => {
                    eprintln!(
                        "Gamepad {} konnte nicht geoeffnet werden ({}): {e}",
                        device_name(&device),
                        node.display()
                    );
                    let _ = tx.send(InputEvent::PadLost { pad });
                    return;
                }
            };
            let mut decoder = PadDecoder::default();
            let mut buf = [0u8; 24 * 64];
            loop {
                match file.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let _ = tx.send(InputEvent::PadLost { pad });
                        return;
                    }
                    Ok(n) => {
                        for ev in decoder.decode(pad, &buf[..n], |code| axis_range(&device, code)) {
                            if tx.send(ev).is_err() {
                                return; // Fensterschleife vorbei
                            }
                        }
                    }
                }
            }
        })
        .expect("Gamepad-Leser-Faden");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 24-Byte-Datensatz mit gegebenem Typ/Code/Wert bauen.
    fn record(kind: u16, code: u16, value: i32) -> [u8; 24] {
        let mut b = [0u8; 24];
        b[16..18].copy_from_slice(&kind.to_le_bytes());
        b[18..20].copy_from_slice(&code.to_le_bytes());
        b[20..24].copy_from_slice(&value.to_le_bytes());
        b
    }

    #[test]
    fn datensaetze_und_codes() {
        let r = parse_record(&record(EV_KEY, 0x130, 1)).unwrap();
        assert_eq!((r.kind, r.code, r.value), (EV_KEY, 0x130, 1));
        assert_eq!(button_from_code(0x130), Some(GamepadButton::South));
        assert_eq!(button_from_code(0x25A), Some(GamepadButton::DPadLeft));
        assert_eq!(button_from_code(0x139), None); // BTN_TR2 hat kein RE-Gegenstueck
        assert_eq!(axis_from_code(0x00), Some(GamepadAxis::LeftX));
        assert_eq!(axis_from_code(0x05), Some(GamepadAxis::RightTrigger));
        assert!(parse_record(&[0u8; 23]).is_none());
    }

    #[test]
    fn normierung_stick_und_trigger() {
        assert_eq!(normalize(-32768, -32768, 32767, GamepadAxis::LeftX), -1.0);
        assert_eq!(normalize(32767, -32768, 32767, GamepadAxis::LeftX), 1.0);
        assert!((normalize(0, -32768, 32767, GamepadAxis::LeftX)).abs() < 0.001);
        assert_eq!(normalize(255, 0, 255, GamepadAxis::RightTrigger), 1.0);
        // Exotischer Bereich (manche Pads melden -1..=1 Huete als Achse).
        assert_eq!(normalize(-1, -1, 1, GamepadAxis::LeftX), -1.0);
    }

    #[test]
    fn sysfs_masken_lese() {
        // Synthetische 360er-Maske: Wort 9 (Bits 288..319) traegt die
        // 0x13x-Familie, Wort 0 die Maustaeste BTN_LEFT-Familie.
        let key = "7cdb0001 00000000 00000000 00000000 00000000 \
                   00000000 00000000 00000000 00000000 00000003";
        assert!(mask_has(key, 0x130), "BTN_SOUTH muss sichtbar sein");
        assert!(mask_has(key, 0x131), "BTN_EAST");
        assert!(mask_has(key, 0x13B), "BTN_START");
        assert!(!mask_has(key, 0x132), "Luecke dazwischen");
        assert!(!mask_has(key, 0x138), "BTN_TR2 hat kein Gegenstueck");
        // ev-Satz: Bit 3 = EV_ABS. Hochwertigstes Wort zuerst,
        // fehlende Hoechstwoerter zaehlen als Null.
        assert!(mask_has("0002001b", 3));
        assert!(!mask_has("00020017", 3), "Maus hat REL, kein ABS");
        assert!(!mask_has("", 7));
        assert!(looks_like_gamepad("0002001b", key));
        assert!(!looks_like_gamepad("00020017", key)); // Maus
        assert!(!looks_like_gamepad("0002001b", "00000000 00000000")); // Tastatur
    }

    #[test]
    fn strom_wird_zustand() {
        let mut d = PadDecoder::default();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&record(EV_KEY, 0x13B, 1)); // Start down
        bytes.extend_from_slice(&record(EV_ABS, 0x01, -16384)); // linker Stick halb hoch
        bytes.extend_from_slice(&record(EV_ABS, ABS_HAT0Y, 1)); // Hut runter
        let evs = d.decode(2, &bytes, |_| (-32768, 32767));
        assert!(matches!(
            evs[0],
            InputEvent::PadButton {
                pad: 2,
                button: GamepadButton::Start,
                pressed: true
            }
        ));
        match evs[1] {
            InputEvent::PadAxis {
                axis: GamepadAxis::LeftY,
                value,
                ..
            } => {
                assert!(
                    value < -0.4 && value > -0.6,
                    "Mitte-hoch erwartet, kam {value}"
                );
            }
            other => panic!("Achse erwartet: {other:?}"),
        }
        // Der Hut zerlegt sich in zwei Knopf-Kanten (unten an, oben aus).
        assert!(matches!(
            evs[2],
            InputEvent::PadButton {
                button: GamepadButton::DPadUp,
                pressed: false,
                ..
            }
        ));
        assert!(matches!(
            evs[3],
            InputEvent::PadButton {
                button: GamepadButton::DPadDown,
                pressed: true,
                ..
            }
        ));
    }
}
