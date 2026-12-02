//! SFX-Event-Ebene: benannte Events über Sample-Varianten mit
//! deterministischer Variation (Gain/Pitch), ausgelöst gegen einen
//! Mixer.
//!
//! Ein Event ist die Hülle, welche die Spieleentwicklung um den
//! Roh-Mixer legt: „Schritt links" wählt eine Variante aus dem
//! Sample-Vorrat und wirft sie mit leicht variiertem Pegel und
//! Pitch in den Bus — zweimal derselbe Schritt klingt nie identisch,
//! aber zweimal derselbe Seed liefert bitgenau denselben Stream.
//! Die Zufallsquelle ist SplitMix64 — reine `u64`-
//! Ganzzahlarithmetik, auf jeder Plattform bitidentisch, kein
//! Transzendentes, kein System-Zufall.

use crate::mixer::{Handle, Mixer, VoiceCmd};

/// SplitMix64-Schritt (Stahl-Golden-Ratio-Konstante).
const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;

/// Eine Variante: Sample-Index (Mixer-Tabelle) plus Variationsspanne.
/// `weight == 0` heißt: nie wählen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Variant {
    pub sample: usize,
    pub gain_lo: f32,
    pub gain_hi: f32,
    pub speed_lo: f32,
    pub speed_hi: f32,
    pub weight: u32,
}

impl Variant {
    /// fester Wert über alle Spannen (Sample, Gain, Pitch).
    pub fn fixed(sample: usize, gain: f32, speed: f32) -> Self {
        Self {
            sample,
            gain_lo: gain,
            gain_hi: gain,
            speed_lo: speed,
            speed_hi: speed,
            weight: 1,
        }
    }

    /// Sample mit Spannen — die übliche Form für Gameplay-SFX.
    pub fn rolled(sample: usize, gain: (f32, f32), speed: (f32, f32), weight: u32) -> Self {
        Self {
            sample,
            gain_lo: gain.0,
            gain_hi: gain.1,
            speed_lo: speed.0,
            speed_hi: speed.1,
            weight,
        }
    }
}

/// Ein Event: gemeinsame Grundkommando-Hälfte plus Variantenliste.
#[derive(Clone, Debug, Default)]
pub struct Event {
    /// Bus, Loop, 3D-Startort — alles außer Gain/Pitch kommt unverändert durch.
    pub base: VoiceCmd,
    pub variants: Vec<Variant>,
}

/// Die Event-Bank: Name → Event, dazu der Determinismus-Zustand.
#[derive(Default)]
pub struct Sfx {
    state: u64,
    events: Vec<(String, Event)>,
}

