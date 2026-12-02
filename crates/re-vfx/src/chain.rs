//! Bausteine einer Effectkette: Emittent und Formungsmodule.
//!
//! Eine Kette (`Vec<Module>`) ist die lineare Abarbeitungsform, die die
//! Simulation direkt versteht; der Effekt-Graph (Box C, `graph.rs`)
//! kompiliert seine Knoten per Kantengerüst in genau diese Folge.
//! Module mit Zustand (Akkumulatoren) wohnen in der Play-Instanz
//! (`sim::PlaySlot`), die Definition selbst bleibt rein beschreibend
//! und kann geteilt werden — und ist als Serde-Dokument speicherbar.

use serde::{Deserialize, Serialize};

use crate::curve::{ColorRamp, Curve};

/// Wo und wie schnell ein Effektplatz Teilchen ins Leben ruft.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Emitter {
    /// Ursprung im Effektraum (die Welt verschiebt ihn bei `play`).
    pub origin: [f32; 3],
    /// Hauptachse der Streuung; muss nicht normiert sein.
    pub axis: [f32; 3],
    /// Mischungskante 0..=1: 0 = Strahl entlang `axis`,
    /// 1 = frei in den Raum.
    pub spread: f32,
    /// Schnelligkeit beim Start, gleichverteilt in [min, max].
    pub speed: [f32; 2],
    /// Lebensdauer in Sekunden, gleichverteilt in [min, max].
    pub life: [f32; 2],
    /// Dauer-Emission: Teilchen pro Sekunde (0 = nur Initialstoß).
    pub rate: f32,
    /// Sofort-Teilchen beim ersten Schritt nach `play`.
    pub burst: u32,
}

impl Default for Emitter {
    fn default() -> Self {
        Self {
            origin: [0.0; 3],
            axis: [0.0, 1.0, 0.0],
            spread: 0.25,
            speed: [1.5, 2.5],
            life: [0.5, 1.2],
            rate: 40.0,
            burst: 0,
        }
    }
}

/// Ein Formungsschritt pro Takt. Die Kettenreihenfolge ist Teil
/// der Parität: gleiche Kette ⇒ gleiche Rechnung, immer.
///
/// Die Ramp-Module tragen Kurvenvektoren — `Module` ist darum nicht
/// mehr `Copy`, bleibt aber billig zu teilen (Klon nur am Knotenpunkt).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Module {
    /// Gleichmäßige Beschleunigung (z. B. Schwerkraft oder Aufwind).
    Gravity { g: [f32; 3] },
    /// Dämpfung pro Schritt: `v *= 1 - k` mit geklemmtem k.
    /// Der Faktor wird pro Takt gesetzt, kein Exponentiale.
    Drag { per_step: f32 },
    /// Wirbel um die eigene Achse durch den Ursprung des
    /// Effektplatzes: Drehsatz pro Takt auf die Tangente.
    Swirl { per_step: f32 },
    /// Zweipunkt-Gradient über das Teilchenleben (Altersanteil).
    /// Bitgleich zum Zweipunkt-`ColorRamp` — beide Formen bleiben.
    ColorLerp { from: [f32; 4], to: [f32; 4] },
    /// Zweipunkt-Größenverlauf; bitgleich zum Zweipunkt-`SizeRamp`.
    SizeLerp { from: f32, to: f32 },
    /// Kurven-Farbverlauf über das Teilchenleben (Box C).
    ColorRamp { ramp: ColorRamp },
    /// Kurven-Größenverlauf über das Teilchenleben (Box C).
    SizeRamp { curve: Curve },
    /// Emission — genau ein Modul je Kette erlaubt (Tor geprüft).
    Emit(Emitter),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_emitter_ist_ein_facher_brunnen() {
        let e = Emitter::default();
        assert_eq!(e.burst, 0);
        assert!(e.rate > 0.0);
        assert!(e.life[0] <= e.life[1]);
        assert!(e.speed[0] <= e.speed[1]);
    }
}
