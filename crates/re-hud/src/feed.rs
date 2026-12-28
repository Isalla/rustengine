//! Eingabe-Brief (M21-7): Plattform-Ereignisse → `UiInput`.
//!
//! Der Editor sammelt diese Kanten seit M3 von Hand; Spiele sollen es
//! abheben, nicht nacherfinden. [`HudFeed`] häuft [`InputEvent`]s eines
//! Frames und gießt sie bei [`input`](HudFeed::input) in das
//! plattform-freie [`UiInput`], das die Widgets verstehen — samt
//! Gamepad-Navigation: Kreuz/Linker-Stick ringern den Tastatur-Fokus
//! (wie Tab), Süd zündet die fokussierte Tür (wie Leertaste).
//!
//! Wie bei allen M21-Nähten: keine Uhr, kein Zugriff nach außen —
//! reines Umlegen von Ereignis-Kanten.

use std::collections::BTreeMap;

use re_platform::{GamepadAxis, GamepadButton, InputEvent, Key, MouseButton, TouchPhase};
use re_render::ui::widgets::{UiInput, UiState};

/// Rad-Einheiten des Platforms (±1 je Raste) in UI-Pixel.
const RAD_PX: f32 = 24.0;
/// Stick-Schwelle zum Auslösen; unter der Mitte wird er neu scharf.
const STICK_AN: f32 = 0.6;
const STICK_AUS: f32 = 0.3;

/// Der Ereignis-Korb eines Frames. `apply` häufen, `input` abzweigen.
#[derive(Debug, Default, Clone)]
pub struct HudFeed {
    pointer: Option<[f32; 2]>,
    shift: bool,
    ctrl: bool,
    pressed: bool,
    released: bool,
    tab: bool,
    tab_rueckwaerts: bool,
    space: bool,
    enter: bool,
    backspace: bool,
    scroll: f32,
    chars: String,
    /// Je (Pad, Achse): hält der Stick gerade die Auslösezone?
    stick: BTreeMap<(u32, u8), bool>,
}

impl HudFeed {
    pub fn new() -> Self {
        Self::default()
    }

    /// Zeigerort gerade (fürs Spiel selbst — Zielen außerhalb der UI).
    pub fn pointer(&self) -> Option<[f32; 2]> {
        self.pointer
    }

    /// Ein Ereignis dieses Frames in den Korb legen.
    pub fn apply(&mut self, ev: &InputEvent) {
        match *ev {
            InputEvent::Key {
                key,
                pressed,
                repeat,
            } => match key {
                Key::ShiftLeft | Key::ShiftRight => self.shift = pressed,
                Key::ControlLeft | Key::ControlRight => self.ctrl = pressed,
                Key::Tab if pressed && !repeat => {
                    self.tab = true;
                    self.tab_rueckwaerts = self.shift;
                }
                Key::Space if pressed && !repeat => self.space = true,
                Key::Enter | Key::NumpadEnter if pressed && !repeat => self.enter = true,
                Key::Backspace if pressed => self.backspace = true,
                _ => {}
            },
            InputEvent::Char(c) => {
                if !c.is_control() {
                    self.chars.push(c);
                }
            }
            InputEvent::MouseMove { x, y } => {
                self.pointer = Some([x as f32, y as f32]);
            }
            InputEvent::MouseButton {
                button: MouseButton::Left,
                pressed,
            } => {
                if pressed {
                    self.pressed = true;
                } else {
                    self.released = true;
                }
            }
            // Rechte/Mittel-/Extra-Knöpfe bleiben dem Spiel.
            InputEvent::MouseButton { .. } => {}
            InputEvent::Wheel { dy, .. } => {
                self.scroll += dy as f32 * RAD_PX;
            }
            InputEvent::PadButton {
                button,
                pressed: true,
                ..
            } => match button {
                GamepadButton::South => self.space = true,
                GamepadButton::DPadUp | GamepadButton::DPadLeft => {
                    self.tab = true;
                    self.tab_rueckwaerts = true;
                }
                GamepadButton::DPadDown | GamepadButton::DPadRight => {
                    self.tab = true;
                    self.tab_rueckwaerts = false;
                }
                _ => {}
            },
            // Loslassen und Belegen fürs Spiel (Springen, Sprinten) ist Sache des Spiels.
            InputEvent::PadButton { .. } => {}
            InputEvent::PadAxis { axis, value, pad } => {
                let achse = match axis {
                    GamepadAxis::LeftY => 0u8,
                    GamepadAxis::LeftX => 1,
                    _ => return,
                };
                self.kippen(pad, achse, value);
            }
            InputEvent::PadLost { pad } => {
                self.stick.retain(|(p, _), _| *p != pad);
            }
            InputEvent::Touch { phase, x, y, .. } => match phase {
                TouchPhase::Started => {
                    self.pointer = Some([x as f32, y as f32]);
                    self.pressed = true;
                }
                TouchPhase::Moved => {
                    self.pointer = Some([x as f32, y as f32]);
                }
                TouchPhase::Ended | TouchPhase::Canceled => {
                    self.pointer = None;
                    self.released = true;
                }
            },
        }
    }

