//! Der Mixer: Stimmen-Pool, Bus-Graph, Hall-Zapfen, Sidechain —
//! die Summe des Kerns (Plan: `rendering.md` §6).
//!
//! Arbeitsweise wie ein echter Audio-Callback: `render` füllt
//! `frames` Stereopaare in den Caller-Puffer. Die Satz-Puffer des
//! Graphen dimensionieren beim ersten Aufruf auf die Blocklänge und
//! wachsen mit; der Betrieb selbst erfindel keine Busse oder
//! Stimmen. Der Frame-Pfad ist frei von transcendenter Mathematik:
//! alles, was `exp`/`log`/`powf` brauchte, ist bei `validate`
//! vorkalkuliert (Ausnahmen: die Positions-`sqrt` der räumlichen
//! Dämpfung und das Loop-`%` — beides bitzuverlässige
//! Intrinsic-Operationen).
//!
//! Reihenfolge je Block (Zug für Zug dokumentiert, weil die Tore
//! genau diese Folge prüfen):
//!
//! 1. Bus-Eingangsblöcke nullen.
//! 2. Stimmen abtasten (Pitch, Hüllkurven, Pan, Dämpfung, Gain)
//!    und in ihre Busse summieren.
//! 3. Ducking + Bus-Gain je Bus (Master ausgenommen, der kommt in
//!    Schritt 6): Key-Pegel ist der Block-Spitzenpegel des
//!    Key-Busses; die Hüllkurve schrittet sampleweise, der
//!    Gain wirkt je Sample.
//! 4. Sends in absteigender Ordnung Richtung Master (zyklenfrei by
//!    construction); jeder Bus sendet erst sein gewichtetes Eigen-
//!    signal, und wer tiefer liegt, hat schon empfangen, bevor er
//!    weiterreicht.
//! 5. Hall-Zapfen: der Hall-Bus anteilt unverzüglich in die
//!    Schroeder-Kette; das Nass-Signal addiert auf den Master.
//!    Darum trägt der Hall-Bus keine Sends — die Kette endet am
//!    Zapfen.
//! 6. Master × Master-Gain (× Master-Duck), Klemmung auf ±1.

use crate::bus::{Bus, MASTER};
use crate::reverb::Reverb;
use crate::sample::Sample;
use crate::spatial;

/// Ein Stimmengriff — leere Hülle, der Slot zeigt in den Pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle(pub u32);

/// Mix-Konfiguration: Rate, Poolgröße, Hall-Einstellung.
#[derive(Clone, Debug, PartialEq)]
pub struct MixerCfg {
    pub sample_rate: u32,
    pub voices: usize,
    /// Der Hall-Bus (Bus-Index); None = kein Hall.
    pub reverb_bus: Option<usize>,
    /// Nachhallzeit der Zone in Sekunden.
    pub rt60: f32,
}

impl Default for MixerCfg {
    fn default() -> Self {
        Self {
            sample_rate: 48000,
            voices: 24,
            reverb_bus: None,
            rt60: 1.2,
        }
    }
}

/// Was eine Stimme beim Start und im Betrieb steuert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VoiceCmd {
    pub gain: f32,
    /// -1..=1; mit `pos` gesetzt gewinnt die Weltprojektion.
    pub pan: f32,
    /// Wiedergabe-Multiplikator (Pitch).
    pub speed: f32,
    pub bus: usize,
    pub looping: bool,
    /// Weltort (Some = 3D: Pan aus Hörerprojektion, Dämpfung aus
    /// Entfernung); None = 2D mit `pan`.
    pub pos: Option<[f32; 2]>,
}

impl Default for VoiceCmd {
    fn default() -> Self {
        Self {
            gain: 1.0,
            pan: 0.0,
            speed: 1.0,
            bus: MASTER,
            looping: false,
            pos: None,
        }
    }
}

#[derive(Clone, Copy)]
struct Voice {
    sample: usize,
    cmd: VoiceCmd,
    pos: f32,
    spawn: u64,
    active: bool,
    /// Restsamples der Release-Rampe; 0 = keine Rampe läuft.
    dying: u32,
    total_release: u32,
    /// Ein-Rampe: Counter, der beim Herunterzählen endet.
    fading_in: u32,
    total_fade_in: u32,
}

