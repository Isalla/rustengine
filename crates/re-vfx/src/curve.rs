//! Kurven-Gradienten (Box C): Stützstellen-Züge als Ersatz für den
//! Zweipunkt-Gradienten.
//!
//! Die Parität bleibt gewahrt: Ein Zug mit zwei Stützstellen bei
//! `t = 0` und `t = 1` rechnet Kanal für Kanal bitgenau dieselbe
//! Formel wie `Module::ColorLerp`/`Module::SizeLerp` —
//! `wert0 + (wert1 − wert0) · u`. Zwischen den Stützstellen wird
//! linear geblendet, außerhalb geklemmt; das ist der bewusste Verzicht
//! auf Splines (keine Transzendenten im Hot-Pfad, keine
//! Rundungs-Überraschungen beim Editor-Team).
//!
//! Wie die Zeitachse gemeint ist, entscheidet der Benutzer des Zugs —
//! die Simulation füttert den Altersanteil `0..=1` ein, andere Systeme
//! dürfen eine andere Normierung einspeisen.

use serde::{Deserialize, Serialize};

/// Eine Stützstelle: Stelle `t` auf der Zugachse, Wert an dieser Stelle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    pub t: f32,
    pub value: f32,
}

/// Ein Wertzug über Stützstellen.
///
/// Verträge: Die Stützstellen müssen nach `t` streng monoton sortiert
/// sein (`Curve::valide` prüft das; der Graph-Compiler klemmt Falsch-
/// kurven aus). Leerer Zug ⇒ konstant `1.0` — dieselbe Bedeutung, die
/// „kein Gradient“ in der Simulation hat.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub keys: Vec<Key>,
}

impl Curve {
    /// Zweipunkt-Zug: exakt der alte `SizeLerp`-Verlauf, bitgleich.
    pub fn lerp2(from: f32, to: f32) -> Self {
        Curve {
            keys: vec![
                Key {
                    t: 0.0,
                    value: from,
                },
                Key { t: 1.0, value: to },
            ],
        }
    }

    pub fn fest(wert: f32) -> Self {
        Curve {
            keys: vec![Key {
                t: 0.0,
                value: wert,
            }],
        }
    }

    /// Streng monoton steigende `t`-Werte? (Einzelne Stelle ist gültig.)
    pub fn valide(&self) -> bool {
        self.keys.windows(2).all(|w| w[0].t < w[1].t)
    }

    /// Zug an Stelle `t` auswerten; außerhalb der Spanne klemmen.
    pub fn eval(&self, t: f32) -> f32 {
        let k = &self.keys;
        let Some(last) = k.last() else {
            return 1.0; // leer = „kein Gradient“ der Simulation
        };
        if t <= k[0].t {
            return k[0].value;
        }
        if t >= last.t {
            return last.value;
        }
        for w in k.windows(2) {
            if t < w[1].t {
                let span = w[1].t - w[0].t;
                if span <= 0.0 {
                    return w[1].value; // durch valide() unerreichbar
                }
                let u = (t - w[0].t) / span;
                return w[0].value + (w[1].value - w[0].value) * u;
            }
        }
        last.value
    }
}

/// Farb-Stützstelle: Stelle `t`, RGBA-Wert.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColorKey {
    pub t: f32,
    pub color: [f32; 4],
}

/// Farbzug über Stützstellen; Kanal für Kanal linear, sonst dieselben
/// Verträge wie [`Curve`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ColorRamp {
    pub keys: Vec<ColorKey>,
}

impl ColorRamp {
    /// Zweipunkt-Zug: exakt der alte `ColorLerp`-Verlauf, bitgleich.
    pub fn lerp2(from: [f32; 4], to: [f32; 4]) -> Self {
        ColorRamp {
            keys: vec![
                ColorKey {
                    t: 0.0,
                    color: from,
                },
                ColorKey { t: 1.0, color: to },
            ],
        }
    }

    pub fn valide(&self) -> bool {
        self.keys.windows(2).all(|w| w[0].t < w[1].t)
    }