    /// Stick-Kante: einmal Auslösen, erst nach Rückkehr unter die Mitte
    /// wieder scharf — sonst rattert der Ring am Randende durch.
    fn kippen(&mut self, pad: u32, achse: u8, wert: f32) {
        let schluessel = (pad, achse);
        let hielt = *self.stick.entry(schluessel).or_insert(false);
        if !hielt && wert.abs() >= STICK_AN {
            self.stick.insert(schluessel, true);
            self.tab = true;
            self.tab_rueckwaerts = wert < 0.0; // nach oben = rückwärts
        } else if hielt && wert.abs() < STICK_AUS {
            self.stick.insert(schluessel, false);
        }
    }

    /// Kanten abzweigen (einmalig) und das Frame-[`UiInput`] gießen.
    ///
    /// Die Leertaste passiert nur, wenn eine UI-Tür den Tastatur-Fokus
    /// hält — sonst bleibt sie dem Spiel (Springen), wie im Editor.
    pub fn input(&mut self, state: &UiState) -> UiInput {
        let tab = std::mem::take(&mut self.tab);
        let rueck = std::mem::take(&mut self.tab_rueckwaerts);
        UiInput {
            pointer: self.pointer,
            // Das Rueckwaerts-Ringern leiht sich das Shift-Feld der
            // Widgets (ihr Tab-Pfeil); der Scrub-Faktor ist dabei egal.
            shift: self.shift || rueck,
            ctrl: self.ctrl,
            pressed: std::mem::take(&mut self.pressed),
            released: std::mem::take(&mut self.released),
            // Das Hud kennt keine Kontext-Menüs (Kiste UE10): die rechte
            // Taste bleibt dem Spiel.
            right: false,
            tab,
            space: state.has_kbd_focus() && std::mem::take(&mut self.space),
            scroll: std::mem::take(&mut self.scroll),
            chars: std::mem::take(&mut self.chars),
            backspace: std::mem::take(&mut self.backspace),
            enter: std::mem::take(&mut self.enter),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leere_ui() -> UiState {
        UiState::default()
    }

    #[test]
    fn maus_und_tastatur_werden_kanten() {
        let mut f = HudFeed::new();
        f.apply(&InputEvent::MouseMove { x: 10.0, y: 20.0 });
        f.apply(&InputEvent::MouseButton {
            button: MouseButton::Left,
            pressed: true,
        });
        f.apply(&InputEvent::Char('ü'));
        f.apply(&InputEvent::Key {
            key: Key::Enter,
            pressed: true,
            repeat: false,
        });
        let ein = f.input(&leere_ui());
        assert_eq!(ein.pointer, Some([10.0, 20.0]));
        assert!(ein.pressed && !ein.released);
        assert_eq!(ein.chars, "ü");
        assert!(ein.enter);
        // Kanten sind einmalig: das naechste Frame erbt nichts.
        let zweites = f.input(&leere_ui());
        assert!(!zweites.pressed && !zweites.enter && zweites.chars.is_empty());
        assert_eq!(zweites.pointer, Some([10.0, 20.0]), "Zeigerort bleibt");
    }

    #[test]
    fn taste_wird_halter_und_repeat_beisst_nicht() {
        let mut f = HudFeed::new();
        f.apply(&InputEvent::Key {
            key: Key::ShiftLeft,
            pressed: true,
            repeat: false,
        });
        assert!(f.input(&leere_ui()).shift);
        f.apply(&InputEvent::Key {
            key: Key::Tab,
            pressed: true,
            repeat: false,
        });
        let mit = f.input(&leere_ui());
        assert!(mit.tab, "Tab ringert");
        f.apply(&InputEvent::Key {
            key: Key::Space,
            pressed: true,
            repeat: true,
        });
        assert!(
            !f.input(&leere_ui()).space,
            "Auto-Wiederholung zündet nicht"
        );
        f.apply(&InputEvent::Key {
            key: Key::ShiftLeft,
            pressed: false,
            repeat: false,
        });
        assert!(!f.input(&leere_ui()).shift);
    }

    #[test]
    fn sud_weckt_nur_die_fokussierte_tuer() {
        let mut f = HudFeed::new();
        f.apply(&InputEvent::PadButton {
            pad: 0,
            button: GamepadButton::South,
            pressed: true,
        });
        let st = leere_ui();
        assert!(!f.input(&st).space, "ohne Fokus bleibt Süd dem Spiel");
        // Der Gegenfall (Tür hält den Ring-Fokus) lebt im kit-Test,
        // weil ihn nur ein gezeichnetes Ui ehrlich aufstellen kann.
    }

    #[test]
    fn kreuz_und_stick_blaettern_den_ring() {
        let mut f = HudFeed::new();
        f.apply(&InputEvent::PadButton {
            pad: 1,
            button: GamepadButton::DPadUp,
            pressed: true,
        });
        let ein = f.input(&leere_ui());
        assert!(ein.tab && ein.shift, "hoch = rückwaerts ringern");

        let mut g = HudFeed::new();
        for _ in 0..3 {
            g.apply(&InputEvent::PadAxis {
                pad: 0,
                axis: GamepadAxis::LeftY,
                value: -0.9,
            });
        }
        assert!(g.input(&leere_ui()).tab, "Kante feuert einmal");
        g.apply(&InputEvent::PadAxis {
            pad: 0,
            axis: GamepadAxis::LeftY,
            value: 0.0,
        });
        g.apply(&InputEvent::PadAxis {
            pad: 0,
            axis: GamepadAxis::LeftY,
            value: -0.9,
        });
        assert!(g.input(&leere_ui()).tab, "Mitte macht ihn neu scharf");

        let mut h = HudFeed::new();
        h.apply(&InputEvent::PadLost { pad: 0 });
        h.apply(&InputEvent::PadAxis {
            pad: 0,
            axis: GamepadAxis::LeftX,
            value: 0.9,
        });
        assert!(h.input(&leere_ui()).tab, "Abgestöpselt vergisst die Zone");
    }

    #[test]
    fn rad_wird_pixel_und_finger_wird_klick() {
        let mut f = HudFeed::new();
        f.apply(&InputEvent::Wheel { dx: 0.0, dy: -1.0 });
        f.apply(&InputEvent::Wheel { dx: 0.0, dy: -1.0 });
        assert_eq!(f.input(&leere_ui()).scroll, -48.0, "zwei Rasten");
        let mut t = HudFeed::new();
        t.apply(&InputEvent::Touch {
            id: 7,
            phase: TouchPhase::Started,
            x: 5.0,
            y: 6.0,
        });
        let an = t.input(&leere_ui());
        assert!(an.pressed && an.pointer == Some([5.0, 6.0]));
        t.apply(&InputEvent::Touch {
            id: 7,
            phase: TouchPhase::Ended,
            x: 5.0,
            y: 6.0,
        });
        let aus = t.input(&leere_ui());
        assert!(aus.released && aus.pointer.is_none(), "Finger ab = draußen");
    }

    #[test]
    fn steuerzeichen_landen_nicht_im_text() {
        let mut f = HudFeed::new();
        f.apply(&InputEvent::Char('\u{7f}'));
        f.apply(&InputEvent::Char('a'));
        assert_eq!(f.input(&leere_ui()).chars, "a");
    }
}