pub struct Mixer {
    pub cfg: MixerCfg,
    pub listener: spatial::Listener,
    /// Referenz-/Maximal-Entfernung der 3D-Dämpfung.
    pub ref_dist: f32,
    pub max_dist: f32,
    buses: Vec<Bus>,
    samples: Vec<Sample>,
    voices: Vec<Voice>,
    /// Block-Eingänge je Bus (L,R verschachtelt), bei `render`
    /// auf Blocklänge gebracht.
    inputs: Vec<Vec<f32>>,
    reverb: Option<Reverb>,
    /// Satz-Puffer (bei `validate` dimensioniert, im Betrieb frei).
    levels: Vec<f32>,
    order: Vec<usize>,
    frame: u64,
}

impl Mixer {
    pub fn new(cfg: MixerCfg) -> Self {
        let n = cfg.voices.max(1);
        Self {
            cfg,
            listener: spatial::Listener::default(),
            ref_dist: 1.0,
            max_dist: 40.0,
            buses: vec![Bus::new("master", MASTER as u32)],
            samples: Vec::new(),
            voices: vec![idle_voice(); n],
            inputs: Vec::new(),
            reverb: None,
            levels: Vec::new(),
            order: Vec::new(),
            frame: 0,
        }
    }

    /// Bus anhängen (Ordnung automatisch fortschreitend).
    pub fn add_bus(&mut self, name: &str) -> usize {
        let order = self.buses.len() as u32;
        self.buses.push(Bus::new(name, order));
        self.buses.len() - 1
    }

    pub fn bus(&self, i: usize) -> &Bus {
        &self.buses[i]
    }

    pub fn bus_mut(&mut self, i: usize) -> &mut Bus {
        &mut self.buses[i]
    }

    /// Sample in die Tabelle stellen; der Rückgabe-Index gehört der
    /// Stimme (`play_at`).
    pub fn add_sample(&mut self, s: Sample) -> usize {
        self.samples.push(s);
        self.samples.len() - 1
    }

    /// Graph prüfen und alle Vorkalkulationen einfrieren:
    /// Bus-Koeffizienten, Hall-Zone, Satz-Puffer.
    pub fn validate(&mut self) -> Result<(), String> {
        let n = self.buses.len();
        for (i, b) in self.buses.iter().enumerate() {
            for s in &b.sends {
                if s.bus >= n || s.bus == i {
                    return Err(format!("Bus {i}: ungültiger Send {}", s.bus));
                }
                if self.buses[s.bus].order >= b.order {
                    return Err(format!(
                        "Bus {i}: Send zu Bus {} zeigt nicht Richtung Master (Zyklusgefahr)",
                        s.bus
                    ));
                }
            }
            if let Some(k) = b.key {
                if k >= n || k == i {
                    return Err(format!("Bus {i}: ungültiges Key {k}"));
                }
            }
        }
        if let Some(rb) = self.cfg.reverb_bus {
            if rb >= n || rb == MASTER {
                return Err("Hall-Bus muss ein Bus > 0 sein".into());
            }
            if !self.buses[rb].sends.is_empty() {
                return Err("der Hall-Bus darf keine Sends tragen".into());
            }
            self.reverb = Some(Reverb::new(self.cfg.sample_rate, self.cfg.rt60));
        }
        for b in &mut self.buses {
            b.prepare(self.cfg.sample_rate);
        }
        self.inputs = vec![Vec::new(); n];
        self.levels = vec![0.0; n];
        self.order = (0..n).collect();
        self.order.sort_by_key(|&i| self.buses[i].order);
        Ok(())
    }

