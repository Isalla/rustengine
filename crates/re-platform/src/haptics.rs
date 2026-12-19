//! Haptik-Tür (M21-2) — geräte-frei, und still, wo kein Treiber mitredet.
//!
//! Die Aktions-Naht ist die lesende Seite der Eingabe; Haptik ist die
//! zurücksprechende. Spiele halten ein [`Haptics`]-Handle (der
//! Desktop-Treiber reicht es in [`App::attach_haptics`](crate::app::App))
//! und rufen [`Haptics::rumble`] — welches Gerät gerade zittert und *ob*
//! es überhaupt zittern kann, entscheidet der Treiber. Auf Headless, Web
//! und Konsolen ohne Modul bleibt alles bei [`NullHaptics`] lautlos.
//!
//! Linux-Rückseite: evdev-Force-Feedback (`EVIOCSFF` + `EV_FF`-Spiel) über
//! denselben Geräteknoten wie die Leser-Fäden — ohne Zusatz-Abhängigkeit,
//! siehe das (Linux-only, interne) Modul `gpads`.

/// Ruckel-Befehl für ein Gamepad. Motorwerte sind normiert (0..=1):
/// `strong` ist die große (schwere) Spule, `weak` die kleine (piepsige).
pub trait Haptics: Send {
    /// Pad `pad` ruckelt für `ms` Millisekunden. Ein erneuter Zuruf vor
    /// Ablauf ersetzt das Beben (letzter Ruf gewinnt); `stop` schneidet ab.
    /// Wo das Pad oder der Treiber nichts mitgibt, verpufft der Ruf still.
    fn rumble(&mut self, pad: u32, strong: f32, weak: f32, ms: u32);

    /// Sofort Ruhe auf dem Pad.
    fn stop(&mut self, pad: u32);

    /// Redet hier jemand? `false` heißt: jeder `rumble`-Ruf verpufft.
    fn supported(&self, pad: u32) -> bool;
}

/// Die lautlose Tür (Headless, Web, Konsolen ohne Modul, CI):
/// niemals ein Zittern, niemals ein `true`.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullHaptics;

impl Haptics for NullHaptics {
    fn rumble(&mut self, _pad: u32, _strong: f32, _weak: f32, _ms: u32) {}
    fn stop(&mut self, _pad: u32) {}
    fn supported(&self, _pad: u32) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_tuer_ist_still() {
        let mut h = NullHaptics;
        h.rumble(0, 1.0, 1.0, 500);
        assert!(!h.supported(0));
        h.stop(0);
    }
}
