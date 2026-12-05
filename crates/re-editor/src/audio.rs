//! Audio-Editor (M11 Breite, Box Q): Klang-Ereignisse und Busse als
//! Dokument, Misch- und Wiedergabe-Werkzeuge ueber die Naht
//! (ADR-0007). Der Mischkern ist `re-audio` — CPU-Referenz mit
//! deterministischen Synthese-Quellen (Sinus, Sweep, Rauschen), ohne
//! Geraet zwingt der Standard-Bau nirgends auf Audio-Systembibliotheken.
//!
//! Doppelte Adressierbarkeit: Was das Audio-Panel knopft, ist als
//! `audio.*`-Werkzeug adressierbar — Panel, Konsole und Agentin nutzen
//! denselben Weg durch die Registry. Strukturelle Editen (Bus/Ereignis
//! setzen, entfernen, Demo, Laden) laufen durch den Historien-Stapel
//! und sind undo-sicher; Mischen, Abspielen und Ticken sind Wiedergabe
//! und schreiben bewusst keinen Historien-Eintrag.
//!
//! Live-Zustand (Mixer, Stimmen, Takt) lebt NICHT im Dokument, sondern
//! in [`AudioEngine`] — das Dokument bleibt klonbar fuer Undo. Ohne
//! `device`-Feature mischt der Silent-Backend-Pfad: hoerbar ist die
//! Editor-Wiedergabe erst im Geraetebau, die Zahlen (Peak, RMS,
//! Stimmenzahl, Takt) sind immer wahr.
//!
//! Sperr-Disziplin wie in [`crate::seq`]: Dokument-Sperre immer frei,
//! ehe Engine- oder Stapel-Sperre genommen wird — die Reihenfolge
//! bildet keinen Zyklus.

use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_audio::{Handle, Mixer, MixerCfg, Sample, VoiceCmd, MASTER};
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::undo::{Command, CommandStack, SharedCommandStack};
use crate::workspace::Workspace;
use crate::{EditorState, SharedEditorState};

/// Klangquelle eines Ereignisses — alles deterministisch synthetisiert
/// (Paritaets-Doktrin: gleiche Zahlen in Test, CI und Release-Bau).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SoundForm {
    /// Sinus mit fester Frequenz.
    Sinus,
    /// Frequenzfahrt von `freq` nach `freq_ziel`.
    Sweep,
    /// Deterministisches Rauschen (LCG aus `seed`).
    Rauschen,
}

impl SoundForm {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "sinus" => Ok(Self::Sinus),
            "sweep" => Ok(Self::Sweep),
            "rauschen" => Ok(Self::Rauschen),
            other => Err(format!(
                "unbekannte Klangform '{other}' (sinus|sweep|rauschen)"
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Sinus => "sinus",
            Self::Sweep => "sweep",
            Self::Rauschen => "rauschen",
        }
    }
}

/// Ein Klang-Ereignis: Quelle, Huellkurve, Ziel-Bus.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundEvent {
    pub name: String,
    pub form: SoundForm,
    /// Startfrequenz in Hz (20..=20000).
    pub freq: f32,
    /// Endfrequenz in Hz (nur Sweep; sonst wie `freq`).
    pub freq_ziel: f32,
    /// Laenge in Sekunden (0.05..=60).
    pub dauer: f32,
    /// Lineare Verstarkung (0..=2).
    pub gain: f32,
    /// Schleife: laeuft bis zum Stop.
    pub looping: bool,
    /// Ziel-Bus ("master" oder ein Bus aus dem Dokument).
    pub bus: String,
    /// Panorama -1..=1 (nur ohne 3D-Ort).
    pub pan: f32,
    /// Saat fur Rauschen (alle Formen tragen ihn, nur Rauschen nutzt ihn).
    pub seed: u64,
}

/// Ein Mischer-Bus mit Verstarkung.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioBus {
    pub name: String,
    pub gain: f32,
}

/// Das Audio-Dokument: rein datenhaltig, klonbar fuer Undo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioDoc {
    pub buses: Vec<AudioBus>,
    pub events: Vec<SoundEvent>,
}

impl AudioDoc {
    fn find_event(&self, name: &str) -> Result<&SoundEvent, String> {
        self.events
            .iter()
            .find(|e| e.name == name)
            .ok_or_else(|| format!("Ereignis '{name}' existiert nicht"))
    }

    fn find_event_mut(&mut self, name: &str) -> Result<&mut SoundEvent, String> {
        self.events
            .iter_mut()
            .find(|e| e.name == name)
            .ok_or_else(|| format!("Ereignis '{name}' existiert nicht"))
    }

    fn bus_exists(&self, name: &str) -> bool {
        name == "master" || self.buses.iter().any(|b| b.name == name)
    }