    /// Stimme starten; None, wenn Sample- oder Bus-Index ungültig
    /// ist. Bei vollem Pool stiehlt sie die älteste aktive Stimme.
    pub fn play_at(&mut self, sample: usize, mut cmd: VoiceCmd) -> Option<Handle> {
        if sample >= self.samples.len() || cmd.bus >= self.buses.len() {
            return None;
        }
        if cmd.pos.is_none() {
            cmd.pan = cmd.pan.clamp(-1.0, 1.0);
        }
        let slot = match self.voices.iter().position(|v| !v.active) {
            Some(i) => i,
            None => self
                .voices
                .iter()
                .enumerate()
                .min_by_key(|(_, v)| v.spawn)
                .map(|(i, _)| i)?,
        };
        self.voices[slot] = Voice {
            sample,
            cmd,
            pos: 0.0,
            spawn: self.frame,
            active: true,
            dying: 0,
            total_release: 0,
            fading_in: 0,
            total_fade_in: 0,
        };
        Some(Handle(slot as u32))
    }

    /// Bequemlichkeit: Sample anhängen und sofort spielen.
    pub fn play(&mut self, s: Sample, cmd: VoiceCmd) -> Handle {
        let i = self.add_sample(s);
        self.play_at(i, cmd).expect("frisch angehängter Index")
    }

    /// Sofort-Stille: die Stimme wird frei, ihr Bus-Zweig stumt.
    pub fn stop(&mut self, h: Handle) {
        if let Some(v) = self.voices.get_mut(h.0 as usize) {
            v.active = false;
        }
    }

    /// Weiche Abschaltung über `seconds` (Rampe von der vollen
    /// Amplitude herab — hart abschneiden würde Klicks geben).
    /// Die Stimme endet spätestens mit der Rampe.
    pub fn stop_release(&mut self, h: Handle, seconds: f32) {
        if let Some(v) = self.voices.get_mut(h.0 as usize) {
            let f = (seconds * self.cfg.sample_rate as f32).round() as u32;
            if f > 0 && v.active {
                v.dying = f;
                v.total_release = f;
            } else {
                v.active = false;
            }
        }
    }

