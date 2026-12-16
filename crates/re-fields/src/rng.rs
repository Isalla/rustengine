//! SplitMix64 — der einzige Zufallsbrunnen des Feldes.
//!
//! Ganzzahlarithmetik ohne Seiteneffekte: gleicher Zustand ⇒ gleiche
//! Folge, über Plattformen und Prozessgrenzen hinweg. Gemustert am
//! Brunnen aus `re-audio` und `re-vfx` — derselbe Ankerwert.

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

    /// Gleichverteilung auf [-1, 1). Die Verdopplung ist exakt,
    /// die Subtraktion ist exakt für Beträge ≤ 2.
    #[inline]
    pub fn signed(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folge_stabil_ueber_prozessgrenzen() {
        // Ankerwert: identisch zu `re-vfx::rng` — verbogene Brunnen
        // fallen hier und dort gleichzeitig auf.
        let mut r = Rng(7);
        assert_eq!(r.next_u64(), 0x63CB_E1E4_5932_0DD7);
        let mut a = Rng(42);
        let mut b = Rng(42);
        for _ in 0..1000 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
    }

    #[test]
    fn einheiten_und_vorzeichen_halten_ihre_grenzen() {
        let mut r = Rng(1);
        for _ in 0..10_000 {
            let u = r.unit();
            assert!((0.0..1.0).contains(&u), "unit außerhalb: {u}");
            let s = r.signed();
            assert!((-1.0..1.0).contains(&s), "signed außerhalb: {s}");
        }
    }
}
