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
//!
//! Räumlicher Ausgang (Sound Box A): der Mixer mischt je Layout —
//! Stereo (Default, alle älteren Tore laufen bitgleich weiter),
//! Binaural, 5.1-Bett (VBAP) und 2D-FOA. Die Gesetze wohnen in
//! [`crate::out`]; Stimmen mit `pos` werden in die Bett-/FOA-Kanäle
//! punktortet, 2D-Pan-Stimmen bleiben auf dem Stereopaar (bzw. bei
//! FOA auf der Front-Halbkugel). Das LFE-Kanälchen bleibt stumm.

use crate::bus::{Bus, MASTER};
use crate::immersive::{ObjectBlock, ObjectTap, ObjectTrack};
use crate::out::{self, Layout};
use crate::reverb::Reverb;
use crate::sample::Sample;
use crate::spatial;
use crate::stream::VoiceStream;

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
    /// Objekt-Kennung für die immersive Ausgabe (Sound Box C):
    /// 0 = nur Bett (Default, alle älteren Tore bitgleich), > 0 =
    /// die Stimme wird zusätzlich als Objektspur aufgezeichnet,
    /// sobald der Mixer einen Zapfhahn hat (siehe
    /// [`Mixer::enable_objects`]).
    pub object: u32,
    /// Hall-Weg 0..=1 (Ton-Kit Kiste 5): die trockene Stimme wird
    /// zusätzlich — vor jeder Bus-Gewichtung, also pre-fade — als
    /// Zapfen in die Hall-Zone gereicht. Wirkt nur, wenn der Mixer
    /// eine Hall-Zone hat (`MixerCfg::reverb_bus`); 0 = trocken
    /// (Default, alle älteren Tore bitgleich).
    pub hall: f32,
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
            object: 0,
            hall: 0.0,
        }
    }
}

#[derive(Clone)]
struct Voice {
    sample: usize,
    /// Streaming-Stimme (KI-Box): Some = der Ringpuffer mit diesem Index
    /// ist die Quelle, die Sample-Zelle bleibt unbenutzt. None = normale
    /// Sample-Stimme (alle älteren Tore laufen bitgleich weiter).
    stream: Option<usize>,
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
    /// Binaural-Zustand (Layout `Binaural`): je Ohr eine
    /// 64-Frame-Ringleitung für den Laufzeitversatz, der gemeinsame
    /// Schreibcursor und die Einpol-Schattenfilter der beiden Ohren.
    /// Für andere Layouts bleiben die Felder unberührt.
    ring_l: [f32; 64],
    ring_r: [f32; 64],
    ring_i: usize,
    sch_l: f32,
    sch_r: f32,
}

/// Vorspan einer Objektspur im Block: (Kennung, Weltort, Gain, Spur).
type DrySpur = (u32, Option<[f32; 2]>, f32, Vec<f32>);

pub struct Mixer {
    pub cfg: MixerCfg,
    pub listener: spatial::Listener,
    /// Ausgabebas (Sound Box A): Stereo (Default), Binaural, 5.1-Bett
    /// oder 2D-FOA. `render` schreibt `frames · layout.channels()`.
    pub layout: Layout,
    /// Objekt-Zapfhahn (Sound Box C): `Some` zeichnet je Block die
    /// trockenen Spuren der Stimmen mit `VoiceCmd.object > 0` auf —
    /// die Bett-Ausgabe bleibt davon bitgleich unberührt.
    objtap: Option<crate::immersive::ObjectTap>,
    /// Referenz-/Maximal-Entfernung der 3D-Dämpfung.
    pub ref_dist: f32,
    pub max_dist: f32,
    buses: Vec<Bus>,
    samples: Vec<Sample>,
    /// Ringpuffer der Streaming-Stimmen (KI-Box), Index vom Voice gehalten.
    streams: Vec<VoiceStream>,
    voices: Vec<Voice>,
    /// Block-Eingänge je Bus (Kanal verschachtelt), bei `render`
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
            layout: Layout::Stereo,
            objtap: None,
            ref_dist: 1.0,
            max_dist: 40.0,
            buses: vec![Bus::new("master", MASTER as u32)],
            samples: Vec::new(),
            streams: Vec::new(),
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

    /// Zahl der Busse (Master mitgezählt).
    pub fn bus_count(&self) -> usize {
        self.buses.len()
    }

    /// Bus an seinem Namen suchen — derselbe Index, den `bus_mut`
    /// und `VoiceCmd::bus` verlangen; None für unbekannte Namen.
    pub fn find_bus(&self, name: &str) -> Option<usize> {
        self.buses.iter().position(|b| b.name == name)
    }