    /// Start-Rampe nachrüsten (Fade-in in Sekunden).
    pub fn set_fade_in(&mut self, h: Handle, seconds: f32) {
        if let Some(v) = self.voices.get_mut(h.0 as usize) {
            let f = (seconds * self.cfg.sample_rate as f32).round() as u32;
            v.fading_in = f;
            v.total_fade_in = f;
        }
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.active).count()
    }

    /// Die lebende Stimme hinter einem Handle: ihr Kommando zum
    /// Nachfahren (Editor-Inspektion, SFX-Tore). None, wenn der
    /// Slot leer ist oder die Stimme schon endet.
    pub fn voice_cmd(&self, h: Handle) -> Option<VoiceCmd> {
        let v = self.voices.get(h.0 as usize)?;
        v.active.then_some(v.cmd)
    }

    pub fn frames_rendered(&self) -> u64 {
        self.frame
    }

    /// Blockpuffer auf `frames` Stereopaare bringen und nullen.
    fn reset_block(&mut self, frames: usize) {
        let len = frames * 2;
        for v in self.inputs.iter_mut() {
            if v.len() != len {
                v.clear();
                v.resize(len, 0.0);
            } else {
                v.fill(0.0);
            }
        }
    }

    /// `frames` Frames mischen, Stereopaare in `out` (Länge
    /// mindestens `frames·2`) schreiben. Vor `validate()` ist der
    /// Mixer still.
    pub fn render(&mut self, frames: usize, out: &mut [f32]) {
        out[..frames * 2].fill(0.0);
        if self.inputs.is_empty() {
            return; // nicht validiert: bewusste Stille
        }
        self.reset_block(frames);
        // 2. Stimmen in ihre Busse summieren.
        for vi in 0..self.voices.len() {
            if !self.voices[vi].active {
                continue;
            }
            let (l, r, bus) = self.voice_frame(vi, frames);
            let acc = &mut self.inputs[bus];
            for i in 0..frames {
                acc[i * 2] += l[i];
                acc[i * 2 + 1] += r[i];
            }
        }
        // 3. Key-Pegel (Blockspitzen) vor jeder Gewichtung messen.
        for i in 0..self.inputs.len() {
            let mut peak = 0.0f32;
            for s in &self.inputs[i] {
                peak = peak.max(s.abs());
            }
            self.levels[i] = peak;
        }
        // 3./4. Abwärtspassade über die Busse (höchste Ordnung
        //     zuerst, Master zuletzt): ducken + gewichten, dann
        //     per Send nach unten durchreichen — so empfängt jeder
        //     Bus alle Zubringer, bevor er selbst gewichtet wird.
        //     Die Hüllkurve schrittet sampleweise; blockweises
        //     Halten würde die Attack verwischen.
        for step in (1..self.order.len()).rev() {
            let i = self.order[step];
            let lvl = match self.buses[i].key {
                Some(k) => self.levels[k],
                None => 0.0,
            };
            let g = self.buses[i].gain;
            let blk = &mut self.inputs[i];
            if self.buses[i].ducks() {
                for k in 0..frames {
                    let s = g * self.buses[i].duck_gain(lvl);
                    blk[k * 2] *= s;
                    blk[k * 2 + 1] *= s;
                }
            } else {
                for s in blk.iter_mut() {
                    *s *= g;
                }
            }
            if !self.buses[i].sends.is_empty() {
                let sends: Vec<(usize, f32)> = self.buses[i]
                    .sends
                    .iter()
                    .map(|s| (s.bus, s.gain))
                    .collect();
                let len = self.inputs[i].len();
                // Zielbusse haben streng niedrigere Ordnung und
                // damit kleineren Index — Scheibe unter i nehmen.
                let (head, tail) = self.inputs.split_at_mut(i);
                let src = std::mem::take(&mut tail[0]);
                for (dst, sg) in sends {
                    if dst >= i {
                        continue; // weicher Schutz; validate lehnt ab
                    }
                    let d = &mut head[dst];
                    for k in 0..len {
                        d[k] += src[k] * sg;
                    }
                }
                tail[0] = src;
            }
        }
        // 5. Hall-Zapfen: trocken rein, nass auf den Master.
        if let Some(rb) = self.cfg.reverb_bus {
            if rb < self.inputs.len() {
                if let Some(rev) = &mut self.reverb {
                    let dry = std::mem::take(&mut self.inputs[rb]);
                    let wet = &mut self.inputs[MASTER];
                    for k in 0..frames {
                        let x = dry[k * 2] * 0.5 + dry[k * 2 + 1] * 0.5;
                        let (wl, wr) = rev.process(x);
                        wet[k * 2] += wl;
                        wet[k * 2 + 1] += wr;
                    }
                    self.inputs[rb] = dry; // enthält nur Nullen
                }
            }
        }
        // 6. Master-Gain (× samplegerechter Master-Duck), Addition
        //    auf den Caller-Puffer, Klemmung.
        let mg0 = self.buses[MASTER].gain;
        let key0 = self.buses[MASTER].key;
        let master_ducks = self.buses[MASTER].ducks();
        let m = &self.inputs[MASTER];
        for k in 0..frames {
            let d = match key0 {
                Some(kk) if master_ducks => self.buses[MASTER].duck_gain(self.levels[kk]),
                _ => 1.0,
            };
            let s = mg0 * d;
            let l = out[k * 2] + m[k * 2] * s;
            let r = out[k * 2 + 1] + m[k * 2 + 1] * s;
            out[k * 2] = l.clamp(-1.0, 1.0);
            out[k * 2 + 1] = r.clamp(-1.0, 1.0);
        }
        self.frame += frames as u64;
    }

    /// Eine Stimme über `frames` Frames abtasten; liefert die
    /// Stereobeiträge und ihren Bus. Zugfolge fest: Sample-Abtastung
    /// → Ein-Rampe → Release-Rampe → Gain·Dämpfung → Pan.
    fn voice_frame(&mut self, vi: usize, frames: usize) -> (Vec<f32>, Vec<f32>, usize) {
        let cmd = self.voices[vi].cmd;
        // Daten-Klon statt Dauerborrrehen — der Kern kopiert
        // Werte, keine Pfade (Box A hält den Typ einfach).
        let sample = self.samples[self.voices[vi].sample].clone();
        let total = sample.frames();
        let mut l = vec![0.0f32; frames];
        let mut r = vec![0.0f32; frames];
        // Welt-Pan/Dämpfung hängen am Hörer — einmal je Block.
        let (pan_l, pan_r) = if let Some(p) = cmd.pos {
            let pan = spatial::pan_of(&self.listener, p);
            spatial::pan_weights(pan)
        } else {
            spatial::pan_weights(cmd.pan)
        };
        let atten = match cmd.pos {
            Some(p) => {
                let dx = p[0] - self.listener.pos[0];
                let dy = p[1] - self.listener.pos[1];
                spatial::attenuate((dx * dx + dy * dy).sqrt(), self.ref_dist, self.max_dist)
            }
            None => 1.0,
        };
        let base = cmd.gain * atten;
        // Satzraten-Abgleich: eine 44.1-kHz-Stimme in einem
        // 48-kHz-Mixer läuft korrekt gestimmt ab (lineare
        // Interpolation trägt die Verformung).
        let ratio = sample.rate() as f32 / self.cfg.sample_rate as f32;
        let v = &mut self.voices[vi];
        if total == 0 {
            v.active = false; // leeres Sample: nichts abzuspielen
            return (l, r, cmd.bus);
        }
        for i in 0..frames {
            // Hüllkurven: Ein- und Aus-Rampe, sonst Konstante 1.
            let mut env = 1.0f32;
            if v.total_fade_in > 0 && v.fading_in > 0 {
                env = (v.total_fade_in - v.fading_in) as f32 / v.total_fade_in as f32;
                v.fading_in -= 1;
                if v.fading_in == 0 {
                    v.total_fade_in = 0;
                }
            }
            if v.dying > 0 {
                env *= v.dying as f32 / v.total_release.max(1) as f32;
                v.dying -= 1;
                if v.dying == 0 {
                    v.active = false;
                }
            }
            let (sl, sr) = sample.read(v.pos, cmd.looping);
            l[i] = sl * env * base * pan_l;
            r[i] = sr * env * base * pan_r;
            v.pos += cmd.speed * ratio;
            if !cmd.looping && v.pos >= total as f32 {
                v.active = false;
            }
            if !v.active {
                // Stimme endet hier: der Rest des Blocks bleibt leer.
                for k in i + 1..frames {
                    l[k] = 0.0;
                    r[k] = 0.0;
                }
                break;
            }
        }
        (l, r, cmd.bus)
    }
}

