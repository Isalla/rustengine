//! Backends: wie der gemischte Block die Welt erreicht.
//!
//! Der stumme Backend (`Silent`) ist immer verfügbar — er ist der
//! Grund, warum der Kern ohne jede Audio-Systembibliothek baut und
//! läuft (Pi, CI, Headless-Tore): mischen, Frames zählen, Graphen
//! validieren, nie ein Gerät anfassen. Der Geräte-Pfad über cpal
//! dockt in Box B am Feature `device` an; die Shape, die er
//! später füttert, ist dieselbe: `Mixer::render(frames, out)` in
//! einen Caller-Puffer.

use crate::mixer::Mixer;

/// Der stumme Backend: pumpt einen Mixer in festem Blockraster,
/// ohne je ein Gerät zu öffnen. `last_block()` gibt den letzten
/// gemischten Block heraus — Tore prüfen darüber den Ton, nicht
/// nur das Zählen.
pub struct Silent {
    block: usize,
    scratch: Vec<f32>,
    frames: u64,
}

impl Silent {
    /// Backend mit Blockraster von `block` Frames (mind. 1).
    pub fn new(block: usize) -> Self {
        let block = block.max(1);
        Self {
            block,
            scratch: vec![0.0; block * 2],
            frames: 0,
        }
    }

    /// Pumpt `total_frames` Frames durch `mixer`; der Rest eines
    /// angeschnittenen Schlussblocks wird korrekt klein gemischt.
    /// Liefert die tatsächlich gemischte Framezahl.
    pub fn pump(&mut self, mixer: &mut Mixer, total_frames: u64) -> u64 {
        let mut done = 0u64;
        while done < total_frames {
            let n = ((total_frames - done).min(self.block as u64)) as usize;
            // Bei n < block mischt render nur n Stereopaare in den
            // Scratch — die Felder dahinter bleiben unangetastet.
            mixer.render(n, &mut self.scratch);
            done += n as u64;
        }
        self.frames += done;
        done
    }

    /// Insgesamt gepumpte Frames (über alle `pump`-Aufrufe).
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Der zuletzt gemischte Block (L, R verschachtelt).
    pub fn last_block(&self) -> &[f32] {
        &self.scratch
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;

    #[test]
    fn pump_zahlt_jeden_frame_einmal() {
        let mut m = Mixer::new(Default::default());
        m.validate().unwrap();
        let mut s = Silent::new(128);
        assert_eq!(s.pump(&mut m, 1000), 1000);
        assert_eq!(s.pump(&mut m, 0), 0);
        assert_eq!(s.pump(&mut m, 130), 130);
        assert_eq!(s.frames(), 1130);
        assert_eq!(m.frames_rendered(), 1130);
    }

    #[test]
    fn silent_hoert_den_ton_bis_in_den_schlussblock() {
        // Rechteck über 132 Frames: Nach 2·64 vollen Blöcken bleibt
        // ein Schlussblock von 2 Frames — er muss weiterhin Ton
        // bringen, und die Stimme darf ihre Feldkante nicht
        // überschritten haben.
        let mut m = Mixer::new(Default::default());
        m.validate().unwrap();
        let s = m.add_sample(Sample::mono(vec![0.5; 132]));
        m.play_at(s, Default::default()).unwrap();
        let mut b = Silent::new(64);
        b.pump(&mut m, 130);
        let block = b.last_block().to_vec();
        assert!(block[0] > 0.0 && block[1] > 0.0, "Schlussblock stumm");
        assert_eq!(m.active_voices(), 1, "Stimme endete zu früh");
    }

    #[test]
    fn graph_ohne_validate_bleibt_still() {
        let mut m = Mixer::new(Default::default());
        m.play(Sample::mono(vec![1.0; 64]), Default::default());
        let mut b = Silent::new(32);
        b.pump(&mut m, 32);
        assert!(b.last_block().iter().all(|&v| v == 0.0));
    }
}
