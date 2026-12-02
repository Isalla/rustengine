//! Hall: Schroeder-Kette aus vier gedämpften Kammfiltern plus zwei
//! Allpass-Stufen, zweikanalig über vertauschte Allpass-Reihenfolge.
//!
//! Die Leitungszeiten sind kanonische Schroeder-Tuned-Lines (in
//! Frames bei 48 kHz dimensioniert). Der Feedback-Faktor für eine
//! gewünschte Nachhallzeit `rt60` (Energie auf −60 dB) ist exakt
//! `fb = 10^(−3 · d / (sr · rt60))` — über `pow2` mit dem
//! festen Umrechnfaktor `log2(10)` auf die 2er-Basis geholt und mit
//! unserem Plattform-neutralen `pow2` ausgewertet, damit der Hall
//! auf jeder Build-Maschine bitgleich ausklingt.
//!
//! Die Dämpfung sitzt klassisch in der Rückkopplungsschleife (ein
//! eine-Pole-Tiefpass pro Kammer), nicht auf dem Ausgang — so
//! bleibt die Zerfallszeit pro Runde exakt `fb`. Die Stereo-Breite
//! erzeugt keine zweite Kammgruppe: beide Kanäle teilen sich die
//! Kammsumme und laufen dann Allpässe in vertauschter Reihenfolge
//! (L: 225→556, R: 556→225) — dekorreliert ohne Vorläufer-Slap.
//! Das ist der Hall-Zweig aus `rendering.md` §6; welche Zone wie
//! viel anteilt, entscheidet der Bus-Graph.

use crate::pow2::pow2;

/// Kanonische Schroeder-Kammleitungen (Samples bei 48 kHz).
const COMBS: [usize; 4] = [1557, 1617, 1491, 1422];
/// Allpass-Leitungen je Kette; L fährt (225, 556), R vertauscht.
const ALLPASSES: [usize; 2] = [225, 556];
/// Dämpfung der Kamm-Rückkopplung (klassischer Schroeder-Wert).
const COMB_DAMP: f32 = 0.5;
/// Allpass-Rückkopplung (klassischer Schroeder-Wert).
const ALLPASS_G: f32 = 0.5;
/// `log2(10)` — fester Umrechnfaktor von Zehner- auf Zweierbasis.
const LOG2_10: f32 = core::f32::consts::LOG2_10;

/// Ein Hall-Zweig: feste Leitungen — Aufbau allokiert,
/// `process` allokiert nie.
pub struct Reverb {
    comb_lines: [Vec<f32>; 4],
    comb_idx: [usize; 4],
    comb_fb: [f32; 4],
    /// Eine-Pole-Tiefpass-Zustand je Kammer (Dämpfung in der
    /// Rückkopplung).
    comb_damp: [f32; 4],
    /// Allpass-Leitungen: [Kette L/R][Stufe] — Kette R nutzt die
    /// vertauschte Reihenfolge.
    ap_lines: [[Vec<f32>; 2]; 2],
    ap_idx: [[usize; 2]; 2],
}

impl Reverb {
    /// Hall mit Nachhallzeit `rt60` Sekunden bei `sample_rate`.
    pub fn new(sample_rate: u32, rt60: f32) -> Self {
        let sr = sample_rate as f32;
        Self {
            comb_lines: [
                vec![0.0; COMBS[0]],
                vec![0.0; COMBS[1]],
                vec![0.0; COMBS[2]],
                vec![0.0; COMBS[3]],
            ],
            comb_idx: [0; 4],
            comb_fb: COMBS.map(|d| pow2(-3.0 * d as f32 * LOG2_10 / (sr * rt60))),
            comb_damp: [0.0; 4],
            ap_lines: [
                [vec![0.0; ALLPASSES[0]], vec![0.0; ALLPASSES[1]]],
                [vec![0.0; ALLPASSES[1]], vec![0.0; ALLPASSES[0]]],
            ],
            ap_idx: [[0; 2]; 2],
        }
    }

