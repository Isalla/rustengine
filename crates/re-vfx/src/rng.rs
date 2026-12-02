//! SplitMix64 — der einzige Zufallsbrunnen der Simulation.
//!
//! Ganzzahlarithmetik ohne Seiteneffekte: gleicher Zustand ⇒ gleiche
//! Folge, über Plattformen und Prozessgrenzen hinweg. Gemustert am
//! SFX-Zähler aus `re-audio`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Rng(pub u64);

impl Rng {
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Gleichverteilung auf [0, 1): die oberen 24 Bits als Bruch —
    /// 2⁻²⁴ ist Zweierpotenz, die Multiplikation ist exakt.
    #[inline]
    pub fn unit(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / 16_777_216.0)
    }

    /// Lineare Mischung der Zufallsbreite [lo, hi].
    #[inline]
    pub fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.unit()
    }

    /// Gleichverteilte Raumrichtung: Würfel in [-1,1]³, normiert.
    /// Nur `sqrt` im Hot-Pfad; die Richtungsverteilung ist leicht
    /// zu den Ecken hin verschoben — für Effekt-Streuung bewusst
    /// in Kauf genommen und überall identisch.
    pub fn direction(&mut self) -> [f32; 3] {
        loop {
            let x = self.range(-1.0, 1.0);
            let y = self.range(-1.0, 1.0);
            let z = self.range(-1.0, 1.0);
            let l2 = x * x + y * y + z * z;
            if l2 > 1e-6 {
                let inv = 1.0 / l2.sqrt();
                return [x * inv, y * inv, z * inv];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folge_stabil_ueber_prozessgrenzen() {
        // Ankerwert: ändert sich einer, ist der Brunnen verbogen.
        let mut r = Rng(7);
        assert_eq!(r.next_u64(), 0x63CB_E1E4_5932_0DD7);
        let mut a = Rng(42);
        let mut b = Rng(42);
        for _ in 0..1000 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn einheiten_und_breiten_halten_ihre_grenzen() {
        let mut r = Rng(1);
        for _ in 0..10_000 {
            let u = r.unit();
            assert!((0.0..1.0).contains(&u), "unit außerhalb: {u}");
            let w = r.range(-2.0, 3.0);
            assert!((-2.0..3.0).contains(&w), "range außerhalb: {w}");
            let d = r.direction();
            let l2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
            assert!((l2 - 1.0).abs() < 1e-6, "Richtung nicht normiert: {l2}");
        }
    }
}