    /// Spaetestes Ereignis-Ende in Sekunden (0 ohne Ereignisse).
    pub fn dauer(&self) -> f32 {
        self.events.iter().map(|e| e.dauer).fold(0.0, f32::max)
    }
}

/// Ergebnis eines Mischlaufs (Zahlen, keine Samples — die wandern
/// nur in die WAV-Ausgabe).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MixStats {
    pub rahmen: usize,
    pub rate: u32,
    pub dauer: f32,
    pub peak: f32,
    pub rms: f32,
}

/// Synthese-Kern: Samples eines Ereignisses, Mono, am Rand 5 ms
/// ein-/ausgeblendet (kein Klick). Gleiche Ein- und Ausgaben wie der
/// spatere Geraetepfad — die Referenz sitzt hier.
pub fn synthetisiere(e: &SoundEvent, rate: u32) -> Vec<f32> {
    let n = (e.dauer as f64 * rate as f64).round() as usize;
    let mut aus = vec![0.0f32; n];
    let ramp = ((0.005 * rate as f32) as usize).min(n / 2);
    match e.form {
        SoundForm::Sinus => {
            for (i, a) in aus.iter_mut().enumerate() {
                let t = i as f64 / rate as f64;
                *a = (std::f64::consts::TAU * e.freq as f64 * t).sin() as f32 * 0.25;
            }
        }
        SoundForm::Sweep => {
            // Phase in Zyklen, Frequenz in Zyklen/sample — linearer Zug.
            let mut phase = 0.0f64;
            let mut f = e.freq as f64 / rate as f64;
            let schritt =
                (e.freq_ziel as f64 - e.freq as f64) / (e.dauer as f64).max(1e-6) / rate as f64;
            for a in aus.iter_mut() {
                *a = (std::f64::consts::TAU * phase).sin() as f32 * 0.25;
                phase += f;
                f += schritt;
                if phase > 1.0e9 {
                    phase %= 1.0;
                }
            }
        }
        SoundForm::Rauschen => {
            let mut x = e.seed;
            for a in aus.iter_mut() {
                x = x
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let r = ((x >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0;
                *a = r * 0.12;
            }
        }
    }
    let ramp_n = ramp.max(1) as f32;
    for (i, a) in aus.iter_mut().enumerate() {
        let g = if i < ramp {
            i as f32 / ramp_n
        } else if i + ramp >= n {
            (n - i) as f32 / ramp_n
        } else {
            1.0
        };
        *a *= g;
    }
    aus
}

/// Offline-Mischung des Dokuments: frischer Mixer, jedes Ereignis als
/// Stimme, gerendert bis zum spaetesten Ende. Liefert Statistik und
/// (auf Wunsch) den Stereo-Puffer.
pub fn mischen(d: &AudioDoc, rate: u32) -> Result<(MixStats, Vec<f32>), String> {
    let dauer = d.dauer().clamp(0.0, 60.0) as f64;
    let rahmen = (dauer * rate as f64).round() as usize;
    let mut m = Mixer::new(MixerCfg {
        sample_rate: rate,
        voices: 32,
        ..Default::default()
    });
    let mut bus_idx: Vec<(String, usize)> = Vec::new();
    for b in &d.buses {
        let i = m.add_bus(&b.name);
        m.bus_mut(i).gain = b.gain;
        bus_idx.push((b.name.clone(), i));
    }
    for e in &d.events {
        let bus = bus_idx
            .iter()
            .find(|(n, _)| n == &e.bus)
            .map(|(_, i)| *i)
            .unwrap_or(MASTER);
        let s = Sample::mono(synthetisiere(e, rate)).at(rate);
        m.play(
            s,
            VoiceCmd {
                gain: e.gain,
                pan: e.pan.clamp(-1.0, 1.0),
                bus,
                looping: e.looping,
                ..Default::default()
            },
        );
    }
    // Vor dem ersten Render muss der Reduktionspfad stehen — der
    // Mixer malt sonst bewusst Stille.
    m.validate()?;
    let kanal = m.channels();
    let mut puffer = vec![0.0f32; rahmen * kanal];
    if rahmen > 0 {
        m.render(rahmen, &mut puffer);
    }
    let (mut peak, mut sum) = (0.0f32, 0.0f64);
    for &x in &puffer {
        peak = peak.max(x.abs());
        sum += (x as f64) * (x as f64);
    }
    let rms = if puffer.is_empty() {
        0.0
    } else {
        (sum / puffer.len() as f64).sqrt() as f32
    };
    Ok((
        MixStats {
            rahmen,
            rate,
            dauer: rahmen as f32 / rate as f32,
            peak,
            rms,
        },
        puffer,
    ))
}

// ── Live-Engine (nicht Teil des Dokuments) ─────────────────────────────

/// Eine laufende Stimme der Editor-Wiedergabe.
#[derive(Debug)]
pub struct LebendeStimme {
    pub ereignis: String,
    pub griff: Handle,
    /// Ende-Rahme auf dem Engine-Takt; u64::MAX = Schleife.
    pub ende: u64,
}

/// Der Live-Mischer des Editors: Stimmen, Takt, letzte Misch-Statistik.
/// Das Dokument bleibt davon unberuehrt — Wiedergabe aendert nie Historie.
pub struct AudioEngine {
    mixer: Mixer,
    stimmen: Vec<LebendeStimme>,
    takt: u64,
    rate: u32,
    letzter_mix: Option<MixStats>,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioEngine {
    pub fn new() -> Self {
        let mut mixer = Mixer::new(MixerCfg {
            sample_rate: 48_000,
            voices: 32,
            ..Default::default()
        });
        // Master-Bus allein ist gueltig; ohne validate malt der
        // Mixer bewusst Stille.
        let _ = mixer.validate();
        Self {
            mixer,
            stimmen: Vec::new(),
            takt: 0,
            rate: 48_000,
            letzter_mix: None,
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn takt(&self) -> u64 {
        self.takt
    }

    pub fn aktive(&self) -> usize {
        self.stimmen.len()
    }

    pub fn aktive_namen(&self) -> Vec<String> {
        self.stimmen.iter().map(|s| s.ereignis.clone()).collect()
    }

    pub fn letzter_mix(&self) -> Option<MixStats> {
        self.letzter_mix
    }

    pub fn setz_letzten_mix(&mut self, s: MixStats) {
        self.letzter_mix = Some(s);
    }

    /// Ein Ereignis live anwerfen (Synthese wie im Offline-Mix).
    pub fn spielen(&mut self, e: &SoundEvent) -> u32 {
        let s = Sample::mono(synthetisiere(e, self.rate)).at(self.rate);
        let h = self.mixer.play(
            s,
            VoiceCmd {
                gain: e.gain,
                pan: e.pan.clamp(-1.0, 1.0),
                looping: e.looping,
                ..Default::default()
            },
        );
        let ende = if e.looping {
            u64::MAX
        } else {
            self.takt + (e.dauer as f64 * self.rate as f64).round() as u64
        };
        self.stimmen.push(LebendeStimme {
            ereignis: e.name.clone(),
            griff: h,
            ende,
        });
        h.0
    }

    /// Stimmen stoppen (alle oder nach Name); liefert die Zahl.
    pub fn stoppen(&mut self, name: Option<&str>) -> usize {
        let stimmen = std::mem::take(&mut self.stimmen);
        let mut anzahl = 0;
        let mut behalten = Vec::with_capacity(stimmen.len());
        for s in stimmen {
            if name.is_none_or(|n| s.ereignis == n) {
                self.mixer.stop(s.griff);
                anzahl += 1;
            } else {
                behalten.push(s);
            }
        }
        self.stimmen = behalten;
        anzahl
    }

    /// Virtuelle Uhr vorlaufen lassen: rendert in den Silent-Senker und
    /// laeuft fertige Stimmen ab. Die Zahlen sind die Wahrheit der
    /// Wiedergabe, hoerbar wird sie nur im Geraetebau.
    pub fn tick(&mut self, sekunden: f32) -> usize {
        let rahmen = (sekunden as f64 * self.rate as f64).round() as usize;
        if rahmen > 0 {
            let kanal = self.mixer.channels();
            let mut senker = vec![0.0f32; rahmen * kanal];
            self.mixer.render(rahmen, &mut senker);
            self.takt += rahmen as u64;
            let bis = self.takt;
            self.stimmen.retain(|s| s.ende > bis);
        }
        self.stimmen.len()
    }
}

/// Shared-Handles fuer Panel und Werkzeuge.
pub type SharedAudioDoc = Arc<Mutex<AudioDoc>>;
pub type SharedAudioEngine = Arc<Mutex<AudioEngine>>;

fn lock_doc(d: &SharedAudioDoc) -> Result<MutexGuard<'_, AudioDoc>, String> {
    d.lock().map_err(|_| "Audio-Sperre vergiftet".to_string())
}

fn lock_engine(e: &SharedAudioEngine) -> Result<MutexGuard<'_, AudioEngine>, String> {
    e.lock()
        .map_err(|_| "Audio-Engine-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

// ── Undo-Befehle ───────────────────────────────────────────────────────

/// Dokument von `vorher` auf `nachher` setzen (und zurueck).
pub struct AudioEditCommand {
    doc: SharedAudioDoc,
    vorher: Box<AudioDoc>,
    nachher: Box<AudioDoc>,
    beschreibung: String,
}

impl Command<EditorState> for AudioEditCommand {
    fn apply(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_doc(&self.doc)? = (*self.nachher).clone();
        Ok(())
    }
    fn undo(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_doc(&self.doc)? = (*self.vorher).clone();
        Ok(())
    }
    fn description(&self) -> &str {
        &self.beschreibung
    }
}

// ── Plugin und Werkzeuge ───────────────────────────────────────────────

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn audio_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-audio-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "audio.".into(),
        summary: "Audio-Editor: Klang-Ereignisse, Busse, Offline-Mix, \
                  Live-Wiedergabe (deterministische Synthese)"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `audio.*`-Werkzeuge und das
/// Audio-Panel ueber die Naht.
pub struct AudioPlugin {
    desc: PluginDescriptor,
    doc: SharedAudioDoc,
    engine: SharedAudioEngine,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
}

impl AudioPlugin {
    pub fn new(
        doc: SharedAudioDoc,
        engine: SharedAudioEngine,
        workspace: Arc<Workspace>,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: audio_descriptor(),
            doc,
            engine,
            workspace,
            state,
            stack,
        }
    }
}

impl EnginePlugin for AudioPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_audio_tools(
            &mut seam,
            self.doc.clone(),
            self.engine.clone(),
            self.workspace.clone(),
            self.state.clone(),
            self.stack.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "audio".into(),
                title: "Audio".into(),
                capabilities: vec!["audio.get".into(), "audio.demo".into(), "audio.mix".into()],
                default_visible: true,
            },
        )
    }
}

/// Befehl ausfuehren und in die Historie eintragen.
fn execute(
    stack: &SharedCommandStack<EditorState>,
    state: &SharedEditorState,
    cmd: impl Command<EditorState> + 'static,
) -> Result<(), String> {
    let mut k = lock_stack(stack)?;
    let mut st = crate::lock(state)?;
    k.execute(Box::new(cmd), &mut st)
}

/// Strukturelles Edit: Vorher-Stand klonen, Aenderung auf dem
/// Nachbau anwenden, beide Stände als Historien-Befehl ausfuehren.
/// Die Dokument-Sperre ist laengst frei, ehe Stapel und Ziel taken.
fn edit(
    doc: &SharedAudioDoc,
    state: &SharedEditorState,
    stack: &SharedCommandStack<EditorState>,
    beschreibung: &str,
    was: impl FnOnce(&mut AudioDoc) -> Result<Value, String>,
) -> Result<Value, String> {
    let vorher = lock_doc(doc)?.clone();
    let mut nachher = vorher.clone();
    let ergebnis = was(&mut nachher)?;
    execute(
        stack,
        state,
        AudioEditCommand {
            doc: doc.clone(),
            vorher: Box::new(vorher),
            nachher: Box::new(nachher),
            beschreibung: beschreibung.into(),
        },
    )?;
    Ok(ergebnis)
}

/// Demo-Dokument fuer Panel-Knopf und Tests.
fn demo_doc() -> AudioDoc {
    AudioDoc {
        buses: vec![AudioBus {
            name: "sfx".into(),
            gain: 1.0,
        }],
        events: vec![
            SoundEvent {
                name: "tick".into(),
                form: SoundForm::Sinus,
                freq: 880.0,
                freq_ziel: 880.0,
                dauer: 0.15,
                gain: 1.0,
                looping: false,
                bus: "master".into(),
                pan: 0.0,
                seed: 1,
            },
            SoundEvent {
                name: "horn".into(),
                form: SoundForm::Sweep,
                freq: 220.0,
                freq_ziel: 660.0,
                dauer: 0.8,
                gain: 0.8,
                looping: false,
                bus: "sfx".into(),
                pan: 0.0,
                seed: 2,
            },
            SoundEvent {
                name: "wind".into(),
                form: SoundForm::Rauschen,
                freq: 100.0,
                freq_ziel: 100.0,
                dauer: 1.5,
                gain: 0.5,
                looping: true,
                bus: "sfx".into(),
                pan: 0.0,
                seed: 42,
            },
        ],
    }
}

/// Zahlenwert aus args mit Klemmbereich (Standard, wenn fehlt).
fn geklemmt(args: &Value, feld: &str, standard: f32, lo: f32, hi: f32) -> f32 {
    args.get(feld)
        .and_then(|v| v.as_f64())
        .map(|v| (v as f32).clamp(lo, hi))
        .unwrap_or(standard)
}

/// Haengt die Audio-Werkzeuge an die Naht.
#[allow(clippy::too_many_arguments)]
pub fn register_audio_tools(
    seam: &mut Seam,
    doc: SharedAudioDoc,
    engine: SharedAudioEngine,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
) {
    {
        let (d, e) = (doc.clone(), engine.clone());
        seam.register(
            ToolSpec::simple("audio.get", "Busse, Ereignisse, Live-Stimmen und letzte Mix-Statistik"),
            move |_| {
                let summary = {
                    let doc = lock_doc(&d)?;
                    json!({
                        "busse": doc.buses.iter().map(|b| json!({"name": b.name, "gain": b.gain})).collect::<Vec<_>>(),
                        "ereignisse": doc.events.iter().map(|ev| json!({
                            "name": ev.name, "art": ev.form.as_str(), "dauer": ev.dauer,
                            "gain": ev.gain, "bus": ev.bus, "looping": ev.looping,
                        })).collect::<Vec<_>>(),
                        "dauer": doc.dauer(),
                    })
                };
                let eng = lock_engine(&e)?;
                Ok(json!({
                    "busse": summary["busse"],
                    "ereignisse": summary["ereignisse"],
                    "dauer": summary["dauer"],
                    "stimmen": eng.aktive(),
                    "laufende": eng.aktive_namen(),
                    "takt": eng.takt(),
                    "letzter_mix": eng.letzter_mix().map(|m| json!({
                        "dauer": m.dauer, "peak": m.peak, "rms": m.rms,
                    })),
                }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "audio.bus.add",
                "Bus anlegen: 'name', 'gain' (0..=4, Standard 1)",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "gain": { "typ": "number" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                if name.is_empty() || name == "master" {
                    return Err("Bus-Name leer oder reserviert ('master')".into());
                }
                let gain = geklemmt(&args, "gain", 1.0, 0.0, 4.0);
                edit(&d, &st, &k, &format!("Bus '{name}' anlegen"), move |doc| {
                    if doc.buses.iter().any(|b| b.name == name) {
                        return Err(format!("Bus '{name}' existiert schon"));
                    }
                    doc.buses.push(AudioBus {
                        name: name.clone(),
                        gain,
                    });
                    Ok(json!({ "bus": name, "gain": gain }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "audio.bus.gain.set",
                "Bus-Verstarkung setzen: 'name', 'gain' (0..=4)",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "gain": { "typ": "number" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let gain = args
                    .get("gain")
                    .and_then(|v| v.as_f64())
                    .filter(|v| v.is_finite())
                    .ok_or("Parameter 'gain' fehlt")? as f32;
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Bus '{name}' Verstarkung"),
                    move |doc| {
                        let b = doc
                            .buses
                            .iter_mut()
                            .find(|b| b.name == name)
                            .ok_or_else(|| format!("Bus '{name}' existiert nicht"))?;
                        b.gain = gain.clamp(0.0, 4.0);
                        Ok(json!({ "bus": name, "gain": b.gain }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "audio.event.add",
                "Ereignis anlegen: 'name', 'art' (sinus|sweep|rauschen), 'freq', 'freq_ziel', 'dauer', 'gain', 'looping', 'bus', 'pan', 'seed'",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "art": { "typ": "string" },
                    "freq": { "typ": "number" },
                    "freq_ziel": { "typ": "number" },
                    "dauer": { "typ": "number" },
                    "gain": { "typ": "number" },
                    "looping": { "typ": "boolean" },
                    "bus": { "typ": "string" },
                    "pan": { "typ": "number" },
                    "seed": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                if name.is_empty() {
                    return Err("Ereignis-Name leer".into());
                }
                let art = args
                    .get("art")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'art' fehlt")?;
                let form = SoundForm::parse(art)?;
                let freq = geklemmt(&args, "freq", 440.0, 20.0, 20_000.0);
                let freq_ziel = geklemmt(&args, "freq_ziel", freq, 20.0, 20_000.0);
                let dauer = geklemmt(&args, "dauer", 0.5, 0.05, 60.0);
                let gain = geklemmt(&args, "gain", 1.0, 0.0, 2.0);
                let looping = args.get("looping").and_then(|v| v.as_bool()).unwrap_or(false);
                let bus = args
                    .get("bus")
                    .and_then(|v| v.as_str())
                    .unwrap_or("master")
                    .to_string();
                let pan = geklemmt(&args, "pan", 0.0, -1.0, 1.0);
                let seed = args.get("seed").and_then(|v| v.as_u64()).unwrap_or(1);
                edit(&d, &st, &k, &format!("Ereignis '{name}' anlegen"), move |doc| {
                    if !doc.bus_exists(&bus) {
                        return Err(format!("Bus '{bus}' existiert nicht"));
                    }
                    if doc.events.iter().any(|ev| ev.name == name) {
                        return Err(format!("Ereignis '{name}' existiert schon"));
                    }
                    doc.events.push(SoundEvent {
                        name: name.clone(),
                        form,
                        freq,
                        freq_ziel,
                        dauer,
                        gain,
                        looping,
                        bus,
                        pan,
                        seed,
                    });
                    Ok(json!({ "ereignis": name, "art": form.as_str(), "dauer": dauer }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "audio.event.set",
                "Ereignis-Felder andern: 'name' plus beliebige von 'freq', 'freq_ziel', 'dauer', 'gain', 'looping', 'bus', 'pan', 'seed'",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "freq": { "typ": "number" },
                    "freq_ziel": { "typ": "number" },
                    "dauer": { "typ": "number" },
                    "gain": { "typ": "number" },
                    "looping": { "typ": "boolean" },
                    "bus": { "typ": "string" },
                    "pan": { "typ": "number" },
                    "seed": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let bus = args.get("bus").and_then(|v| v.as_str()).map(String::from);
                if let Some(b) = &bus {
                    if !lock_doc(&d)?.bus_exists(b) {
                        return Err(format!("Bus '{b}' existiert nicht"));
                    }
                }
                edit(&d, &st, &k, &format!("Ereignis '{name}' andern"), move |doc| {
                    let ev = doc.find_event_mut(&name)?;
                    if let Some(v) = args.get("freq").and_then(|v| v.as_f64()) {
                        ev.freq = (v as f32).clamp(20.0, 20_000.0);
                    }
                    if let Some(v) = args.get("freq_ziel").and_then(|v| v.as_f64()) {
                        ev.freq_ziel = (v as f32).clamp(20.0, 20_000.0);
                    }
                    if let Some(v) = args.get("dauer").and_then(|v| v.as_f64()) {
                        ev.dauer = (v as f32).clamp(0.05, 60.0);
                    }
                    if let Some(v) = args.get("gain").and_then(|v| v.as_f64()) {
                        ev.gain = (v as f32).clamp(0.0, 2.0);
                    }
                    if let Some(v) = args.get("looping").and_then(|v| v.as_bool()) {
                        ev.looping = v;
                    }
                    if let Some(b) = &bus {
                        ev.bus = b.clone();
                    }
                    if let Some(v) = args.get("pan").and_then(|v| v.as_f64()) {
                        ev.pan = (v as f32).clamp(-1.0, 1.0);
                    }
                    if let Some(v) = args.get("seed").and_then(|v| v.as_u64()) {
                        ev.seed = v;
                    }
                    Ok(json!({ "ereignis": name, "akzeptiert": true }))
                })
            },
        );
    }
    {
        let (d, st, k, e) = (doc.clone(), state.clone(), stack.clone(), engine.clone());
        seam.register(
            ToolSpec::new(
                "audio.event.remove",
                "Ereignis entfernen (laeuftige Stimme wird gestoppt)",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let innen = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Ereignis '{name}' entfernen"),
                    move |doc| {
                        let i = doc
                            .events
                            .iter()
                            .position(|ev| ev.name == innen)
                            .ok_or_else(|| format!("Ereignis '{innen}' existiert nicht"))?;
                        doc.events.remove(i);
                        Ok(json!({ "entfernt": innen }))
                    },
                )?;
                let anzahl = lock_engine(&e)?.stoppen(Some(&name));
                Ok(json!({ "entfernt": name, "gestoppte_stimmen": anzahl }))
            },
        );
    }
    {
        let (d, e) = (doc.clone(), engine.clone());
        seam.register(
            ToolSpec::simple(
                "audio.mix",
                "Dokument offline durchmischen (Peak, RMS, Dauer) — Wiedergabe, kein Historien-Eintrag",
            ),
            move |_| {
                let doc = lock_doc(&d)?.clone();
                let rate = lock_engine(&e)?.rate();
                let (stats, _) = mischen(&doc, rate)?;
                lock_engine(&e)?.setz_letzten_mix(stats);
                Ok(json!({
                    "dauer": stats.dauer, "peak": stats.peak, "rms": stats.rms,
                    "rahmen": stats.rahmen, "rate": stats.rate,
                }))
            },
        );
    }
    {
        let (d, e, ws) = (doc.clone(), engine.clone(), workspace.clone());
        seam.register(
            ToolSpec::new(
                "audio.wav",
                "Mischung als WAV in den Workspace schreiben: 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let doc = lock_doc(&d)?.clone();
                let rate = lock_engine(&e)?.rate();
                let (stats, puffer) = mischen(&doc, rate)?;
                let kanal = if puffer.is_empty() { 1 } else { 2 };
                let sample = if kanal == 2 {
                    Sample::stereo(puffer)
                } else {
                    Sample::mono(puffer)
                };
                let mut bytes = Vec::new();
                re_audio::wav::encode(&sample.at(rate), &mut bytes)
                    .map_err(|err| format!("wav: {err}"))?;
                std::fs::write(&pfad, bytes).map_err(|err| format!("schreiben: {err}"))?;
                Ok(json!({ "ok": true, "pfad": raw, "dauer": stats.dauer, "peak": stats.peak }))
            },
        );
    }
    {
        let (d, e) = (doc.clone(), engine.clone());
        seam.register(
            ToolSpec::new(
                "audio.play",
                "Ereignis live anwerfen: 'name' (Editor-Takt, ohne Geraet stumm, Zahlen wahr)",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?;
                let ereignis = lock_doc(&d)?.find_event(name)?.clone();
                let griff = lock_engine(&e)?.spielen(&ereignis);
                Ok(json!({ "gestartet": name, "stimme": griff, "dauer": ereignis.dauer }))
            },
        );
    }
    {
        let e = engine.clone();
        seam.register(
            ToolSpec::new(
                "audio.stop",
                "Stimmen stoppen: 'name' oder alle (ohne 'name')",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args.get("name").and_then(|v| v.as_str());
                let anzahl = lock_engine(&e)?.stoppen(name);
                Ok(json!({ "gestoppt": anzahl }))
            },
        );
    }
    {
        let e = engine.clone();
        seam.register(
            ToolSpec::new(
                "audio.tick",
                "Editor-Uhr vorlaufen lassen: 'sekunden' (0.005..=10) — liefert aktive Stimmen und Takt",
                json!({ "typ": "object", "felder": { "sekunden": { "typ": "number" } } }),
            ),
            move |args| {
                let sek = args
                    .get("sekunden")
                    .and_then(|v| v.as_f64())
                    .filter(|v| v.is_finite())
                    .ok_or("Parameter 'sekunden' fehlt")? as f32;
                let sek = sek.clamp(0.005, 10.0);
                let mut eng = lock_engine(&e)?;
                let aktive = eng.tick(sek);
                Ok(json!({ "aktive": aktive, "takt": eng.takt() }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple("audio.demo", "Beispiel-Dokument einsetzen (Demo-Knopf)"),
            move |_| {
                let neuer = demo_doc();
                let anzahl = neuer.events.len();
                edit(&d, &st, &k, "Demo-Dokument einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({ "ereignisse": anzahl, "busse": 1 }))
            },
        );
    }
    {
        let d = doc.clone();
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "audio.save",
                "Audio-Dokument als JSON in den Workspace schreiben: 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = serde_json::to_string_pretty(&*lock_doc(&d)?)
                    .map_err(|err| format!("serialisieren: {err}"))?;
                std::fs::write(&pfad, text).map_err(|err| format!("schreiben: {err}"))?;
                Ok(json!({ "ok": true, "pfad": raw }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "audio.load",
                "Audio-Dokument aus dem Workspace laden (ersetzt den Stand, undo-sicher): 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|err| format!("lesen: {err}"))?;
                let neuer: AudioDoc =
                    serde_json::from_str(&text).map_err(|err| format!("parsen: {err}"))?;
                let (busse, ereignisse) = (neuer.buses.len(), neuer.events.len());
                edit(&d, &st, &k, "Audio-Dokument laden", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({ "busse": busse, "ereignisse": ereignisse }))
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    fn anzahl(ctx: &EditorContext) -> usize {
        ctx.call("audio.get", json!({})).unwrap()["ereignisse"]
            .as_array()
            .unwrap()
            .len()
    }

    #[test]
    fn audio_werkzeuge_sind_alle_da_und_audit_gruen() {
        let ctx = ctx();
        for name in [
            "audio.get",
            "audio.bus.add",
            "audio.bus.gain.set",
            "audio.event.add",
            "audio.event.set",
            "audio.event.remove",
            "audio.mix",
            "audio.wav",
            "audio.play",
            "audio.stop",
            "audio.tick",
            "audio.demo",
            "audio.save",
            "audio.load",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("audio")));
    }

    #[test]
    fn demo_und_mix_liefern_ehrliche_zahlen() {
        let ctx = ctx();
        let out = ctx.call("audio.demo", json!({})).unwrap();
        assert_eq!(out["ereignisse"], json!(3));
        assert_eq!(out["busse"], json!(1));
        let mix = ctx.call("audio.mix", json!({})).unwrap();
        assert!((mix["dauer"].as_f64().unwrap() - 1.5).abs() < 1e-6, "{mix}");
        assert!(mix["peak"].as_f64().unwrap() > 0.05, "Peak zu leise: {mix}");
        assert!(mix["rms"].as_f64().unwrap() > 0.0, "RMS null: {mix}");
        // Determinismus: zweiter Mischlauf meldet dieselben Zahlen.
        let mix2 = ctx.call("audio.mix", json!({})).unwrap();
        assert_eq!(mix["peak"], mix2["peak"]);
        assert_eq!(mix["rms"], mix2["rms"]);
        assert_eq!(mix["rahmen"], mix2["rahmen"]);
        // audio.get zeigt den letzten Mix dem Panel.
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert_eq!(get["letzter_mix"]["peak"], mix["peak"]);
    }

    #[test]
    fn ereignis_validierung_wehrt_fehler_ab_ohne_historie() {
        let ctx = ctx();
        // Unbekannter Bus, doppelte Namen, kaputte Klangform.
        assert!(ctx
            .call(
                "audio.event.add",
                json!({ "name": "x", "art": "sinus", "bus": "geist" })
            )
            .is_err());
        ctx.call("audio.event.add", json!({ "name": "x", "art": "sinus" }))
            .unwrap();
        assert!(ctx
            .call("audio.event.add", json!({ "name": "x", "art": "sinus" }))
            .is_err());
        assert!(ctx
            .call("audio.event.add", json!({ "name": "y", "art": "saege" }))
            .is_err());
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(1), "nur der erfolgreiche Add");
    }

    #[test]
    fn editen_sind_undo_sicher() {
        let ctx = ctx();
        ctx.call("audio.demo", json!({})).unwrap();
        assert_eq!(anzahl(&ctx), 3);
        ctx.call(
            "audio.event.add",
            json!({ "name": "ping", "art": "sinus", "freq": 1234.0, "dauer": 0.2 }),
        )
        .unwrap();
        assert_eq!(anzahl(&ctx), 4);
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(anzahl(&ctx), 3);
        ctx.call("editor.redo", json!({})).unwrap();
        assert_eq!(anzahl(&ctx), 4);
        // Bus-Verstarkung: undo bringt den alten Wert (1.0) zurueck.
        ctx.call("audio.bus.add", json!({ "name": "mus", "gain": 1.0 }))
            .unwrap();
        ctx.call("audio.bus.gain.set", json!({ "name": "mus", "gain": 0.4 }))
            .unwrap();
        ctx.call("editor.undo", json!({})).unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        let mus = get["busse"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["name"] == json!("mus"))
            .expect("mus-Bus da");
        assert!((mus["gain"].as_f64().unwrap() - 1.0).abs() < 1e-6, "{get}");
    }

    #[test]
    fn wiedergabe_verlaeuft_auf_der_virtuellen_uhr() {
        let ctx = ctx();
        ctx.call("audio.demo", json!({})).unwrap();
        // Tick (0.15 s) startet und verlaeuft nach 0.2 s Takt.
        let out = ctx.call("audio.play", json!({ "name": "tick" })).unwrap();
        assert_eq!(out["gestartet"], json!("tick"));
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert_eq!(get["stimmen"], json!(1));
        let out = ctx.call("audio.tick", json!({ "sekunden": 0.2 })).unwrap();
        assert_eq!(out["aktive"], json!(0), "{out}");
        // Schleife laeuft weiter, Stoppen raeumt auf.
        ctx.call("audio.play", json!({ "name": "wind" })).unwrap();
        let out = ctx.call("audio.tick", json!({ "sekunden": 5.0 })).unwrap();
        assert_eq!(out["aktive"], json!(1), "{out}");
        let out = ctx.call("audio.stop", json!({})).unwrap();
        assert_eq!(out["gestoppt"], json!(1));
        // Wiedergabe schrieb nie Historie (nur der Demo-Edit zaehlt).
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(1), "{hist}");
    }

    #[test]
    fn entfernen_stoppt_die_live_stimme() {
        let ctx = ctx();
        ctx.call("audio.demo", json!({})).unwrap();
        ctx.call("audio.play", json!({ "name": "wind" })).unwrap();
        let out = ctx
            .call("audio.event.remove", json!({ "name": "wind" }))
            .unwrap();
        assert_eq!(out["gestoppte_stimmen"], json!(1));
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert_eq!(get["stimmen"], json!(0));
    }

    #[test]
    fn speichern_und_laden_ist_verlustfrei() {
        let ctx = ctx();
        ctx.call("audio.demo", json!({})).unwrap();
        // Relative Bahn — der Workspace-Sandbox haelt die Datei.
        let name = format!("audio-test-{}.json", std::process::id());
        ctx.call("audio.save", json!({ "path": &name })).unwrap();
        // Stand veraendern, dann laden — Zahl und Bus-Ergebnis zurueck.
        ctx.call("audio.event.remove", json!({ "name": "tick" }))
            .unwrap();
        assert_eq!(anzahl(&ctx), 2);
        let out = ctx.call("audio.load", json!({ "path": &name })).unwrap();
        assert_eq!(out["ereignisse"], json!(3));
        assert_eq!(out["busse"], json!(1));
        let pfad = ctx.workspace.resolve(&name).unwrap();
        let _ = std::fs::remove_file(&pfad);
    }
}
