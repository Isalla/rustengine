//! Ton-Kit Kiste 1 — Wellenformen und Hüllkurve: Sägezahn, Rechteck
//! und Dreieck neben dem Sinus, dazu eine echte ADSR als benannte
//! Felder.
//!
//! Alles reine `f32`-Rechenkette ohne Transzendente — die Doktrin des
//! Hauses (`pow2` statt `pow`, SplitMix64 statt Systemzufall) gilt im
//! Audio-Pfad ohne Ausnahme: [`Welle`] ist stücklinear in der Phase,
//! [`Adsr`] ist stücklinear in der Zeit, [`ton`] fügt beide zu einem
//! Mono-Punkt für Punkt zusammen. Jeder Build auf jeder Plattform
//! mischt darum bitgleich — der Zwillingssatz ist das Tor.
//!
//! Klemm-Disziplin wie an den Türen: Sekunden in 0..=10, Nachklang in
//! 0..=1; nicht-endliche Werte fallen auf den neutralen Wert zurück
//! (0, 0, 1, 0 — die gerade Durchlasse-Hüllkurve, die nichts formt).

/// Die drei Impulsformen, die ohne Transzendente auskommen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Welle {
    /// Rampe von -1 nach +1, am Periodenende zurück auf -1.
    Saegezahn,
    /// Erste Halbwelle +1, zweite -1.
    Rechteck,
    /// Steigt und fällt linear zwischen -1 und +1.
    Dreieck,
}

/// Kappengrenze für alle Zeiten der Hüllkurve, in Sekunden.
pub const SEK_KAPPE: f32 = 10.0;

impl Welle {
    /// Name -> Form; unbekannte Namen werden genannt.
    pub fn parse(s: &str) -> Result<Self, String> {
        match s {
            "saegezahn" => Ok(Self::Saegezahn),
            "rechteck" => Ok(Self::Rechteck),
            "dreieck" => Ok(Self::Dreieck),
            other => Err(format!(
                "unbekannte Welle '{other}' (saegezahn|rechteck|dreieck)"
            )),
        }
    }

    /// Der Name, der durch `parse` zurückfindet.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Saegezahn => "saegezahn",
            Self::Rechteck => "rechteck",
            Self::Dreieck => "dreieck",
        }
    }

    /// Der Impuls bei der Phase in 0..1 — stücklinear, immer in -1..=1.
    pub fn puls(self, phase: f32) -> f32 {
        match self {
            Self::Saegezahn => 2.0 * phase - 1.0,
            Self::Rechteck => {
                if phase < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            Self::Dreieck => {
                if phase < 0.5 {
                    4.0 * phase - 1.0
                } else {
                    3.0 - 4.0 * phase
                }
            }
        }
    }
}

/// Die benannten vier Felder der Hüllkurve: Anstieg, Abfall,
/// Hallen, Verklingen — Sekunden und Pegel, stets klemmendiszipliniert
/// durch [`Adsr::neu`] gebaut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adsr {
    /// Anstiegszeit in Sekunden (0 = sofort an).
    pub attack: f32,
    /// Abfallzeit auf den Hallen in Sekunden (0 = kein Abfall).
    pub decay: f32,
    /// Hallen-Pegel in 0..=1 (1 = kein Abfall sichtbar).
    pub sustain: f32,
    /// Verklingzeit in Sekunden (0 = hartes Tor am Ende).
    pub release: f32,
}

impl Default for Adsr {
    /// Die gerade Durchlasse-Hüllkurve: an, an, voll, kein Verklang.
    fn default() -> Self {
        Self {
            attack: 0.0,
            decay: 0.0,
            sustain: 1.0,
            release: 0.0,
        }
    }
}

impl Adsr {
    /// Bau mit Klemm-Disziplin: Sekunden in 0..=10, Hallen in 0..=1;
    /// nicht-endliche Werte fallen auf den jeweiligen Neutralwert.
    pub fn neu(attack: f32, decay: f32, sustain: f32, release: f32) -> Self {
        fn klemm(wert: f32, lo: f32, hi: f32, neutral: f32) -> f32 {
            if wert.is_finite() {
                wert.clamp(lo, hi)
            } else {
                neutral
            }
        }
        Self {
            attack: klemm(attack, 0.0, SEK_KAPPE, 0.0),
            decay: klemm(decay, 0.0, SEK_KAPPE, 0.0),
            sustain: klemm(sustain, 0.0, 1.0, 1.0),
            release: klemm(release, 0.0, SEK_KAPPE, 0.0),
        }
    }

    /// Die gerade Durchlasse-Hüllkurve — formt nichts.
    pub fn eben(&self) -> bool {
        *self == Self::default()
    }

