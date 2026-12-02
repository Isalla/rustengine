//! Sample-Puffer und Abtast-Logik: lineares Nachschlagen mit
//! Position (Pitch) und Loop.
//!
//! Die Abtastung ist durchgehend linear interpoliert — billig,
//! gestimmt, und auf jeder Plattform dieselbe Befehlsfolge. Der
//! Loop-Rand interpoliert über das Feldende hinweg zum ersten
//! Sample (physikalisch korrekt für Schleifen ohne Sprungstelle bei
//! passendem Rand); ohne Loop wird an beide Enden geklemmt.

/// Ein Sample: Datentensor (immer `f32`), Kanalanzahl (`1` oder `2`)
/// und Satzrate (für den Pitch-Abgleich im Mixer).
/// Bewusst ein OWNED-Datenträger: der Mixer hält sie in einer
/// Tabelle, Stimmen verweisen per Index (Audio-Callback-Regel:
/// keine Referenzen, die den Lifetime des Callbacks berühren).
#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    data: Vec<f32>,
    channels: usize,
    rate: u32,
}

impl Sample {
    /// Aus fertigen Samples — `channels` muss 1 oder 2 sein.
    pub fn new(data: Vec<f32>, channels: usize) -> Option<Self> {
        if channels == 0 || channels > 2 || !data.len().is_multiple_of(channels) {
            return None;
        }
        Some(Self {
            data,
            channels,
            rate: 48000,
        })
    }

    pub fn mono(data: Vec<f32>) -> Self {
        Self {
            data,
            channels: 1,
            rate: 48000,
        }
    }

    pub fn stereo(data: Vec<f32>) -> Self {
        debug_assert_eq!(data.len() % 2, 0);
        Self {
            data,
            channels: 2,
            rate: 48000,
        }
    }

    /// Satzrate setzen (WAV-Import) — Verkettung, keine Überraschung.
    pub fn at(mut self, rate: u32) -> Self {
        self.rate = rate;
        self
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn frames(&self) -> usize {
        self.data.len() / self.channels
    }

    /// Rohwert an linearer Sample-Stelle `i` (ohne Interpolation) —
    /// für Codec-Roundtrips und Inspektion. `0` außerhalb des Feldes.
    pub fn frame_value(&self, i: usize) -> f32 {
        self.data.get(i).copied().unwrap_or(0.0)
    }

    /// Samples an Position `pos` (in Frames, beliebige
    /// nicht-negative Stelle), linear interpoliert. Liefert (L, R).
    /// `looping` wickelt die Position modulo ab; sonst wird an
    /// beide Enden geklemmt.
    pub fn read(&self, pos: f32, looping: bool) -> (f32, f32) {
        let n = self.frames();
        if n == 0 {
            return (0.0, 0.0);
        }
        let last = (n - 1) as f32;
        let p = if looping {
            pos % n as f32
        } else {
            pos.clamp(0.0, last)
        };
        let i0 = p.floor() as usize;
        let f = p - i0 as f32;
        let i1 = if looping {
            (i0 + 1) % n
        } else {
            (i0 + 1).min(n - 1)
        };
        if self.channels == 1 {
            let a = self.data[i0];
            let b = self.data[i1];
            (a + (b - a) * f, a + (b - a) * f)
        } else {
            let al = self.data[i0 * 2];
            let bl = self.data[i1 * 2];
            let ar = self.data[i0 * 2 + 1];
            let br = self.data[i1 * 2 + 1];
            (al + (bl - al) * f, ar + (br - ar) * f)
        }
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_verwirft_kanaele_un_d_restsamples() {
        assert!(Sample::new(vec![0.0; 7], 2).is_none());
        assert!(Sample::new(vec![0.0; 4], 0).is_none());
        assert!(Sample::new(vec![0.0; 4], 3).is_none());
        assert_eq!(Sample::new(vec![0.0; 4], 2).unwrap().frames(), 2);
    }

    #[test]
    fn abtastung_ganzzahlig_und_dazwischen() {
        let s = Sample::mono(vec![0.0, 1.0, 0.5, -0.5]);
        assert_eq!(s.read(0.0, false), (0.0, 0.0));
        assert_eq!(s.read(1.0, false), (1.0, 1.0));
        assert_eq!(s.read(1.5, false), (0.75, 0.75));
        assert_eq!(s.read(2.5, false), (0.0, 0.0));
    }

    #[test]
    fn loop_wickelt_ueber_und_interpoliert_ueber_den_rand() {
        // Feld [0, 1]: bei pos 1.5 erwartet man die Hälfte der
        // Rückseite (1 → 0), also 0.5 — der Rand ist keine Kante.
        let s = Sample::mono(vec![0.0, 1.0]);
        assert_eq!(s.read(1.5, true), (0.5, 0.5));
        assert_eq!(s.read(2.0, true), (0.0, 0.0));
    }

    #[test]
    fn stereo_liest_getrennte_kanaele() {
        let s = Sample::stereo(vec![0.0, 1.0, 0.5, -0.5]);
        assert_eq!(s.read(0.5, false), (0.25, 0.25));
        assert_eq!(s.read(1.0, false), (0.5, -0.5));
    }

    #[test]
    fn leeres_feld_ist_stille() {
        let s = Sample::mono(vec![]);
        assert_eq!(s.read(3.7, false), (0.0, 0.0));
        assert_eq!(s.read(3.7, true), (0.0, 0.0));
    }
}