fn idle_voice() -> Voice {
    Voice {
        sample: 0,
        cmd: VoiceCmd::default(),
        pos: 0.0,
        spawn: u64::MAX,
        active: false,
        dying: 0,
        total_release: 0,
        fading_in: 0,
        total_fade_in: 0,
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn square(value: f32, n: usize) -> Sample {
        Sample::mono(vec![value; n])
    }

    /// Voll ausgestatteter Test-Mixer: Key-Bus, Musik-Bus mit
    /// Sidechain + Send, Hall-Bus, eine 3D- und eine 2D-Stimme.
    fn aufbau() -> Mixer {
        let mut m = Mixer::new(MixerCfg {
            reverb_bus: Some(3),
            voices: 6,
            ..Default::default()
        });
        let key = m.add_bus("key");
        let music = m.add_bus("music");
        let hall = m.add_bus("hall");
        assert_eq!((key, music, hall), (1, 2, 3));
        m.bus_mut(music).key = Some(key);
        m.bus_mut(music).ratio = 4.0;
        m.bus_mut(music).threshold = 0.25;
        m.bus_mut(music).attack_ms = 1.0;
        m.bus_mut(music).sends.push(crate::bus::Send {
            bus: MASTER,
            gain: 1.0,
        });
        m.validate().expect("Graph gültig");
        m
    }

    #[test]
    fn frisch_gleiche_akt_bitgenau() {
        // Determinismus-Doktrin: derselbe Aufbau + dieselbe
        // Aktionsfolge liefert bitgleiche Frames.
        let misch = || {
            let mut m = aufbau();
            let a = m.add_sample(square(0.8, 4800));
            let b = m.add_sample(square(0.5, 4800));
            m.play_at(
                a,
                VoiceCmd {
                    bus: 2,
                    pos: Some([3.0, -4.0]),
                    ..Default::default()
                },
            )
            .unwrap();
            m.play_at(
                b,
                VoiceCmd {
                    bus: 3,
                    pan: 0.6,
                    speed: 1.5,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut out = vec![0.0f32; 2048 * 2 * 4];
            for blk in 0..4 {
                m.render(2048, &mut out[blk * 2048 * 2..]);
            }
            out
        };
        let x = misch();
        let y = misch();
        assert_eq!(x, y, "zwei Frisch-Aufbauten mischen bitverschieden");
        let peak = x.iter().fold(0.0f32, |a, &s| a.max(s.abs()));
        assert!(peak > 0.0 && peak <= 1.0, "Peak {peak} außerhalb (0,1)");
    }

    #[test]
    fn nicht_validiert_ist_still() {
        let mut m = Mixer::new(MixerCfg::default());
        m.play(square(1.0, 100), VoiceCmd::default());
        let mut out = vec![7.0f32; 64];
        m.render(32, &mut out);
        assert!(out.iter().all(|&s| s == 0.0), "stumme Pflicht vor validate");
    }

    #[test]
    fn send_kaskade_gleich_direkt() {
        // voice→Bus 1→Send→Master muss bitgleich voice→Master sein
        // (Gain 1, Send 1: die Multiplikation mit 1.0 ist exakt).
        let mut a = Mixer::new(MixerCfg::default());
        a.validate().unwrap();
        let s = a.add_sample(square(0.25, 512));
        a.play_at(s, VoiceCmd::default()).unwrap();

        let mut b = Mixer::new(MixerCfg::default());
        let one = b.add_bus("one");
        b.bus_mut(one).sends.push(crate::bus::Send {
            bus: MASTER,
            gain: 1.0,
        });
        b.validate().unwrap();
        let s2 = b.add_sample(square(0.25, 512));
        b.play_at(
            s2,
            VoiceCmd {
                bus: one,
                ..Default::default()
            },
        )
        .unwrap();

        let mut oa = vec![0.0f32; 1024];
        let mut ob = vec![0.0f32; 1024];
        a.render(512, &mut oa);
        b.render(512, &mut ob);
        assert_eq!(oa, ob, "Send-Kaskade mischt anders als direkt");
    }

    #[test]
    fn daempfung_viertel_bei_doppelter_distanz() {
        let mk = |d: f32| {
            let mut m = Mixer::new(MixerCfg::default());
            m.ref_dist = 1.0;
            m.validate().unwrap();
            let s = m.add_sample(square(1.0, 256));
            m.play_at(
                s,
                VoiceCmd {
                    pos: Some([0.0, -d]),
                    ..Default::default()
                },
            )
            .unwrap();
            let mut out = vec![0.0f32; 512];
            m.render(256, &mut out);
            out
        };
        let nah = mk(1.0);
        let fern = mk(2.0);
        for k in 0..nah.len() {
            assert!(nah[k] > 0.0, "Block endet zu früh bei k={k}");
            assert_eq!(nah[k] * 0.25, fern[k], "Dämpfung nicht exakt 1/d²");
        }
    }

    #[test]
    fn master_klemmt_auf_eins() {
        let mut m = Mixer::new(MixerCfg {
            voices: 12,
            ..Default::default()
        });
        m.validate().unwrap();
        let s = m.add_sample(square(1.0, 256));
        for _ in 0..12 {
            m.play_at(s, VoiceCmd::default()).unwrap();
        }
        let mut out = vec![0.0f32; 512];
        m.render(256, &mut out);
        assert!(
            out.iter().all(|&v| (-1.0..=1.0).contains(&v)),
            "Klemmung fehlt"
        );
        assert!(out.contains(&1.0), "nie angeschlagen");
    }

    #[test]
    fn sidechain_duckt_lauten_key() {
        let mut m = aufbau();
        let loud = m.add_sample(square(0.8, 200_000)); // Key-Bus
        let quiet = m.add_sample(square(0.5, 200_000)); // Musik
        m.play_at(
            loud,
            VoiceCmd {
                bus: 1,
                ..Default::default()
            },
        )
        .unwrap();
        m.play_at(
            quiet,
            VoiceCmd {
                bus: 2,
                ..Default::default()
            },
        )
        .unwrap();
        let mut frueh = vec![0.0f32; 1024];
        let mut spaet = vec![0.0f32; 1024];
        m.render(512, &mut frueh);
        for _ in 0..20 {
            m.render(512, &mut spaet);
        }
        let peak = |v: &[f32]| v.iter().fold(0.0f32, |a, &s| a.max(s.abs()));
        assert!(
            peak(&spaet) < peak(&frueh) * 0.7,
            "Ducking wirkt nicht: früh {}, spät {}",
            peak(&frueh),
            peak(&spaet)
        );
    }

    #[test]
    fn hall_zapfen_nur_nass_auf_master() {
        // Stimme nur auf dem Hall-Bus: Master hört trockenes nie —
        // erst der Hall meldet sich (kürzeste Kammleitung 1422,
        // der Allpass gibt im selben Frame durch).
        let mut m = Mixer::new(MixerCfg {
            reverb_bus: Some(1),
            ..Default::default()
        });
        m.add_bus("hall");
        m.validate().unwrap();
        let s = m.add_sample(square(0.5, 64));
        m.play_at(
            s,
            VoiceCmd {
                bus: 1,
                ..Default::default()
            },
        )
        .unwrap();
        let mut out = vec![0.0f32; 4096 * 2];
        m.render(4096, &mut out);
        assert!(
            out[..1400 * 2].iter().all(|&v| v == 0.0),
            "Trockenes signalte auf den Master"
        );
        let spaet = out[1400 * 2..].iter().fold(0.0f32, |a, &v| a.max(v.abs()));
        assert!(spaet > 0.0, "nie ein Nachklang auf dem Master");
    }

    #[test]
    fn stimmen_pool_stiehlt_aelteste() {
        let mut m = Mixer::new(MixerCfg {
            voices: 2,
            ..Default::default()
        });
        m.validate().unwrap();
        let s = m.add_sample(square(0.2, 48000));
        let a = m
            .play_at(
                s,
                VoiceCmd {
                    looping: true,
                    ..Default::default()
                },
            )
            .unwrap();
        m.play_at(
            s,
            VoiceCmd {
                looping: true,
                ..Default::default()
            },
        )
        .unwrap();
        m.play_at(
            s,
            VoiceCmd {
                looping: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(m.active_voices(), 2, "Pool wächst über seine Größe");
        // `a` war die älteste — sie ist der Stimme zum Opfer gefallen.
        let mut out = vec![0.0f32; 16];
        m.render(4, &mut out);
        m.stop(a); // darf nicht panieren, auch wenn die Stimme frei ist
    }

    #[test]
    fn loop_lebt_endlos_ohne_loop_endet() {
        let mk = |looping: bool| {
            let mut m = Mixer::new(MixerCfg::default());
            m.validate().unwrap();
            let s = m.add_sample(square(0.5, 4));
            m.play_at(
                s,
                VoiceCmd {
                    looping,
                    ..Default::default()
                },
            )
            .unwrap();
            let mut out = vec![0.0f32; 1000 * 2];
            m.render(1000, &mut out);
            (m.active_voices(), out)
        };
        let (aktiv_loop, out_loop) = mk(true);
        let (aktiv_einmal, out_einmal) = mk(false);
        assert_eq!(aktiv_loop, 1, "Loop-Stimme endete");
        assert_eq!(aktiv_einmal, 0, "Einmal-Stimme lebt noch");
        assert!(out_loop.iter().all(|&v| v > 0.0), "Loop bricht ein");
        assert_eq!(out_einmal[8], 0.0, "nach Sample-Ende kam noch Ton");
    }

    #[test]
    fn stop_release_raeumt_puenktlich() {
        let mut m = Mixer::new(MixerCfg::default());
        m.validate().unwrap();
        let s = m.add_sample(square(0.5, 48000));
        let h = m
            .play_at(
                s,
                VoiceCmd {
                    looping: true,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut out = vec![0.0f32; 16 * 2];
        m.render(16, &mut out);
        m.stop_release(h, 0.001); // 48 Samples
        assert_eq!(m.active_voices(), 1, "Rampe lief nicht an");
        let mut out2 = vec![0.0f32; 100 * 2];
        m.render(100, &mut out2);
        assert_eq!(m.active_voices(), 0, "Rampe endete nicht");
    }
}