    pub fn eval(&self, t: f32) -> [f32; 4] {
        let k = &self.keys;
        let Some(last) = k.last() else {
            return [1.0, 1.0, 1.0, 1.0]; // leer = „kein Gradient“
        };
        if t <= k[0].t {
            return k[0].color;
        }
        if t >= last.t {
            return last.color;
        }
        for w in k.windows(2) {
            if t < w[1].t {
                let span = w[1].t - w[0].t;
                if span <= 0.0 {
                    return w[1].color; // durch valide() unerreichbar
                }
                let u = (t - w[0].t) / span;
                let mut out = [0.0f32; 4];
                for (i, o) in out.iter_mut().enumerate() {
                    *o = w[0].color[i] + (w[1].color[i] - w[0].color[i]) * u;
                }
                return out;
            }
        }
        last.color
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kurve(punkte: &[(f32, f32)]) -> Curve {
        Curve {
            keys: punkte
                .iter()
                .map(|(t, v)| Key { t: *t, value: *v })
                .collect(),
        }
    }

    #[test]
    fn zweipunkt_zug_ist_bitgleich_zum_zweier_gradienten() {
        // Die Sim-Formel: a + (b − a)·t.
        for &t in &[0.0f32, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0, 0.33333334] {
            let soll = 3.0f32 + (7.0f32 - 3.0f32) * t;
            assert_eq!(
                Curve::lerp2(3.0, 7.0).eval(t).to_bits(),
                soll.to_bits(),
                "t = {t}"
            );
        }
    }

    #[test]
    fn stuetzstellen_stechen_und_klemmen() {
        let k = kurve(&[(0.0, 1.0), (0.25, 4.0), (0.75, -2.0), (1.0, 0.5)]);
        assert_eq!(k.eval(0.25), 4.0, "auf der Stelle");
        assert_eq!(k.eval(0.75), -2.0, "auf der Stelle");
        assert_eq!(k.eval(-3.0), 1.0, "links geklemmt");
        assert_eq!(k.eval(9.0), 0.5, "rechts geklemmt");
        // Mitte zwischen (0.25, 4) und (0.75, −2): u = 0.5 → 1.0.
        assert!((k.eval(0.5) - 1.0).abs() < 1e-6);
        // Und der Rand eines Segments sticht exakt, ohne Doppelrunde.
        assert!(k.eval(0.25 + 1e-7) > 3.9);
    }

    #[test]
    fn sonderfaeller_einzel_leer_und_valide() {
        assert_eq!(Curve::fest(2.5).eval(0.0), 2.5);
        assert_eq!(Curve::fest(2.5).eval(0.999), 2.5);
        assert_eq!(Curve::default().eval(0.5), 1.0, "leer = keins");
        assert!(Curve::default().valide());
        assert!(Curve::fest(1.0).valide());
        assert!(kurve(&[(0.0, 0.0), (1.0, 1.0)]).valide());
        assert!(!kurve(&[(0.5, 0.0), (0.5, 1.0)]).valide(), "gleiche t");
        assert!(!kurve(&[(1.0, 0.0), (0.5, 1.0)]).valide(), "unsortiert");
    }

    #[test]
    fn farbzug_bitgleich_und_mehrfach_geknickt() {
        for &t in &[0.0f32, 0.2, 0.5, 0.8] {
            let soll = [
                1.0f32 + (0.0 - 1.0) * t,
                0.5f32 + (1.0 - 0.5) * t,
                0.25f32 + (0.75 - 0.25) * t,
                0.9f32 + (0.1 - 0.9) * t,
            ];
            let got = ColorRamp::lerp2([1.0, 0.5, 0.25, 0.9], [0.0, 1.0, 0.75, 0.1]).eval(t);
            assert_eq!(got.map(f32::to_bits), soll.map(f32::to_bits), "t = {t}");
        }
        // Rechts geklemmt: auf t = 1 sitzt der Endwert unverändert.
        assert_eq!(
            ColorRamp::lerp2([1.0, 0.5, 0.25, 0.9], [0.0, 1.0, 0.75, 0.1]).eval(1.0),
            [0.0, 1.0, 0.75, 0.1]
        );
        let regenbogen = ColorRamp {
            keys: vec![
                ColorKey {
                    t: 0.0,
                    color: [1.0, 0.0, 0.0, 1.0],
                },
                ColorKey {
                    t: 0.5,
                    color: [0.0, 1.0, 0.0, 1.0],
                },
                ColorKey {
                    t: 1.0,
                    color: [0.0, 0.0, 1.0, 1.0],
                },
            ],
        };
        assert_eq!(regenbogen.eval(0.5), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(regenbogen.eval(0.25), [0.5, 0.5, 0.0, 1.0]);
        assert_eq!(ColorRamp::default().eval(0.5), [1.0, 1.0, 1.0, 1.0]);
        assert!(regenbogen.valide());
    }
}