impl Sfx {
    /// Bank mit festem Startwert — gleicher Seed + gleiche
    /// Triggerfolge = gleiche Auswahlfolge (Tor der Ebene).
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed,
            events: Vec::new(),
        }
    }

    /// Event aufnehmen; liefert die Kennung. Namen dürfen
    /// mehrfach zeigen — `id(name)` trifft den ersten Treffer.
    pub fn add(&mut self, name: &str, ev: Event) -> usize {
        self.events.push((name.to_string(), ev));
        self.events.len() - 1
    }

    pub fn id(&self, name: &str) -> Option<usize> {
        self.events.iter().position(|(n, _)| n == name)
    }

    pub fn event(&self, id: usize) -> Option<&Event> {
        self.events.get(id).map(|(_, e)| e)
    }

    pub fn event_mut(&mut self, id: usize) -> Option<&mut Event> {
        self.events.get_mut(id).map(|(_, e)| e)
    }

    /// Event auslösen (Bus/Loop aus `base`); None, wenn das Event
    /// unbekannt oder seine Variantenliste leer ist.
    pub fn trigger(&mut self, name: &str, m: &mut Mixer) -> Option<Handle> {
        self.trigger_id(self.id(name)?, m, None)
    }

    /// Event an einem Weltort auslösen (3D-Pan/Dämpfung im Mixer).
    pub fn trigger_at(&mut self, name: &str, m: &mut Mixer, pos: [f32; 2]) -> Option<Handle> {
        self.trigger_id(self.id(name)?, m, Some(pos))
    }

    /// Kern: Variante würfeln, Gain/Pitch in den Spannen mischen,
    /// alles andere aus `base` übernehmen. Die Rechenschritte sind
    /// fest überliefert — Nachkommastelle für Nachkommastelle.
    fn trigger_id(&mut self, id: usize, m: &mut Mixer, pos: Option<[f32; 2]>) -> Option<Handle> {
        let ev = self.events.get(id)?.1.clone();
        let total: u64 = ev.variants.iter().map(|v| v.weight as u64).sum();
        if total == 0 {
            return None;
        }
        let pick = self.next_u64() % total;
        let mut acc = 0u64;
        let v = *ev.variants.iter().find(|v| {
            acc += v.weight as u64;
            pick < acc
        })?;
        let mut cmd = ev.base;
        if let Some(p) = pos {
            cmd.pos = Some(p);
        }
        cmd.gain *= v.gain_lo + (v.gain_hi - v.gain_lo) * self.next_unit();
        cmd.speed *= v.speed_lo + (v.speed_hi - v.speed_lo) * self.next_unit();
        m.play_at(v.sample, cmd)
    }

    /// SplitMix64-Nachkomme — die einzige Zufallsquelle der Engine-
    /// Audioebene (Ganzzahlarithmetik, platformneutral).
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Gleichverteilt in [0,1): die oberen 24 Bit durch 2^24 —
    /// Teilung durch einer Zweierpotenz ist bitgenau.
    fn next_unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / 16777216.0
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Sample;

    fn bank(m: &mut Mixer) -> Sfx {
        let s = m.add_sample(Sample::mono(vec![0.5; 64]));
        let mut fx = Sfx::new(7);
        fx.add(
            "tritt",
            Event {
                base: VoiceCmd::default(),
                variants: vec![
                    Variant::rolled(s, (0.25, 0.75), (0.9, 1.1), 1),
                    Variant::rolled(s, (0.25, 0.75), (0.9, 1.1), 1),
                ],
            },
        );
        fx
    }

    #[test]
    fn gleicher_seed_gleiche_folge_bitgenau() {
        // Das Haupttor der Ebene: zwei Banken mit gleichem Seed und
        // derselben Triggerfolge — die Kommandos müssen Stelle für
        // Stelle gleich sein.
        let mut m1 = Mixer::new(Default::default());
        let mut m2 = Mixer::new(Default::default());
        m1.validate().unwrap();
        m2.validate().unwrap();
        let mut f1 = Sfx::new(1234);
        let mut f2 = Sfx::new(1234);
        for m in [&mut m1, &mut m2] {
            let s = m.add_sample(Sample::mono(vec![0.5; 64]));
            f1.add(
                "t",
                Event {
                    base: VoiceCmd::default(),
                    variants: vec![Variant::rolled(s, (0.2, 0.8), (0.5, 1.5), 3)],
                },
            );
            f2.add(
                "t",
                Event {
                    base: VoiceCmd::default(),
                    variants: vec![Variant::rolled(s, (0.2, 0.8), (0.5, 1.5), 3)],
                },
            );
        }
        let mut out1 = Vec::new();
        let mut out2 = Vec::new();
        for _ in 0..20 {
            let h1 = f1.trigger("t", &mut m1).unwrap();
            let h2 = f2.trigger("t", &mut m2).unwrap();
            out1.push(m1.voice_cmd(h1).unwrap());
            out2.push(m2.voice_cmd(h2).unwrap());
        }
        assert_eq!(out1, out2, "Seed-Folge nicht reproduzierbar");
        let a = out1[0];
        let b = out1[1];
        assert!(
            (a.gain - b.gain).abs() > 1e-6 || (a.speed - b.speed).abs() > 1e-6,
            "Variation bleibt aus: {a:?} == {b:?}"
        );
    }

    #[test]
    fn spannen_halten_jeden_wurf_ein() {
        let mut m = Mixer::new(Default::default());
        m.validate().unwrap();
        let mut fx = bank(&mut m);
        for _ in 0..200 {
            let h = fx.trigger("tritt", &mut m).unwrap();
            let c = m.voice_cmd(h).unwrap();
            assert!((0.25..=0.75).contains(&c.gain), "Gain {c:?}");
            assert!((0.9..=1.1).contains(&c.speed), "Speed {c:?}");
            m.stop(h);
        }
    }

    #[test]
    fn gewicht_null_wird_nie_gewahlt() {
        let mut m = Mixer::new(Default::default());
        m.validate().unwrap();
        let a = m.add_sample(Sample::mono(vec![0.5; 64]));
        let b = m.add_sample(Sample::mono(vec![-0.5; 64]));
        let mut fx = Sfx::new(99);
        fx.add(
            "nur_a",
            Event {
                base: VoiceCmd::default(),
                variants: vec![
                    Variant::rolled(a, (1.0, 1.0), (1.0, 1.0), 1),
                    Variant::rolled(b, (1.0, 1.0), (1.0, 1.0), 0),
                ],
            },
        );
        for _ in 0..200 {
            let h = fx.trigger("nur_a", &mut m).unwrap();
            assert!(!m.voice_cmd(h).unwrap().looping);
            // Der Sampleinhalt entscheidet: a beginnt positiv, b
            // negativ — ein Trigger pro Runde, dann Stopp.
            let mut buf = vec![0.0f32; 4];
            m.render(2, &mut buf);
            assert!(buf[0] > 0.0, "Variante mit Gewicht 0 gewählt");
            m.stop(h);
        }
    }

    #[test]
    fn unbekanntes_und_leeres_event_sagen_nur_nein() {
        let mut m = Mixer::new(Default::default());
        m.validate().unwrap();
        let mut fx = bank(&mut m);
        assert!(fx.trigger("nirgends", &mut m).is_none());
        let leer = fx.add("leer", Event::default());
        assert!(fx.event(leer).unwrap().variants.is_empty());
        assert!(fx.trigger("leer", &mut m).is_none());
        assert_eq!(m.active_voices(), 0);
    }

    #[test]
    fn orts_ausloser_setzt_die_kommando_halfte() {
        let mut m = Mixer::new(Default::default());
        m.validate().unwrap();
        let mut fx = bank(&mut m);
        let h = fx.trigger_at("tritt", &mut m, [3.0, -2.0]).unwrap();
        assert_eq!(m.voice_cmd(h).unwrap().pos, Some([3.0, -2.0]));
    }
}
