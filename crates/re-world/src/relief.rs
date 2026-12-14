//! Vorlagen-Relief (M16): das Wellenfeld, in dem Vorlagen-Welten stehen.
//!
//! Früher wohnte diese Rechnung im Editor-Binary; seit Kiste 2 brauchen
//! auch die Szenen-Türen (`scene.spawn` mit `auf_boden`, `vorlage.kur`)
//! die Boden Höhe — also liegt sie hier, als einzige Wahrheit für beide.
//!
//! Der Welt-Gleichklang (M16 1c) ist der Same des Vorlagen-Rezepts, einmal
//! gesetzt, bevor gerendert oder gebaut wird. 0 = das unbearbeitete Feld
//! seit M14 — die bewiesenen Bilder (Baseline, Meer, Schaum) kennen keinen
//! Same, darum schaltet dieser Pfad bei 0 komplett aus und ruft exakt
//! dieselbe Rechnung wie zuvor.

use std::sync::atomic::{AtomicI64, Ordering};

static WELTGLEICH: AtomicI64 = AtomicI64::new(0);

/// Den Gleichklang des Feldes setzen (der Same des Vorlagen-Rezepts).
/// Deterministisch: selber Same, selber Aufruf, dieselbe Welt.
pub fn setze_weltgleich(samen: i64) {
    WELTGLEICH.store(samen, Ordering::Relaxed);
}

/// Der gerade gesetzte Gleichklang (0 = unverschobenes Feld).
pub fn weltgleich() -> i64 {
    WELTGLEICH.load(Ordering::Relaxed)
}

/// Höhe des Reliefs an der Grundebene (x, z) — Y-up-Welt.
pub fn hoehe(x: f64, z: f64) -> f64 {
    let g = weltgleich();
    if g == 0 {
        kern(x, z)
    } else {
        // Deterministische Verschiebung im Feld: gleicher Same, gleiche
        // Welt — anderer Same, andere Welt. Kein Zufallszug, keine Uhr.
        kern(x + g as f64 * 137.0, z - g as f64 * 61.0)
    }
}

fn kern(x: f64, z: f64) -> f64 {
    let h =
        (x * 0.007).sin() * 28.0 + (z * 0.011).cos() * 22.0 + (x * 0.003 + z * 0.005).sin() * 40.0;
    h + 60.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gleichklang_verschiebt_das_feld_deterministisch() {
        setze_weltgleich(0);
        let a = hoehe(123.0, -45.0);
        setze_weltgleich(7);
        let b = hoehe(123.0, -45.0);
        assert_ne!(a, b, "Same 7 zeigt ein anderes Feld");
        // ... dasselbe Feld wie der verschobene Kern bei Same 0.
        assert_eq!(b, kern(123.0 + 7.0 * 137.0, -45.0 - 7.0 * 61.0));
        setze_weltgleich(7);
        assert_eq!(hoehe(123.0, -45.0), b, "gleicher Same, gleiche Höhe");
        setze_weltgleich(0);
        assert_eq!(hoehe(123.0, -45.0), a, "zurück aufs unbearbeitete Feld");
    }
}