    /// Der Pegel zur Zeit `t`, wenn das Tor zur Zeit `halte` schließt:
    /// Anstieg bis 1, Abfall auf `sustain`, Hallen bis zum Schluss,
    /// Verklang auf 0. Anstieg und Abfall klemmen in die Haltezeit —
    /// wer mehr verlangt als die Haltezeit trägt, teilt sie nur um.
    pub fn pegel(&self, t: f32, halte: f32) -> f32 {
        let halte = halte.max(0.0);
        if !t.is_finite() || t < 0.0 {
            return 0.0;
        }
        let a = self.attack.min(halte);
        let d = self.decay.min(halte - a);
        if t < a {
            t / a
        } else if t < a + d {
            1.0 - (1.0 - self.sustain) * (t - a) / d
        } else if t < halte {
            self.sustain
        } else if self.release > 0.0 && t < halte + self.release {
            self.sustain * (1.0 - (t - halte) / self.release)
        } else {
            0.0
        }
    }
}

/// Ein Ton: die Form in der Frequenz, die Hüllkurve in der Zeit, die
/// Gesamtlaufzeit `dauer` Sekunden am Rand `rate` Hz — das Tor
/// schließt bei `dauer - release`, mono, in -1..=1. Die Phase steigt
/// in festen `f32`-Schritten und wickelt mit einem Abzug (die
/// Frequenz ist auf die halbe Randrate geklemmt, ein Abzug genügt);
/// keine Transzendente, keine Rundungsfrage offen.
pub fn ton(welle: Welle, freq: f32, adsr: &Adsr, dauer: f32, rate: u32) -> Vec<f32> {
    let rate_f = rate.max(1) as f32;
    let dauer = if dauer.is_finite() {
        dauer.clamp(0.0, 3600.0)
    } else {
        0.0
    };
    let n = (dauer as f64 * rate as f64).round() as usize;
    let freq = if freq.is_finite() {
        freq.clamp(0.0, rate_f * 0.5)
    } else {
        0.0
    };
    let schritt = freq / rate_f;
    let halte = (dauer - adsr.release).max(0.0);
    let mut aus = vec![0.0f32; n];
    let mut phase = 0.0f32;
    for (i, a) in aus.iter_mut().enumerate() {
        let t = i as f32 / rate_f;
        *a = welle.puls(phase) * adsr.pegel(t, halte);
        phase += schritt;
        if phase >= 1.0 {
            phase -= 1.0;
        }
    }
    aus
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn die_formen_zeigen_ihren_impuls() {
        // Periode 10 Phasenpunkte: die Messstellen liegen exakt auf
        // Stufen und Knicken — Hausarithmetik, kein Toleranzspiel.
        assert_eq!(Welle::Saegezahn.puls(0.0), -1.0);
        assert_eq!(Welle::Saegezahn.puls(0.75), 0.5);
        assert_eq!(Welle::Rechteck.puls(0.499), 1.0);
        assert_eq!(Welle::Rechteck.puls(0.5), -1.0);
        assert_eq!(Welle::Dreieck.puls(0.0), -1.0);
        assert_eq!(Welle::Dreieck.puls(0.25), 0.0);
        assert_eq!(Welle::Dreieck.puls(0.5), 1.0);
        assert_eq!(Welle::Dreieck.puls(0.75), 0.0);
        assert_eq!(Welle::Dreieck.puls(0.9375), -0.75, "auf dem letzten Achtel");
        assert!(Welle::parse("saegezahn").is_ok());
        assert!(Welle::parse("oboe").is_err());
        for form in [Welle::Saegezahn, Welle::Rechteck, Welle::Dreieck] {
            assert_eq!(Welle::parse(form.as_str()).unwrap(), form);
            for i in 0..1000 {
                let p = i as f32 / 1000.0;
                let a = form.puls(p);
                assert!((-1.0..=1.0).contains(&a), "Impuls ausserhalb: {a}");
            }
        }
    }

    #[test]
    fn die_huellkurve_kennt_vier_stufen() {
        // attack 1 s, decay 1 s auf 0.5, Hallen bis 4 s, Verklang 1 s.
        let h = Adsr::neu(1.0, 1.0, 0.5, 1.0);
        assert_eq!(h.pegel(0.0, 4.0), 0.0);
        assert_eq!(h.pegel(0.5, 4.0), 0.5, "Anstieg linear");
        assert_eq!(h.pegel(1.0, 4.0), 1.0, "an der Spitze voll");
        assert_eq!(h.pegel(1.5, 4.0), 0.75, "Abfall halbwegs");
        assert_eq!(h.pegel(2.0, 4.0), 0.5, "Hallen erreicht");
        assert_eq!(h.pegel(3.9, 4.0), 0.5, "Hallen hält");
        assert_eq!(h.pegel(4.5, 4.0), 0.25, "Verklang halbiert");
        assert_eq!(h.pegel(5.0, 4.0), 0.0, "Verklang ist zuende");
        // Harte Kanten: 0/0/1/0 ist durchlass, das Tor am Ende zu.
        let k = Adsr::default();
        assert_eq!(k.pegel(0.0, 2.0), 1.0);
        assert_eq!(k.pegel(2.0, 2.0), 0.0);
        assert!(k.eben());
        assert!(!h.eben());
    }

    #[test]
    fn muell_klemmt_und_faellt_zurueck() {
        // Uebergrosse Sekunden klemmen auf die Kappe, negativer Hallen
        // auf 0, Ueberlauf auf 1 — und Nicht-Endliches fällt neutral.
        let h = Adsr::neu(99.0, -3.0, 4.0, f32::NAN);
        assert_eq!(h.attack, SEK_KAPPE);
        assert_eq!(h.decay, 0.0);
        assert_eq!(h.sustain, 1.0);
        assert_eq!(h.release, 0.0);
        let n = Adsr::neu(f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::INFINITY);
        assert_eq!(n, Adsr::default(), "lauter Muell gibt die Durchlasse-Kurve");
        // Anstieg und Abfall teilen sich die Haltezeit, nie darueber
        // hinaus: wer 10 s Anstieg in 2 s verlangt, kriegt 2 s.
        let ueber = Adsr::neu(10.0, 10.0, 0.5, 0.0);
        assert_eq!(ueber.pegel(1.0, 2.0), 0.5, "Anstieg teilt die Haltezeit");
        assert_eq!(ueber.pegel(2.0, 2.0), 0.0, "danach schliesst das Tor");
        assert_eq!(ueber.pegel(-1.0, 2.0), 0.0);
        assert_eq!(ueber.pegel(f32::NAN, 2.0), 0.0);
    }

    #[test]
    fn der_ton_traegt_seine_form_und_haelt_den_rahmen() {
        // 100 Hz Rechteck bei 1000 Hz Rand, eine Sekunde, durchlass:
        // Periode 10 Muster, je fuenf +1 und -1 — der Kern liefert
        // -1..=1 unskaliert, die Scalaert die Aufruferin.
        let durchlass = Adsr::default();
        let a = ton(Welle::Rechteck, 100.0, &durchlass, 1.0, 1000);
        assert_eq!(a.len(), 1000);
        assert_eq!(a[0], 1.0);
        assert_eq!(a[4], 1.0);
        assert_eq!(a[5], -1.0, "Halbwelle kippt bei 5 Mustern");
        assert_eq!(a[15], -1.0);
        let s = ton(Welle::Saegezahn, 100.0, &durchlass, 1.0, 1000);
        assert_eq!(s[0], -1.0);
        assert!(s[1] > s[0] && s[1] < s[2], "die Rampe steigt");
        // Klemmung: 9 kHz bei 8-kHz-Rand bleibt bei Nyquist stehen,
        // Muell-Frequenz und Muell-Dauer bauen nichts.
        let tief = ton(Welle::Dreieck, 9000.0, &durchlass, 0.01, 8000);
        assert!(tief.iter().all(|v| *v >= -1.0 && *v <= 1.0), "Rahmenhalter");
        let stumm = ton(Welle::Dreieck, f32::NAN, &durchlass, 0.5, 1000);
        assert_eq!(stumm[0], -1.0, "Muellfreq heisst 0 Hz — eine Gerade");
        assert_eq!(stumm[499], -1.0, "und bleibt eine Gerade");
        assert!(ton(Welle::Dreieck, 440.0, &durchlass, f32::NAN, 1000).is_empty());
        assert!(ton(Welle::Dreieck, 440.0, &durchlass, 0.5, 1000)
            .iter()
            .all(|v| *v >= -1.0 && *v <= 1.0));
    }

    #[test]
    fn zwillinge_melden_denselben_ton() {
        let lauf = || {
            let h = Adsr::neu(0.2, 0.3, 0.6, 0.7);
            let a = ton(Welle::Saegezahn, 440.0, &h, 1.5, 44100);
            let b = ton(Welle::Dreieck, 439.5, &h, 1.5, 44100);
            let c = ton(Welle::Rechteck, 550.0, &Adsr::default(), 0.25, 48000);
            (
                a.iter().map(|v| v.to_bits()).collect::<Vec<u32>>(),
                b.iter().map(|v| v.to_bits()).collect::<Vec<u32>>(),
                c.iter().map(|v| v.to_bits()).collect::<Vec<u32>>(),
            )
        };
        assert_eq!(lauf(), lauf(), "der Kern meldete zwei Wahrheiten");
    }
}