    /// Namen aller Busse, Index-Reihenfolge — die Bank, die Agentin
    /// und Panel sehen dieselbe Liste.
    pub fn bus_names(&self) -> Vec<&str> {
        self.buses.iter().map(|b| b.name.as_str()).collect()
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
        cmd.hall = if cmd.hall.is_finite() {
            cmd.hall.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let slot = self.pick_slot()?;
        self.voices[slot] = Voice {
            sample,
            stream: None,
            cmd,
            pos: 0.0,
            spawn: self.frame,
            active: true,
            dying: 0,
            total_release: 0,
            fading_in: 0,
            total_fade_in: 0,
            // Binaural-Zustand startet leer — ein Nachfahren einer
            // alten Ring-Füllung würde Gespenster aus der Tiefe holen.
            ring_l: [0.0; 64],
            ring_r: [0.0; 64],
            ring_i: 0,
            sch_l: 0.0,
            sch_r: 0.0,
        };
        Some(Handle(slot as u32))
    }

    /// Freier Slot, sonst Diebstahl der ältesten aktiven Stimme —
    /// das Rückgrat von `play_at` und `play_stream`.
    fn pick_slot(&mut self) -> Option<usize> {
        match self.voices.iter().position(|v| !v.active) {
            Some(i) => Some(i),
            None => self
                .voices
                .iter()
                .enumerate()
                .min_by_key(|(_, v)| v.spawn)
                .map(|(i, _)| i),
        }
    }

    /// Bequemlichkeit: Sample anhängen und sofort spielen.
    pub fn play(&mut self, s: Sample, cmd: VoiceCmd) -> Handle {
        let i = self.add_sample(s);
        self.play_at(i, cmd).expect("frisch angehängter Index")
    }

    /// KI-Box: Ringpuffer in die Strom-Tabelle stellen; der
    /// Rückgabe-Index gehört `play_stream`. Satzrate `rate` (der
    /// Erzeuger liefert in seiner Rate, der Ratio-Abgleich stimmt ihn
    /// zum Mixer ab), Kapazität mindestens `min_cap` Frames.
    pub fn add_stream(&mut self, rate: u32, min_cap: usize) -> usize {
        self.streams.push(VoiceStream::new(rate, min_cap));
        self.streams.len() - 1
    }

    /// Erzeuger-Tür: Mono-PCM in den Ring legen. Zurückgegeben wird
    /// die angenommene Zahl; der Überhang zählt der Ring als Verwurf
    /// (Diagnose `VoiceStream::dropped`), nie als Überholspur am Hörer.
    pub fn push_stream(&mut self, stream: usize, data: &[f32]) -> usize {
        match self.streams.get_mut(stream) {
            Some(s) => s.push(data),
            None => 0,
        }
    }

    /// Der Erzeuger ist fertig: die Stimme endet, sobald ihr Leser
    /// die Schreibkante erreicht hat (`drained`).
    pub fn end_stream(&mut self, stream: usize) {
        if let Some(s) = self.streams.get_mut(stream) {
            s.end();
        }
    }

    /// Streaming-Stimme starten; Slot-Wahl und Stehlen wie `play_at`.
    /// `cmd.looping` ist ohne Bedeutung — ein Strom endet über
    /// `end_stream`, nicht über seine Länge.
    pub fn play_stream(&mut self, stream: usize, mut cmd: VoiceCmd) -> Option<Handle> {
        if stream >= self.streams.len() || cmd.bus >= self.buses.len() {
            return None;
        }
        if cmd.pos.is_none() {
            cmd.pan = cmd.pan.clamp(-1.0, 1.0);
        }
        cmd.hall = if cmd.hall.is_finite() {
            cmd.hall.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let slot = self.pick_slot()?;
        self.voices[slot] = Voice {
            sample: 0,
            stream: Some(stream),
            cmd,
            pos: 0.0,
            spawn: self.frame,
            active: true,
            dying: 0,
            total_release: 0,
            fading_in: 0,
            total_fade_in: 0,
            // wie bei `play_at`: leer starten, keine Gespenster.
            ring_l: [0.0; 64],
            ring_r: [0.0; 64],
            ring_i: 0,
            sch_l: 0.0,
            sch_r: 0.0,
        };
        Some(Handle(slot as u32))
    }

    /// Lebt die Stimme noch? Der Erzeuger-Takt prüft damit, ob er
    /// weiterschöpfen muss oder der Satz durch ist.
    pub fn stream_active(&self, h: Handle) -> bool {
        self.voices.get(h.0 as usize).is_some_and(|v| v.active)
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

    /// Kanalbreite eines Frames — die Länge, die `render` pro Frame
    /// in den Caller-Puffer schreibt.
    pub fn channels(&self) -> usize {
        self.layout.channels()
    }

    /// Den Objekt-Zapfhahn für immersive Ausgabe an (Sound Box C):
    /// ab sofort zeichnet jede Stimme mit `VoiceCmd.object > 0`
    /// zusätzlich ihre trockene Mono-Spur und Start-Metadaten auf —
    /// die Bett-Ausgabe bleibt bitgleich unberührt. `budget_frames`
    /// begrenzt den Ring; Überlauf wirft das älteste Ende und zählt
    /// über [`ObjectTap::dropped`] mit.
    pub fn enable_objects(&mut self, budget_frames: usize) {
        self.objtap = Some(ObjectTap::new(budget_frames));
    }

    /// Zapfhahn-Fernsicht (Lage, `dropped`); `None` = aus.
    pub fn objects(&self) -> Option<&ObjectTap> {
        self.objtap.as_ref()
    }

    /// Alle gehaltenen Blöcke herausnehmen und den Ring leeren (der
    /// Überlaufzähler bleibt stehen). Konsumenten — privater Encoder
    /// oder REOF-Schreiber — holen sich so ihre Scheiben ab.
    pub fn take_object_blocks(&mut self) -> Vec<ObjectBlock> {
        match &mut self.objtap {
            Some(tap) => tap.drain(),
            None => Vec::new(),
        }
    }

    /// Blockpuffer auf `frames` Frames je Layoutkanal bringen und
    /// nullen.
    fn reset_block(&mut self, frames: usize) {
        let len = frames * self.channels();
        for v in self.inputs.iter_mut() {
            if v.len() != len {
                v.clear();
                v.resize(len, 0.0);
            } else {
                v.fill(0.0);
            }
        }
    }

    /// `frames` Frames mischen, Layout-Kanäle verschachtelt in `out`
    /// (Länge mindestens `frames · channels()`) schreiben. Vor
    /// `validate()` ist der Mixer still.
    pub fn render(&mut self, frames: usize, out: &mut [f32]) {
        let n = self.channels();
        out[..frames * n].fill(0.0);
        if self.inputs.is_empty() {
            return; // nicht validiert: bewusste Stille
        }
        self.reset_block(frames);
        // 2. Stimmen in ihre Busse summieren. Läuft ein Zapfhahn
        //    (Box C), schreiben Objektstimmen ihre trockene Spur mit
        //    — dieselben Züge, die ohnehin gerechnet werden; das
        //    Bett bleibt bitgleich unberührt.
        let tap_on = self.objtap.is_some();
        let mut dry: Vec<DrySpur> = Vec::new();
        for vi in 0..self.voices.len() {
            if !self.voices[vi].active {
                continue;
            }
            let want = tap_on && self.voices[vi].cmd.object > 0;
            let (beitrag, spur, bus) = self.voice_frame(vi, frames, n, want);
            if let Some(d) = spur {
                let cmd = self.voices[vi].cmd;
                dry.push((cmd.object, cmd.pos, cmd.gain, d));
            }
            let acc = &mut self.inputs[bus];
            for i in 0..frames * n {
                acc[i] += beitrag[i];
            }
            // Hall-Weg (Ton-Kit Kiste 5): der trockene Beitrag wandert
            // zusätzlich pre-fade in die Hall-Zone. Bei hall = 0 (dem
            // Default aller älteren Tore) bleibt die Schleife ungetreten.
            if let Some(rb) = self.cfg.reverb_bus {
                let h = self.voices[vi].cmd.hall;
                if h > 0.0 && rb != bus && rb < self.inputs.len() {
                    let nass = &mut self.inputs[rb];
                    for i in 0..nass.len() {
                        nass[i] += beitrag[i] * h;
                    }
                }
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
                    for c in 0..n {
                        blk[k * n + c] *= s;
                    }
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
        // 5. Hall-Zapfen: trocken rein, nass auf den Master. Bei FOA
        //     trägt nur die W-Komponente (nasser Schall ist omni).
        if let Some(rb) = self.cfg.reverb_bus {
            if rb < self.inputs.len() {
                if let Some(rev) = &mut self.reverb {
                    let dry = std::mem::take(&mut self.inputs[rb]);
                    let wet = &mut self.inputs[MASTER];
                    let foa = self.layout == Layout::Foa2D;
                    for k in 0..frames {
                        let x = if foa {
                            dry[k * n]
                        } else {
                            dry[k * n] * 0.5 + dry[k * n + 1] * 0.5
                        };
                        let (wl, wr) = rev.process(x);
                        wet[k * n] += wl;
                        if !foa {
                            wet[k * n + 1] += wr;
                        }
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
            for c in 0..n {
                let v = out[k * n + c] + m[k * n + c] * s;
                out[k * n + c] = v.clamp(-1.0, 1.0);
            }
        }
        // 7. Zapfhahn (Box C): den Block fertig stellen — Spuren in
        //    Slot-Reihenfolge je Kennung zusammenfassen (determin-
        //    istische Addition), dann stabil nach Kennung sortieren.
        //    Leere Blöcke entstehen nicht.
        if let Some(tap) = &mut self.objtap {
            if !dry.is_empty() {
                let mut tracks: Vec<ObjectTrack> = Vec::new();
                for (id, pos, gain, d) in dry {
                    match tracks.iter_mut().find(|t| t.id == id) {
                        Some(t) => {
                            for (a, b) in t.dry.iter_mut().zip(d) {
                                *a += b;
                            }
                        }
                        None => tracks.push(ObjectTrack {
                            id,
                            pos,
                            gain,
                            dry: d,
                        }),
                    }
                }
                tracks.sort_by_key(|t| t.id);
                tap.push(ObjectBlock {
                    start: self.frame,
                    tracks,
                });
            }
        }
        self.frame += frames as u64;
    }

    /// Eine Stimme über `frames` Frames abtasten; liefert den
    /// verschachtelten Kanalbeitrag (Layout-Breite) und ihren Bus.
    /// Zugfolge fest: Quellen-Abtastung → Ein-Rampe → Release-Rampe →
    /// Gain·Dämpfung → Layout-Gesetz. Der Stereo-Pad rechnet Zug für
    /// Zug wie vor der Layout-Stufe (bitgleiche Tore); die anderen
    /// Gesetze sitzen in `crate::out`. Quelle ist eine Sample-Zelle
    /// oder — KI-Box — ein `VoiceStream`-Ring aus der Strom-Tabelle.
    fn voice_frame(
        &mut self,
        vi: usize,
        frames: usize,
        n: usize,
        want_dry: bool,
    ) -> (Vec<f32>, Option<Vec<f32>>, usize) {
        let cmd = self.voices[vi].cmd;
        // Daten-Klon statt Dauerborrrehen — der Kern kopiert
        // Werte, keine Pfade (Box A hält den Typ einfach). Eine
        // Streaming-Stimme hat kein Sample: sie leiht sich den Ring
        // aus der Mixer-Tabelle; der Leszug selbst ändert ihn nicht,
        // erst am Ende wird der Lesewasserstand zurückgespiegelt.
        enum Quelle {
            Sample(Sample),
            Ring(usize),
        }
        let quelle = match self.voices[vi].stream {
            None => Quelle::Sample(self.samples[self.voices[vi].sample].clone()),
            Some(i) => Quelle::Ring(i),
        };
        let mut block = vec![0.0f32; frames * n];
        // Trockene Objektspur (Box C): eigene Schreibung, dieselben
        // Züge wie das Bett — nur ohne jedes Layout-Gesetz.
        let mut dry: Option<Vec<f32>> = if want_dry {
            Some(vec![0.0; frames])
        } else {
            None
        };
        // Welt-Pan/Dämpfung hängen am Hörer — einmal je Block.
        let dir = cmd.pos.map(|p| spatial::dir_of(&self.listener, p));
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
        // Das Layout-Gesetz wird je Block vorbereitet — im Sample-
        // Loop liegen nur noch Multiplikationen (und die Ring-
        // Lesezugriffe des Binauralpfads).
        enum Gesetz {
            Stereo,
            Binaural(out::BinauralLaw),
            Bett([f32; 5]),
            BettPan,
            Foa([f32; 3]),
        }
        let law = match self.layout {
            Layout::Stereo => Gesetz::Stereo,
            Layout::Binaural => Gesetz::Binaural(out::binaural_law(
                dir.map_or(cmd.pan, |d| d.0),
                self.cfg.sample_rate,
            )),
            Layout::Surround51 => match dir {
                Some((s, f)) => Gesetz::Bett(out::vbap_51(s, f)),
                None => Gesetz::BettPan,
            },
            Layout::Foa2D => match dir {
                Some((s, f)) => Gesetz::Foa(out::foa_encode(s, f, 1.0)),
                None => {
                    // 2D-Pan auf der Vorderhalbkugel: Richtung
                    // (pan, 1) normiert.
                    let s = cmd.pan;
                    let len = (1.0 + s * s).sqrt();
                    Gesetz::Foa(out::foa_encode(s / len, 1.0 / len, 1.0))
                }
            },
        };
        // Satzraten-Abgleich: eine 44.1-kHz-Stimme in einem
        // 48-kHz-Mixer läuft korrekt gestimmt ab (lineare
        // Interpolation trägt die Verformung).
        let rate = match &quelle {
            Quelle::Sample(s) => s.rate(),
            Quelle::Ring(i) => self.streams[*i].rate(),
        };
        let ratio = rate as f32 / self.cfg.sample_rate as f32;
        let v = &mut self.voices[vi];
        if matches!(&quelle, Quelle::Sample(s) if s.frames() == 0) {
            v.active = false; // leeres Sample: nichts abzuspielen
            return (block, None, cmd.bus);
        }
        // Ein leerer Ring ist kein Tod: die Stimme wartet stumm, bis
        // der Erzeuger liefert (Unterlauf-semantik der KI-Box).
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
            let (sl, sr) = match &quelle {
                Quelle::Sample(s) => s.read(v.pos, cmd.looping),
                Quelle::Ring(i) => {
                    let x = self.streams[*i].at(v.pos);
                    (x, x)
                }
            };
            if let Some(d) = &mut dry {
                // Vortrocken-Mix: Quelle × Hüllkurve × Gain·Dämpfung,
                // vor jeder Panung (Mono-Mischung wie im Bett-Pfad).
                d[i] = (sl * 0.5 + sr * 0.5) * env * base;
            }
            match &law {
                Gesetz::Stereo => {
                    block[i * 2] = sl * env * base * pan_l;
                    block[i * 2 + 1] = sr * env * base * pan_r;
                }
                Gesetz::Binaural(bl) => {
                    // Mono-Mischung in beide Ohrringe schreiben; das
                    // FERNE Ohr tappt verzögert (Zweipunkt-
                    // Interpolation) und trägt den Kopfschatten, das
                    // NAHE Ohr nimmt das direkte Signal.
                    let m = sl * 0.5 + sr * 0.5;
                    let ii = v.ring_i;
                    v.ring_l[ii] = m;
                    v.ring_r[ii] = m;
                    let dmax = bl.delay.min(62.0);
                    let di = dmax as usize;
                    let df = dmax - di as f32;
                    let tap_fern = |ring: &[f32; 64]| -> f32 {
                        let a = ring[(ii + 64 - di) & 63];
                        if df > 0.0 {
                            let b = ring[(ii + 63 - di) & 63];
                            a + (b - a) * df
                        } else {
                            a
                        }
                    };
                    // right_is_far: rechts ist die ferne Seite
                    // (Quelle links) → rechts gets the tap.
                    let (tl, tr) = if bl.right_is_far {
                        (m, tap_fern(&v.ring_r))
                    } else {
                        (tap_fern(&v.ring_l), m)
                    };
                    // Einpol y += a·(x − y); das nahe Ohr springt
                    // auf a = 1 (Direktdurchgabe — die Subtraktion
                    // würde sonst ulps kosten), das ferne dunkelt ab.
                    let a_l = if bl.right_is_far { 1.0 } else { bl.shadow };
                    let a_r = if bl.right_is_far { bl.shadow } else { 1.0 };
                    v.sch_l = if a_l == 1.0 {
                        tl
                    } else {
                        v.sch_l + a_l * (tl - v.sch_l)
                    };
                    v.sch_r = if a_r == 1.0 {
                        tr
                    } else {
                        v.sch_r + a_r * (tr - v.sch_r)
                    };
                    v.ring_i = (ii + 1) & 63;
                    let (wl, wr) = if bl.right_is_far {
                        (bl.w_near, bl.w_far)
                    } else {
                        (bl.w_far, bl.w_near)
                    };
                    block[i * 2] = v.sch_l * env * base * wl;
                    block[i * 2 + 1] = v.sch_r * env * base * wr;
                }
                Gesetz::Bett(w) => {
                    let e = (sl * 0.5 + sr * 0.5) * env * base;
                    block[i * n] = e * w[0];
                    block[i * n + 1] = e * w[1];
                    block[i * n + 2] = e * w[2];
                    block[i * n + 4] = e * w[3];
                    block[i * n + 5] = e * w[4];
                    // LFE (Kanal 3) bleibt stumm.
                }
                Gesetz::BettPan => {
                    block[i * n] = sl * env * base * pan_l;
                    block[i * n + 1] = sr * env * base * pan_r;
                }
                Gesetz::Foa(wxy) => {
                    let e = (sl * 0.5 + sr * 0.5) * env * base;
                    block[i * 3] = e * wxy[0];
                    block[i * 3 + 1] = e * wxy[1];
                    block[i * 3 + 2] = e * wxy[2];
                }
            }
            match &quelle {
                Quelle::Sample(s) => {
                    v.pos += cmd.speed * ratio;
                    if !cmd.looping && v.pos >= s.frames() as f32 {
                        v.active = false;
                    }
                }
                Quelle::Ring(i) => {
                    // Kein Vorauseilen vor den Erzeuger: der Leser
                    // klemmt auf der Schreibkante (Stille und Warten),
                    // bis der Ring wieder liefert. Tot ist die Stimme
                    // erst, wenn `end` signalisiert UND die Kante
                    // erreicht ist — so endet ein Dialogsatz sauber.
                    let st = &self.streams[*i];
                    let kante = st.produced() as f32;
                    let ziel = v.pos + cmd.speed * ratio;
                    v.pos = ziel.min(kante);
                    if st.drained(v.pos) {
                        v.active = false;
                    }
                }
            }
            if !v.active {
                // Stimme endet hier: der Rest des Blocks bleibt leer.
                break;
            }
        }
        if let Quelle::Ring(i) = &quelle {
            // Lesewasserstand zurückspiegeln: der nächste Erzeuger-Takt
            // sieht beim `push`, wie viel Luft der Leser geschafft hat —
            // ohne Spiegel stünde die Überlaufgrenze für immer.
            let pos = self.voices[vi].pos;
            self.streams[*i].sync_read(pos);
        }
        (block, dry, cmd.bus)
    }
}

fn idle_voice() -> Voice {
    Voice {
        sample: 0,
        stream: None,
        cmd: VoiceCmd::default(),
        pos: 0.0,
        spawn: u64::MAX,
        active: false,
        dying: 0,
        total_release: 0,
        fading_in: 0,
        total_fade_in: 0,
        ring_l: [0.0; 64],
        ring_r: [0.0; 64],
        ring_i: 0,
        sch_l: 0.0,
        sch_r: 0.0,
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

    // ── Räumlicher Ausgang (Sound Box A) ──────────────────────────

    /// Rechteck-Stimme auf eine Weltposition, Layout vorgegeben.
    fn layout_mixer(layout: Layout, pos: [f32; 2]) -> Mixer {
        let mut m = Mixer::new(MixerCfg::default());
        m.layout = layout;
        m.validate().unwrap();
        let s = m.add_sample(square(0.5, 200));
        m.play_at(
            s,
            VoiceCmd {
                pos: Some(pos),
                ..Default::default()
            },
        )
        .unwrap();
        m
    }

    fn energie(block: &[f32], n: usize, kanal: usize) -> f32 {
        block
            .chunks_exact(n)
            .map(|f| f[kanal] * f[kanal])
            .sum::<f32>()
    }

    #[test]
    #[allow(clippy::excessive_precision)]
    fn bett_punktortet_harte_quelle_auf_einen_sprecher() {
        // Default-Hörer schaut [0,-1]; die R-Richtung (0.5,0.866)
        // im Hörer-Raum liegt bei Welt [0.5,-0.866]·3. VBAP legt die
        // Quelle exakt auf R, LFE bleibt stumm.
        let mut m = layout_mixer(Layout::Surround51, [1.5, -2.5980762]);
        let mut out = vec![0.0f32; 200 * 6];
        m.render(200, &mut out);
        let e: Vec<f32> = (0..6).map(|k| energie(&out, 6, k)).collect();
        assert!(e[1] > 0.0, "R bleibt stumm: {e:?}");
        for k in [0, 2, 3, 4, 5] {
            assert!(e[k] < 1e-9 * e[1].max(1.0), "Kanal {k} trägt mit: {e:?}");
        }
        assert_eq!(e[3], 0.0, "LFE-Kanälchen klingt");
        // Frontmitte (vorn = -y) → C, Heckmitte (+y) → nur die Backs.
        let mut m = layout_mixer(Layout::Surround51, [0.0, -5.0]);
        let mut out = vec![0.0f32; 200 * 6];
        m.render(200, &mut out);
        let e: Vec<f32> = (0..6).map(|k| energie(&out, 6, k)).collect();
        assert!(
            e[2] > 0.0 && e[0] + e[1] + e[4] + e[5] < 1e-9 * e[2],
            "C: {e:?}"
        );
        let mut m = layout_mixer(Layout::Surround51, [0.0, 5.0]);
        let mut out = vec![0.0f32; 200 * 6];
        m.render(200, &mut out);
        let e: Vec<f32> = (0..6).map(|k| energie(&out, 6, k)).collect();
        assert!(
            e[2] == 0.0 && e[4] > 0.0 && e[5] > 0.0 && e[0] + e[1] == 0.0,
            "Heck: {e:?}"
        );
    }

    #[test]
    fn bett_pan_stimme_bleibt_auf_dem_stereopaar() {
        // Voice ohne pos: klassischer 2D-Pan, nur L/R tragen.
        let mut m = Mixer::new(MixerCfg::default());
        m.layout = Layout::Surround51;
        m.validate().unwrap();
        let s = m.add_sample(square(0.5, 100));
        m.play_at(
            s,
            VoiceCmd {
                pan: -1.0,
                ..Default::default()
            },
        )
        .unwrap();
        let mut out = vec![0.0f32; 100 * 6];
        m.render(100, &mut out);
        let e: Vec<f32> = (0..6).map(|k| energie(&out, 6, k)).collect();
        assert!(e[0] > 0.0, "L stumm: {e:?}");
        assert!(e[1..].iter().all(|&v| v == 0.0), "Pan verlässt L: {e:?}");
    }

    #[test]
    fn foa_harte_seite_traegt_w_und_x_gleich() {
        // Seite +1: (W, X) = (g, √2·g) — der Stereo-Decoder löscht
        // damit exakt das ferne Ohr (Rundlauf durchs Gesetz).
        let mut m = layout_mixer(Layout::Foa2D, [4.0, 0.0]);
        let mut out = vec![0.0f32; 200 * 3];
        m.render(200, &mut out);
        let (w, x, y) = (out[0], out[1], out[2]);
        assert!(w > 0.0 && y.abs() < 1e-7, "W/Y: {w} {y}");
        assert!(
            (x - w * std::f32::consts::SQRT_2).abs() < 1e-6,
            "X ≠ √2·W: {x} {w}"
        );
        let (l, r) = crate::out::foa_decode_stereo(w, x);
        assert!(l > 0.0 && r.abs() < 1e-7, "Decoder-Rundlauf: {l} {r}");
    }

    #[test]
    fn binaural_verzoegert_das_ferne_ohr() {
        // Volle Seite rechts (pos [1,0], Default-Hörer): links ist
        // die ferne Seite — sie setzt erst nach dem ITD-Versatz ein
        // und bleibt durch Kopfschatten leiser.
        let mut m = layout_mixer(Layout::Binaural, [1.0, 0.0]);
        let mut out = vec![0.0f32; 200 * 2];
        m.render(200, &mut out);
        // Die ersten 40 Frames:fernes Ohr stumm, nahes Ohr klingt.
        for k in 0..40 {
            assert_eq!(out[k * 2], 0.0, "L zu früh: Frame {k}");
            assert!(out[k * 2 + 1] > 0.0, "R stumm: Frame {k}");
        }
        let el = energie(&out, 2, 0);
        let er = energie(&out, 2, 1);
        assert!(el > 0.0, "fernes Ohr bleibt ganz stumm");
        assert!(er > el * 4.0, "ILD zu schwach: L {el} R {er}");
    }

    #[test]
    fn stummer_backend_pumpt_breitere_layouts() {
        // Der stumme Pfad muss die Layout-Breite des Mixers treffen
        // und die W-Komponente (Kanal 0) tragen.
        let mut m = layout_mixer(Layout::Foa2D, [4.0, 0.0]);
        let mut b = crate::backend::Silent::new(64);
        b.pump(&mut m, 64);
        let block = b.last_block();
        assert!(block.len() >= 64 * 3, "Scratch zu schmal: {}", block.len());
        // Harte Seite: W und X tragen, Y (vorne) bleibt stumm.
        assert!(block[0] > 0.0, "W stumm");
        assert!(block[1] > 0.0, "X stumm bei voller Seite");
        assert_eq!(block[2], 0.0, "Y klingt frontal null");
    }

    // ── KI-Stimmen-Streaming-Schiene (Sound Box B) ─────────────────

    /// Deterministisches Treppchen-Material ohne Nullwert — die
    /// Referenzquelle für Strom-gegen-Sample-Vergleiche.
    fn treppchen(n: usize) -> Vec<f32> {
        let d: Vec<f32> = (0..n)
            .map(|i| ((i * 37 % 211) as f32) * (1.0 / 211.0) - 0.5)
            .collect();
        assert!(d.iter().all(|v| *v != 0.0), "Testmaterial enthält Null");
        d
    }

    /// Vorbefütterter Strom gegen dieselben Daten als Mono-Sample:
    /// Zug für Zug bitgleich, in jedem Layout und mit Welt-Pan.
    #[test]
    fn strom_gleicht_dem_sample_bitgenau() {
        let data = treppchen(300);
        let cmds = [
            VoiceCmd {
                pan: 0.5,
                ..Default::default()
            },
            VoiceCmd {
                pos: Some([1.5, -2.0]),
                ..Default::default()
            },
        ];
        for layout in [
            Layout::Stereo,
            Layout::Surround51,
            Layout::Foa2D,
            Layout::Binaural,
        ] {
            let n = layout.channels();
            for (ci, cmd) in cmds.iter().enumerate() {
                let mut a = Mixer::new(MixerCfg::default());
                a.layout = layout;
                a.validate().unwrap();
                let s = a.add_sample(Sample::mono(data.clone()));
                a.play_at(s, *cmd).unwrap();
                let mut b = Mixer::new(MixerCfg::default());
                b.layout = layout;
                b.validate().unwrap();
                let si = b.add_stream(48000, 1024);
                assert_eq!(b.push_stream(si, &data), data.len());
                b.end_stream(si);
                b.play_stream(si, *cmd).unwrap();
                for _ in 0..6 {
                    let mut oa = vec![0.0f32; 64 * n];
                    let mut ob = vec![0.0f32; 64 * n];
                    a.render(64, &mut oa);
                    b.render(64, &mut ob);
                    assert_eq!(oa, ob, "Layout {layout:?} Cmd {ci} driften");
                }
            }
        }
    }

    /// Unterlauf-Klemme: ohne frische Chunks wartet die Stimme still
    /// auf der Schreibkante und setzt exakt dort wieder ein.
    #[test]
    fn strom_wartet_bei_unterlauf_und_laeuft_weiter() {
        let data = treppchen(300);
        let mut m = Mixer::new(MixerCfg::default());
        m.validate().unwrap();
        let si = m.add_stream(48000, 1024);
        m.push_stream(si, &data[..100]);
        let h = m.play_stream(si, VoiceCmd::default()).unwrap();
        // Block 1 (64 Frames) ist gedeckt, Block 2 läuft bei 100 leer.
        let mut out = vec![0.0f32; 128 * 2];
        m.render(128, &mut out);
        assert!(out[50 * 2] != 0.0, "Frame 50 müsste tragen");
        for k in 100..128 {
            assert_eq!(out[k * 2], 0.0, "Wartephase trägt: Frame {k}");
        }
        assert!(m.stream_active(h), "Unterlauf darf nicht töten");
        // Nachschub: derselbe Ring, dieselbe Stimme — sie macht genau
        // bei Frame 100 weiter, kein Material verloren. Referenz ist
        // ein volleingefütterter Strom, dessen Leser auf 100 steht.
        m.push_stream(si, &data[100..]);
        m.end_stream(si);
        let mut out2 = vec![0.0f32; 128 * 2];
        m.render(128, &mut out2);
        let mut r = Mixer::new(MixerCfg::default());
        r.validate().unwrap();
        let ri = r.add_stream(48000, 1024);
        r.push_stream(ri, &data);
        r.end_stream(ri);
        let rh = r.play_stream(ri, VoiceCmd::default()).unwrap();
        let rs = rh.0 as usize;
        r.voices[rs].pos = 100.0;
        let mut bezug = vec![0.0f32; 128 * 2];
        r.render(128, &mut bezug);
        assert_eq!(out2, bezug, "Wiederaufnahme weicht von Referenz ab");
        assert!(m.stream_active(h), "Stream ist noch nicht zu Ende");
    }

    /// Ende heißt: `end` signalisiert UND Kante erreicht — vorher
    /// wartet die Stimme, nachher ist sie tot und der Rest still.
    #[test]
    fn strom_endet_erst_mit_end_und_kante() {
        let data = treppchen(80);
        let mut m = Mixer::new(MixerCfg::default());
        m.validate().unwrap();
        let si = m.add_stream(48000, 1024);
        m.push_stream(si, &data);
        let h = m.play_stream(si, VoiceCmd::default()).unwrap();
        let mut out = vec![0.0f32; 128 * 2];
        m.render(128, &mut out);
        // Ohne `end`: Stimme lebt und schweigt ab Frame 80.
        assert!(m.stream_active(h), "ohne end darf sie nicht sterben");
        for k in 80..128 {
            assert_eq!(out[k * 2], 0.0, "Kante trägt: Frame {k}");
        }
        m.end_stream(si);
        let mut out2 = vec![0.0f32; 2 * 2];
        m.render(2, &mut out2);
        assert!(!m.stream_active(h), "end + Kante = Ende");
        assert_eq!(out2, vec![0.0f32; 4], "Leiche klingt");
        // Frischer Strom, sofort beendet, nie gefüttert: erster Frame tot.
        let s2 = m.add_stream(48000, 16);
        m.end_stream(s2);
        let h2 = m.play_stream(s2, VoiceCmd::default()).unwrap();
        let mut out3 = vec![0.0f32; 2 * 2];
        m.render(2, &mut out3);
        assert_eq!(out3, vec![0.0f32; 4], "leerer Endstrom trägt");
        assert!(!m.stream_active(h2), "leerer Endstrom überlebt");
    }

    /// Die mitgelieferte Schiene: `VoiceFeed` schöpft eine Engine
    /// Takt für Takt durch. Unterlauf kostet Zeit, nie Material —
    /// jeder nicht-leere Ausgabezug bleibt bitgleich zur volleingefütterten Referenz.
    #[test]
    fn voicefeed_schopft_die_engine_durch_die_schiene() {
        let data = treppchen(300);
        let mut e = crate::stream::BufferEngine::new(&data, 50);
        let mut m = Mixer::new(MixerCfg::default());
        m.validate().unwrap();
        let mut feed = crate::stream::VoiceFeed::start(&mut m, &e, VoiceCmd::default()).unwrap();
        let mut strom = Vec::new();
        let mut block = vec![0.0f32; 64 * 2];
        loop {
            let alive = feed.pump(&mut m, &mut e);
            m.render(64, &mut block);
            strom.extend_from_slice(&block);
            if !alive {
                break;
            }
        }
        // Referenz: derselbe Stoff, vorab vollständig im Ring.
        let mut r = Mixer::new(MixerCfg::default());
        r.validate().unwrap();
        let si = r.add_stream(48000, 1024);
        r.push_stream(si, &data);
        r.end_stream(si);
        r.play_stream(si, VoiceCmd::default()).unwrap();
        let mut bezug = Vec::new();
        for _ in 0..5 {
            let mut b2 = vec![0.0f32; 64 * 2];
            r.render(64, &mut b2);
            bezug.extend_from_slice(&b2);
        }
        let laut: Vec<f32> = strom
            .chunks_exact(2)
            .map(|p| p[0])
            .filter(|v| *v != 0.0)
            .collect();
        let fest: Vec<f32> = bezug
            .chunks_exact(2)
            .map(|p| p[0])
            .filter(|v| *v != 0.0)
            .collect();
        assert_eq!(laut.len(), data.len(), "Verlust oder Dublette");
        assert_eq!(laut, fest, "Taktung verändert Material");
    }

    /// Die Strom-Türen prüfen ihre Indizes, bevor sie Stimmen bauen.
    #[test]
    fn stuermische_tueren_pruefen_indizes() {
        let mut m = Mixer::new(MixerCfg::default());
        m.validate().unwrap();
        assert_eq!(m.push_stream(0, &[1.0]), 0, "Ring 0 existiert nicht");
        m.end_stream(0); // darf nicht beißen
        assert!(m.play_stream(0, VoiceCmd::default()).is_none());
        let si = m.add_stream(48000, 16);
        let hoch = VoiceCmd {
            bus: 99,
            ..Default::default()
        };
        assert!(m.play_stream(si, hoch).is_none(), "Bus 99 existiert nicht");
        assert!(m.play_stream(si, VoiceCmd::default()).is_some());
    }

    // ── Immersive Ausgabe (Sound Box C) ───────────────────────────────

    use crate::immersive::{decode_reof, encode_reof};

    /// Drehbuch: Objekt 7 zweimal (gleiche Kennung → Summe), Objekt 8
    /// mit Weltposition, dazu eine reine Bett-Stimme. `getappt` schaltet
    /// den Zapfhahn an, `objektiert` die Kennungen scharf.
    fn object_script(getappt: bool, objektiert: bool) -> Mixer {
        let obj = |id: u32| if objektiert { id } else { 0 };
        let mut m = Mixer::new(MixerCfg::default());
        if getappt {
            m.enable_objects(1 << 20);
        }
        m.validate().unwrap();
        let s = m.add_sample(square(0.5, 100));
        for gain in [0.5, 0.5] {
            m.play_at(
                s,
                VoiceCmd {
                    gain,
                    object: obj(7),
                    ..Default::default()
                },
            );
        }
        m.play_at(
            s,
            VoiceCmd {
                gain: 1.0,
                object: obj(8),
                pos: Some([3.0, 4.0]),
                ..Default::default()
            },
        );
        m.play_at(s, VoiceCmd::default());
        m
    }

    #[test]
    fn objektspur_trocken_summiert_und_traegt_metadaten() {
        let mut m = object_script(true, true);
        let mut out = vec![0.0f32; 10 * 2];
        m.render(10, &mut out);
        let blocks = m.take_object_blocks();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].start, 0);
        assert_eq!(
            blocks[0].tracks.len(),
            2,
            "zwei Spuren, nach Kennung sortiert"
        );
        let t7 = &blocks[0].tracks[0];
        assert_eq!(t7.id, 7);
        assert_eq!(t7.pos, None, "2D-Stimme hat keinen Weltort");
        assert_eq!(t7.gain, 0.5);
        // Trockene Summe je Stimme: (0.5·0.5 + 0.5·0.5)·1.0·0.5 = 0.25;
        // zwei Stimmen Kennung 7 → 0.50 je Frame.
        assert_eq!(t7.dry.len(), 10);
        assert!(
            t7.dry.iter().all(|&v| (v - 0.50).abs() < 1e-7),
            "Summe falsch: {:?}",
            &t7.dry[..2]
        );
        let t8 = &blocks[0].tracks[1];
        assert_eq!(t8.id, 8);
        assert_eq!(t8.pos, Some([3.0, 4.0]));
        // Nach dem Holen ist der Ring leer und nichts überlaufen.
        assert!(m.take_object_blocks().is_empty());
        assert_eq!(m.objects().unwrap().dropped, 0);
    }

    #[test]
    fn zapfhahn_laesst_bett_bitgleich() {
        // Dieselbe Musik: einmal als Objekt mit Zapfhahn, einmal reines
        // Bett — die Bett-Ausgabe darf nicht eine Ulp anders klingen.
        let mut a = object_script(true, true);
        let mut b = object_script(false, false);
        let mut oa = vec![0.0f32; 64 * 2];
        let mut ob = vec![0.0f32; 64 * 2];
        for k in 0..4 {
            a.render(16, &mut oa);
            b.render(16, &mut ob);
            assert_eq!(oa, ob, "Bett drifft in Block {k}");
        }
        // Zapfhahn an, aber kein Objekt gesetzt: keine Spur, kein Block.
        let mut c = object_script(true, false);
        let mut oc = vec![0.0f32; 16 * 2];
        c.render(16, &mut oc);
        assert!(c.take_object_blocks().is_empty());
    }

    #[test]
    fn reof_strom_ist_reproduzierbar_und_verlustfrei() {
        let lauf = |m: &mut Mixer| {
            let mut out = vec![0.0f32; 32 * 2];
            m.render(16, &mut out);
            m.render(16, &mut out);
            let tap = m.objects().unwrap();
            encode_reof(tap, m.cfg.sample_rate)
        };
        let mut a = object_script(true, true);
        let mut b = object_script(true, true);
        let bytes_a = lauf(&mut a);
        let bytes_b = lauf(&mut b);
        assert_eq!(bytes_a, bytes_b, "zwei gleiche Läufe, zwei Bytefolgen");
        let strom = decode_reof(&bytes_a).expect("eigener Strom lesbar");
        assert_eq!(strom.sample_rate, 48000);
        assert_eq!(strom.blocks.len(), 2, "ein Block je render-Aufruf");
        assert_eq!(strom.blocks[1].start, 16);
        // verlustfrei gegen den Zapfhahn selbst
        let gehalten: Vec<_> = a.objects().unwrap().blocks.iter().cloned().collect();
        assert_eq!(strom.blocks, gehalten);
    }

    #[test]
    fn zapfhahn_budget_wirft_aelteste() {
        let mut m = object_script(true, true);
        m.enable_objects(25); // 25 Frames Budget, je Block 10 Frames Spur
        let mut out = vec![0.0f32; 10 * 2];
        for _ in 0..5 {
            m.render(10, &mut out);
        }
        let blocks = m.take_object_blocks();
        assert_eq!(blocks.len(), 2, "Ring hält die letzten zwei Blöcke");
        assert_eq!(blocks[0].start, 30);
        assert_eq!(blocks[1].start, 40);
        assert_eq!(m.objects().unwrap().dropped, 3, "drei Blöcke verworfen");
    }

    // ── Ton-Kit Kiste 5: Hall-Weg pro Stimme ───────────────────────

    /// Kurzer Impuls auf dem Musik-Bus; der Mixer rendert lange über
    /// das trockene Ende hinaus, damit ein Nachklang sichtbar wird.
    fn impuls(m: &mut Mixer, hall: f32) -> Vec<f32> {
        let s = m.add_sample(Sample::mono(vec![0.5; 240]));
        m.play_at(
            s,
            VoiceCmd {
                hall,
                bus: 2,
                ..Default::default()
            },
        )
        .unwrap();
        let mut out = vec![0.0f32; 9600 * 2];
        m.render(9600, &mut out);
        out
    }

    #[test]
    fn ohne_hall_weg_laeuft_der_mixer_bitgleich_weiter() {
        let a = impuls(&mut aufbau(), 0.0);
        let b = impuls(&mut aufbau(), 0.0);
        assert_eq!(a, b, "hall = 0 ist der alte Pfad — Rahmen für Rahmen");
    }

    #[test]
    fn hall_weg_laesst_den_raum_nachklingen() {
        let trocken = impuls(&mut aufbau(), 0.0);
        let nass = impuls(&mut aufbau(), 0.5);
        // Nach dem trockenen Ende (240 Frames) darf ohne Weg nichts
        // stehen; mit Weg muss der Raum noch atmen.
        assert!(
            trocken[240 * 2..].iter().all(|&v| v == 0.0),
            "ohne Weg klingt etwas nach"
        );
        assert!(
            nass[240 * 2..].iter().any(|&v| v != 0.0),
            "der Hall-Weg liefert keinen Nachklang"
        );
        // Determinismus: zwei gleiche Läufe, eine Bitfolge.
        assert_eq!(nass, impuls(&mut aufbau(), 0.5), "Hall würfelt");
    }

    #[test]
    fn hall_weg_klemmt_und_faellt_muellig_trocken() {
        let mut m = aufbau();
        let s = m.add_sample(Sample::mono(vec![0.5; 48]));
        let hoch = m
            .play_at(
                s,
                VoiceCmd {
                    hall: 5.0,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(m.voice_cmd(hoch).unwrap().hall, 1.0);
        let muell = m
            .play_at(
                s,
                VoiceCmd {
                    hall: f32::NAN,
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(m.voice_cmd(muell).unwrap().hall, 0.0, "Müll fällt trocken");
    }
}