    /// Ein Sample durch die Kette; liefert (L, R).
    #[inline]
    pub fn process(&mut self, x: f32) -> (f32, f32) {
        // Kammstufen: Ausgang ist der Leitungswert vor Überschrieb,
        // die Rückkopplung läuft über den gedämpften Zustand.
        let mut sum = 0.0f32;
        for k in 0..4 {
            let line = &mut self.comb_lines[k];
            let i = self.comb_idx[k];
            let y = line[i];
            let d = y * (1.0 - COMB_DAMP) + self.comb_damp[k] * COMB_DAMP;
            self.comb_damp[k] = d;
            line[i] = x + d * self.comb_fb[k];
            sum += y;
            self.comb_idx[k] = (i + 1) % line.len();
        }
        // Allpass-Stufen: L zuerst 225 dann 556, R umgekehrt —
        // dieselbe Summe, zwei verschiedene Wege.
        let mut out = [sum, sum];
        for (chain, y) in out.iter_mut().enumerate() {
            for stage in 0..2 {
                let line = &mut self.ap_lines[chain][stage];
                let i = self.ap_idx[chain][stage];
                let buf = line[i];
                let v = -ALLPASS_G * *y + buf;
                line[i] = *y + ALLPASS_G * buf;
                *y = v;
                self.ap_idx[chain][stage] = (i + 1) % line.len();
            }
        }
        (out[0], out[1])
    }

    /// Stille einspielen, ohne den Nachklang zu löschen — der
    /// Mixer lässt so die Zone ausklingen.
    pub fn tick_silence(&mut self) -> (f32, f32) {
        self.process(0.0)
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn peak(rv: &mut Reverb, n: usize) -> f32 {
        let mut p = 0.0f32;
        for _ in 0..n {
            let (l, r) = rv.tick_silence();
            p = p.max(l.abs()).max(r.abs());
        }
        p
    }

    #[test]
    fn impulse_klingt_bei_rt60_auf_sechzig_dezibel_aus() {
        // rt60 = 1 s: nach 48000 Samples muss der Nachklang rund
        // −60 dB unter dem frühen Peak liegen (10^3 ≈ 1e-3 plus
        // Toleranz für die Kammer-Phasenlage).
        let mut rv = Reverb::new(48000, 1.0);
        rv.process(1.0);
        let frueh = peak(&mut rv, 4000); // enthält den ersten Rückwurf
        assert!(frueh > 0.5, "erster Rückwurf zu leise: {frueh}");
        let _ = peak(&mut rv, 46000); // Zeit bis rt60 verbrauchen
        let spaet = peak(&mut rv, 24000);
        assert!(
            spaet < frueh * 1e-2,
            "Zerfall bei rt60 nicht durch: früh {frueh}, spät {spaet}"
        );
    }

    #[test]
    fn stille_bleibt_stille() {
        let mut rv = Reverb::new(48000, 1.5);
        for _ in 0..1000 {
            let (l, r) = rv.process(0.0);
            assert_eq!((l, r), (0.0, 0.0));
        }
    }

    #[test]
    fn kammerfeedback_entspricht_rt60() {
        // fb = 10^(−3·d/(sr·rt60)) bei d=1557, sr=48000, rt60=1
        // → 10^(−0.0973…) ≈ 0.7993 — und hochgerechnet:
        // fb^(48000/1557) ≈ 1e-3, also −60 dB nach genau rt60.
        let rv = Reverb::new(48000, 1.0);
        assert!(
            (rv.comb_fb[0] - 0.7993).abs() < 2e-3,
            "Kamm-Faktor {} = {} statt ~0.7993",
            COMBS[0],
            rv.comb_fb[0]
        );
        // Hochrechnung über die Rundzahl der Umläufe bis rt60:
        // fb^(sr·rt60/d) ≈ 10^-3 (−60 dB).
        let after = rv.comb_fb[0].powi(31);
        assert!(
            (after - 1e-3).abs() < 4e-4,
            "fb^31 = {after}, erwartet ~1e-3"
        );
    }

    #[test]
    fn stereo_zweig_dekorreliert() {
        // Ein Impuls muss beiden Kanälen Nachklang geben, aber die
        // Kanäle dürfen nicht identisch sein (sonst wäre es Mono) —
        // und keiner darf vor der kürzesten Kammleitung (1422)
        // sprechen (kein Slap).
        let mut rv = Reverb::new(48000, 1.0);
        rv.process(1.0);
        for _ in 0..1400 {
            let (l, r) = rv.tick_silence();
            assert_eq!((l, r), (0.0, 0.0), "Vorläufer vor der Kammzeit");
        }
        let mut l_sum = 0.0f32;
        let mut r_sum = 0.0f32;
        let mut diff = false;
        for _ in 0..4000 {
            let (l, r) = rv.tick_silence();
            l_sum += l.abs();
            r_sum += r.abs();
            if l != r {
                diff = true;
            }
        }
        assert!(l_sum > 0.0 && r_sum > 0.0, "ein Kanal bleibt leer");
        assert!(diff, "Stereo-Ausgang ist identisch — keine Breite");
    }
}
