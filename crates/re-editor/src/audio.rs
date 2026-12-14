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
use re_audio::{Handle, Mixer, MixerCfg, OwnedEngine, Sample, VoiceCmd, VoiceFeed, MASTER};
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

/// Eine lebende Strom-Stimme (M11 Stimmen-Kasten): geliefertes PCM,
/// das taktweise in den Mixer-Ring gepumpt wird — dieselbe Schiene wie
/// die M8-KI-Stimmen. Kein Historieneintrag, reine Wiedergabe.
pub struct StromStimme {
    pub name: String,
    feed: VoiceFeed,
    engine: OwnedEngine,
}

/// Der Live-Mischer des Editors: Stimmen, Takt, letzte Misch-Statistik.
/// Das Dokument bleibt davon unberuehrt — Wiedergabe aendert nie Historie.
pub struct AudioEngine {
    /// Der Mischer hinter `Arc<Mutex<..>>`, damit ein offenes
    /// Ausgabegerät (Feature `sound`) denselben Mix antasten kann,
    /// den die Tore stellen — Maus, Agentin und Lautsprecher hoeren
    /// eine Wahrheit.
    mixer: Arc<Mutex<Mixer>>,
    stimmen: Vec<LebendeStimme>,
    /// Stimmen aus geliefertem PCM (voice.say und Geschwister).
    stroeme: Vec<StromStimme>,
    takt: u64,
    rate: u32,
    letzter_mix: Option<MixStats>,
    /// `true`, waehrend der Lautsprecherpfad offen ist (siehe
    /// `hoer_status`). Das Geraet selbst lebt auf einem eigenen
    /// Tonfaden: cpals Strom ist bewusst nicht `Send` — so bleiben
    /// Engine und samtliche Werkzeug-Handler `Send`.
    hoeren: bool,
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
            mixer: Arc::new(Mutex::new(mixer)),
            stimmen: Vec::new(),
            stroeme: Vec::new(),
            takt: 0,
            rate: 48_000,
            letzter_mix: None,
            hoeren: false,
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn takt(&self) -> u64 {
        self.takt
    }

    pub fn aktive(&self) -> usize {
        self.stimmen.len() + self.stroeme.len()
    }

    pub fn aktive_namen(&self) -> Vec<String> {
        self.stimmen
            .iter()
            .map(|s| s.ereignis.clone())
            .chain(self.stroeme.iter().map(|s| s.name.clone()))
            .collect()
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
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let h = mixer.play(
            s,
            VoiceCmd {
                gain: e.gain,
                pan: e.pan.clamp(-1.0, 1.0),
                looping: e.looping,
                ..Default::default()
            },
        );
        drop(mixer);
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

    /// Kiste 3: WAV-Datei als Sample-Zelle in den Mixer legen.
    /// `spielen` wirft sie gleich an (2D, Master-Bus, keine Schleife).
    /// Meldet (Zelle, Rahmen, Rate, Stimme).
    pub fn sample_import(
        &mut self,
        name: &str,
        bytes: &[u8],
        spielen: bool,
    ) -> Result<(usize, usize, u32, Option<u32>), String> {
        let (s, rate) = re_audio::wav::decode(bytes)?;
        let ramen = s.frames();
        let mut mischer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let zelle = mischer.add_sample(s);
        let mut griff = None;
        if spielen {
            if let Some(h) = mischer.play_at(zelle, VoiceCmd::default()) {
                let ende = self
                    .takt
                    .saturating_add((ramen as f64 / rate.max(1) as f64).ceil() as u64);
                self.stimmen.push(LebendeStimme {
                    ereignis: format!("sample:{name}"),
                    griff: h,
                    ende,
                });
                griff = Some(h.0);
            }
        }
        Ok((zelle, ramen, rate, griff))
    }

    /// Stimmen stoppen (alle oder nach Name); liefert die Zahl.
    pub fn stoppen(&mut self, name: Option<&str>) -> usize {
        let mut mischer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let stimmen = std::mem::take(&mut self.stimmen);
        let mut anzahl = 0;
        let mut behalten = Vec::with_capacity(stimmen.len());
        for s in stimmen {
            if name.is_none_or(|n| s.ereignis == n) {
                mischer.stop(s.griff);
                anzahl += 1;
            } else {
                behalten.push(s);
            }
        }
        self.stimmen = behalten;
        let stroeme = std::mem::take(&mut self.stroeme);
        let mut behaltene = Vec::with_capacity(stroeme.len());
        for s in stroeme {
            if name.is_none_or(|n| s.name == n) {
                mischer.stop(s.feed.handle);
                anzahl += 1;
            } else {
                behaltene.push(s);
            }
        }
        self.stroeme = behaltene;
        anzahl
    }

    /// Ausgabegeraet oeffnen: von nun klingt der Mixer wirklich.
    /// Der Hardware-Callback zehrt am selben Mischer, den die Tore
    /// fuuettern — auf dem Tonfaden, der das Geraet besitzt (cpals
    /// Strom verlaesst diesen Faden nie). Ohne Feature `sound`, ohne
    /// Geraet oder bei Streit: lesbare Absage, die Taktspur bleibt
    /// stumm und unverletzt. Am besten beim Boot aufrufen: eine
    /// Satzraten-Angleichung stopft laufende Stimmen.
    #[cfg(feature = "sound")]
    pub fn geraet_an(&mut self) -> Result<String, String> {
        use re_audio::backend::device::Device;
        if self.hoeren {
            return Ok("Gerät already offen".to_string());
        }
        let rate = self.rate;
        let ziel = Device::default_rate();
        if ziel > 0 && rate != ziel {
            // Satzraten-Streit: das Geraet hat Vorrang. Erst Stimmen
            // abziehen (ihre Enden stehen in Rahmen der alten Uhr),
            // dann Mischer und Takt umstellen.
            self.stoppen(None);
            {
                let mut m = self
                    .mixer
                    .lock()
                    .map_err(|_| "Mischer-Sperre vergiftet".to_string())?;
                m.cfg.sample_rate = ziel;
                m.validate()
                    .map_err(|e| format!("Mischer nach Satzrate: {e}"))?;
            }
            self.rate = ziel;
            self.takt = 0;
        }
        let info = tono::an(self.mixer.clone())?;
        self.hoeren = true;
        Ok(if rate != self.rate {
            format!("{info}, stumm war: {rate} Hz")
        } else {
            info
        })
    }

    /// Geraet schließen: zurueck in die Stille (Pi/CI-Beweispfad).
    #[cfg(feature = "sound")]
    pub fn geraet_aus(&mut self) -> Result<String, String> {
        if !self.hoeren {
            return Ok("kein Gerät offen".to_string());
        }
        let info = tono::aus()?;
        self.hoeren = false;
        Ok(info)
    }

    /// Hoerstatus: `"geraet"` wenn der Lautsprecher laeuft, sonst
    /// `"stumm"` — damit Panels und Agentin die Wahrheit sehen.
    pub fn hoer_status(&self) -> &'static str {
        if self.hoeren {
            "geraet"
        } else {
            "stumm"
        }
    }

    /// Geliefertes Mono-PCM als Strom-Stimme anwerfen (voice.say und
    /// Geschwister). `false`, wenn der Mixer die Stimme nicht annehmen
    /// kann — ehrliche Absage statt verlorener Frames.
    pub fn sprich(
        &mut self,
        pcm: Vec<f32>,
        rate: u32,
        name: &str,
        gain: f32,
        pan: f32,
        tempo: f32,
    ) -> bool {
        let engine = OwnedEngine::new(pcm, rate, 512);
        let befehl = VoiceCmd {
            gain,
            pan,
            speed: tempo,
            bus: MASTER,
            ..Default::default()
        };
        let mut mischer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        match VoiceFeed::start(&mut mischer, &engine, befehl) {
            Some(feed) => {
                self.stroeme.push(StromStimme {
                    name: name.to_string(),
                    feed,
                    engine,
                });
                true
            }
            None => false,
        }
    }

    /// Virtuelle Uhr vorlaufen lassen: rendert in den Silent-Senker und
    /// laeuft fertige Stimmen ab. Die Zahlen sind die Wahrheit der
    /// Wiedergabe, hoerbar wird sie nur im Geraetebau.
    pub fn tick(&mut self, sekunden: f32) -> usize {
        let rahmen = (sekunden as f64 * self.rate as f64).round() as usize;
        if rahmen > 0 {
            // Am offenen Geraet zehrt der Hardware-Callback den Mixer —
            // hier wird nur nachgeliefert, nie selbst gerendert (der
            // Schrank waere sonst doppelt gemolkener Ton).
            let am_geraet = self.hoeren;
            if am_geraet {
                if !self.stroeme.is_empty() {
                    let mut mischer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
                    for _ in 0..(rahmen / 4096 + 1) {
                        if self.stroeme.is_empty() {
                            break;
                        }
                        self.stroeme
                            .retain_mut(|s| s.feed.pump(&mut mischer, &mut s.engine));
                    }
                }
            } else {
                let mut mischer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
                let kanal = mischer.channels();
                let mut senker = vec![0.0f32; rahmen * kanal];
                if self.stroeme.is_empty() {
                    mischer.render(rahmen, &mut senker);
                } else {
                    // Strom-Stimmen: pumpt in Bloegen von hoechstens 4096
                    // Rahmen und rendert dann — mehr fasst der Ring nicht,
                    // der Erzeuger darf dem Hoerer nicht davonlaufen.
                    let mut gegessen = 0usize;
                    while gegessen < rahmen {
                        let block = (rahmen - gegessen).min(4096);
                        for _ in 0..(block / 512 + 1) {
                            if self.stroeme.is_empty() {
                                break;
                            }
                            self.stroeme
                                .retain_mut(|s| s.feed.pump(&mut mischer, &mut s.engine));
                        }
                        let bis = (gegessen + block) * kanal;
                        mischer.render(block, &mut senker[gegessen * kanal..bis]);
                        gegessen += block;
                    }
                }
            }
            self.takt += rahmen as u64;
            let bis = self.takt;
            self.stimmen.retain(|s| s.ende > bis);
        }
        self.stimmen.len() + self.stroeme.len()
    }
}

/// Tonfaden (nur mit Feature `sound`): der einzige Besitzer des
/// Ausgabegeraets. cpals Strom ist bewusst nicht `Send` — statt die
/// Engine (und damit jede Werkzeug-Tuer) anzustecken, lebt das Geraet
/// auf diesem einen Faden, der Befehle per Kanal empfängt und den
/// Mixer ueber dasselbe `Arc<Mutex<..>>` zapft, das die Tore fuetten.
#[cfg(feature = "sound")]
mod tono {
    use re_audio::backend::device::Device;
    use re_audio::mixer::Mixer;
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

    type Gemischt = Arc<Mutex<Mixer>>;

    enum Befehl {
        An {
            mischer: Gemischt,
            antwort: Sender<Result<String, String>>,
        },
        Aus {
            antwort: Sender<String>,
        },
    }

    struct Tono {
        sender: Sender<Befehl>,
    }

    static TONO: OnceLock<Mutex<Tono>> = OnceLock::new();

    fn faden() -> MutexGuard<'static, Tono> {
        TONO.get_or_init(|| Mutex::new(Tono::start()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    impl Tono {
        fn start() -> Self {
            let (tx, rx) = channel::<Befehl>();
            std::thread::Builder::new()
                .name("re-ton".into())
                .spawn(move || {
                    let mut geraet: Option<Device> = None;
                    for befehl in rx {
                        match befehl {
                            Befehl::An { mischer, antwort } => {
                                let ausgang = match Device::open_shared(mischer) {
                                    Ok(g) => {
                                        let info = format!("Gerät offen: {} Hz", g.rate());
                                        geraet = Some(g);
                                        Ok(info)
                                    }
                                    Err(e) => {
                                        geraet = None;
                                        Err(e)
                                    }
                                };
                                let _ = antwort.send(ausgang);
                            }
                            Befehl::Aus { antwort } => {
                                let info = match geraet.take() {
                                    Some(g) => {
                                        let _ = g.pause();
                                        drop(g);
                                        "Gerät geschlossen".to_string()
                                    }
                                    None => "kein Gerät offen".to_string(),
                                };
                                let _ = antwort.send(info);
                            }
                        }
                    }
                })
                .expect("Tonfaden lässt sich starten");
            Self { sender: tx }
        }
    }

    pub fn an(mischer: Gemischt) -> Result<String, String> {
        let (tx, rx) = channel();
        faden()
            .sender
            .send(Befehl::An {
                mischer,
                antwort: tx,
            })
            .map_err(|_| "Tonfaden ist tot".to_string())?;
        rx.recv()
            .map_err(|_| "Tonfaden antwortet nicht".to_string())?
    }

    pub fn aus() -> Result<String, String> {
        let (tx, rx) = channel();
        faden()
            .sender
            .send(Befehl::Aus { antwort: tx })
            .map_err(|_| "Tonfaden ist tot".to_string())?;
        rx.recv()
            .map_err(|_| "Tonfaden antwortet nicht".to_string())
    }
}

/// Shared-Handles fuer Panel und Werkzeuge.
pub type SharedAudioDoc = Arc<Mutex<AudioDoc>>;
pub type SharedAudioEngine = Arc<Mutex<AudioEngine>>;

fn lock_doc(d: &SharedAudioDoc) -> Result<MutexGuard<'_, AudioDoc>, String> {
    d.lock().map_err(|_| "Audio-Sperre vergiftet".to_string())
}

pub(crate) fn lock_engine(e: &SharedAudioEngine) -> Result<MutexGuard<'_, AudioEngine>, String> {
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
    /// Box AI: die eine Provider-Zelle — KI-Klang laeuft durch
    /// denselben HttpProvider wie die Agentin.
    provider: crate::context::SharedAgentCfg,
}

impl AudioPlugin {
    pub fn new(
        doc: SharedAudioDoc,
        engine: SharedAudioEngine,
        workspace: Arc<Workspace>,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
        provider: crate::context::SharedAgentCfg,
    ) -> Self {
        Self {
            desc: audio_descriptor(),
            doc,
            engine,
            workspace,
            state,
            stack,
            provider,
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
            self.provider.clone(),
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

/// Klang-Patch-Auftrag: die Schranke, die auch `audio.event.add`
/// prueft — die Agentin schreibt nur, was von Hand ebenso
/// gangbar waere.
const PATCH_SYSTEM: &str = concat!(
    "Du bist Klang-Synthesizer einer Engine. Antworte NUR mit einem ",
    "JSON-Objekt ohne Text drumherum: {\"art\":\"sinus|sweep|rauschen\", ",
    "\"freq\": Hz 20-20000, \"freq_ziel\": Hz, \"dauer\": Sekunden ",
    "0.05-60, \"gain\": 0-2, \"pan\": -1..1, \"seed\": ganze Zahl}. ",
    "Keine Erklaerung, kein Markdown."
);

/// JSON aus der Modell-Antwort lesen: reines Objekt oder Array, notfalls
/// in Markdown-Zaunen — Klammern-treuer Scan (String-Inhalte zahlen
/// nicht). Ohne vollstaendiges JSON: ehrlicher Fehler.
fn json_aus_antwort(text: &str) -> Result<Value, String> {
    let zeichen: Vec<char> = text.chars().collect();
    let mut start = None;
    let mut tiefe = 0usize;
    let mut in_string = false;
    let mut entkommen = false;
    let mut ende = None;
    for (i, c) in zeichen.iter().enumerate() {
        if in_string {
            if entkommen {
                entkommen = false;
            } else if *c == '\\' {
                entkommen = true;
            } else if *c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '{' | '[' => {
                if start.is_none() {
                    start = Some(i);
                }
                tiefe += 1;
            }
            '}' | ']' => {
                tiefe = tiefe.saturating_sub(1);
                if tiefe == 0 && start.is_some() {
                    ende = Some(i);
                    break;
                }
            }
            '"' => in_string = true,
            _ => {}
        }
    }
    let (a, b) = match (start, ende) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err("die Modell-Antwort traegt kein vollstaendiges JSON".into()),
    };
    let brocken: String = zeichen[a..=b].iter().collect();
    serde_json::from_str(&brocken).map_err(|e| format!("JSON unlesbar: {e}"))
}

/// Die erlaubten Patch-Felder — unbekanntes wird beim Namen genannt.
const PATCH_FELDER: [&str; 7] = ["art", "freq", "freq_ziel", "dauer", "gain", "pan", "seed"];

/// Patch -> Klang-Ereignis: dieselben Klemmbereiche wie bei
/// `audio.event.add`; der Bus kommt spaeter von der Tür.
fn patch_zu_event(name: &str, patch: &Value, seed_basis: u64) -> Result<SoundEvent, String> {
    let objekt = patch.as_object().ok_or("Patch ist kein JSON-Objekt")?;
    let fremde: Vec<String> = objekt
        .keys()
        .filter(|k| !PATCH_FELDER.contains(&k.as_str()))
        .cloned()
        .collect();
    if !fremde.is_empty() {
        return Err(format!("unbekannte Patch-Felder: {}", fremde.join(", ")));
    }
    let form = SoundForm::parse(
        objekt
            .get("art")
            .and_then(|v| v.as_str())
            .ok_or("Patch-Feld 'art' fehlt")?,
    )?;
    let freq = geklemmt(patch, "freq", 440.0, 20.0, 20_000.0);
    Ok(SoundEvent {
        name: name.to_string(),
        form,
        freq,
        freq_ziel: geklemmt(patch, "freq_ziel", freq, 20.0, 20_000.0),
        dauer: geklemmt(patch, "dauer", 0.5, 0.05, 60.0),
        gain: geklemmt(patch, "gain", 1.0, 0.0, 2.0),
        looping: false,
        bus: String::new(),
        pan: geklemmt(patch, "pan", 0.0, -1.0, 1.0),
        seed: objekt
            .get("seed")
            .and_then(|v| v.as_u64())
            .unwrap_or(seed_basis),
    })
}

/// Die eine KI-Anfrage ohne Werkzeug-Schleife: Zelle kurz fassen,
/// Sperre frei, dann HTTP — Panels und Agentinnen-Türen rufen
/// dasselbe.
/// Ein einzeller Satz ans Modell, ein JSON zurueck — derselbe
/// HttpProvider und dieselbe Zelle wie bei der Agentin; auch der
/// Sequenzer (`seq.ai.direct`) geht durch diesen Transport.
pub(crate) fn ki_sprechen(
    zelle: &crate::context::SharedAgentCfg,
    system: &str,
    user: &str,
) -> Result<Value, String> {
    let konfig = zelle
        .lock()
        .map_err(|_| "Agent-Konfiguration-Sperre vergiftet".to_string())?
        .konfig
        .clone()
        .ok_or(concat!(
            "kein Provider konfiguriert — agent.config oder ",
            "RE_AGENT_KIND/RE_AGENT_BASE_URL/RE_AGENT_MODEL"
        ))?;
    let mut provider = re_agent::HttpProvider::new(konfig);
    let anfrage = re_agent::ChatRequest {
        messages: vec![
            re_agent::ChatMessage::system(system),
            re_agent::ChatMessage::user(user),
        ],
        ..Default::default()
    };
    use re_agent::AiProvider as _;
    let antwort = provider
        .complete(&anfrage)
        .map_err(|e| format!("Provider: {e}"))?;
    json_aus_antwort(antwort.text())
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
    provider: crate::context::SharedAgentCfg,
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
                Ok(json!({
                    "aktive": aktive,
                    "takt": eng.takt(),
                    "hoeren": eng.hoer_status(),
                }))
            },
        );
    }
    // ── Kasten "Ton": das Ausgabegerät (Feature `sound`) ────────────
    {
        let e = engine.clone();
        seam.register(
            ToolSpec::simple(
                "audio.geraet.an",
                "Ausgabegerät öffnen — der Mischer klingt dann wirklich (Lautsprecher). Ohne Feature 'sound' oder ohne Gerät: ehrliche Absage, die stumme Taktspur bleibt unverletzt",
            ),
            move |_| {
                #[cfg(feature = "sound")]
                {
                    let info = lock_engine(&e)?.geraet_an()?;
                    Ok(json!({ "offen": true, "info": info }))
                }
                #[cfg(not(feature = "sound"))]
                {
                    let _ = &e;
                    Err(
                        "Ton-Kasten ist nicht gebaut: Feature 'sound' fehlt (Editor mit --features sound starten)"
                            .to_string(),
                    )
                }
            },
        );
    }
    {
        let e = engine.clone();
        seam.register(
            ToolSpec::simple(
                "audio.geraet.aus",
                "Ausgabegerät schließen — zurück in die Stille",
            ),
            move |_| {
                #[cfg(feature = "sound")]
                {
                    let info = lock_engine(&e)?.geraet_aus()?;
                    Ok(json!({ "offen": false, "info": info }))
                }
                #[cfg(not(feature = "sound"))]
                {
                    let _ = &e;
                    Err("Ton-Kasten ist nicht gebaut: Feature 'sound' fehlt".to_string())
                }
            },
        );
    }
    // ── Box AI: KI-Klang — Prompt -> Patch -> undo-sicheres Ereignis ──
    {
        let (d, st, k, pv) = (doc.clone(), state.clone(), stack.clone(), provider.clone());
        seam.register(
            ToolSpec::new(
                "audio.ai.generate",
                "Aus einer Klang-Beschreibung (prompt) ein Ereignis erzeugen: die Agentin schreibt den Synthese-Patch als JSON — gleiche Schranken wie audio.event.add, ein Provider muss gesetzt sein",
                json!({ "typ": "object", "felder": {
                    "prompt": { "typ": "string" },
                    "name": { "typ": "string" },
                    "bus": { "typ": "string" }
                } }),
            ),
            move |args| {
                let prompt = args
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("Parameter 'prompt' fehlt")?
                    .trim()
                    .to_string();
                let bus = args
                    .get("bus")
                    .and_then(|v| v.as_str())
                    .unwrap_or("master")
                    .to_string();
                let antwort = ki_sprechen(&pv, PATCH_SYSTEM, &prompt)?;
                let ereignis = {
                    let name = match args.get("name").and_then(|v| v.as_str()) {
                        Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                        _ => {
                            let doc = lock_doc(&d)?;
                            let mut i = 1;
                            while doc.events.iter().any(|e| e.name == format!("ki-{i}")) {
                                i += 1;
                            }
                            format!("ki-{i}")
                        }
                    };
                    let mut e = patch_zu_event(&name, &antwort, 1)?;
                    e.bus = bus;
                    e
                };
                let meldung = json!({
                    "ereignis": ereignis.name,
                    "art": ereignis.form.as_str(),
                    "dauer": ereignis.dauer,
                    "quelle": "ki",
                });
                edit(&d, &st, &k, &format!("KI-Ereignis '{}' erzeugt", ereignis.name), move |doc| {
                    if !doc.bus_exists(&ereignis.bus) {
                        return Err(format!("Bus '{}' existiert nicht", ereignis.bus));
                    }
                    if doc.events.iter().any(|ev| ev.name == ereignis.name) {
                        return Err(format!("Ereignis '{}' existiert schon", ereignis.name));
                    }
                    doc.events.push(ereignis);
                    Ok(meldung)
                })
            },
        );
    }
    {
        let (d, st, k, pv) = (doc.clone(), state.clone(), stack.clone(), provider.clone());
        seam.register(
            ToolSpec::new(
                "audio.ai.music",
                "Aus einer Beschreibung ein Bund Klang-Ereignisse (Musik-Bausteine) erzeugen: die Agentin antwortet mit einem JSON-Feld von Patchen (1..=8) — einer undo-Schritt, benannt name-1..n",
                json!({ "typ": "object", "felder": {
                    "prompt": { "typ": "string" },
                    "name": { "typ": "string" },
                    "bus": { "typ": "string" }
                } }),
            ),
            move |args| {
                let prompt = args
                    .get("prompt")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("Parameter 'prompt' fehlt")?
                    .trim()
                    .to_string();
                let basis = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("musik")
                    .trim()
                    .to_string();
                let bus = args
                    .get("bus")
                    .and_then(|v| v.as_str())
                    .unwrap_or("master")
                    .to_string();
                let antwort = ki_sprechen(
                    &pv,
                    &format!(
                        "{PATCH_SYSTEM} Für Musik: antworte mit ein JSON-Feld [..] von 1 bis 8 solcher Objekte."
                    ),
                    &prompt,
                )?;
                let liste = antwort
                    .as_array()
                    .ok_or("die Modell-Antwort ist kein JSON-Feld")?;
                if liste.is_empty() || liste.len() > 8 {
                    return Err(format!(
                        "das Feld traegt {} Patches — 1..=8 erlaubt",
                        liste.len()
                    ));
                }
                let mut buendel = Vec::with_capacity(liste.len());
                for (i, patch) in liste.iter().enumerate() {
                    let mut e = patch_zu_event(&format!("{basis}-{}", i + 1), patch, (i as u64) + 1)?;
                    e.bus = bus.clone();
                    buendel.push(e);
                }
                let meldung = json!({
                    "ereignisse": buendel.iter().map(|e| e.name.clone()).collect::<Vec<_>>(),
                    "anzahl": buendel.len(),
                    "quelle": "ki",
                });
                let beschreibung = format!("KI-Musik '{basis}' erzeugt ({} Patches)", buendel.len());
                edit(&d, &st, &k, &beschreibung, move |doc| {
                    if !doc.bus_exists(&bus) {
                        return Err(format!("Bus '{bus}' existiert nicht"));
                    }
                    for e in &buendel {
                        if doc.events.iter().any(|ev| ev.name == e.name) {
                            return Err(format!("Ereignis '{}' existiert schon", e.name));
                        }
                    }
                    doc.events.extend(buendel);
                    Ok(meldung)
                })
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
    {
        // ── Kiste 3: Sample-Tür — WAV-Datei in den Mixer ──────────────
        let e = engine.clone();
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "audio.sample.lade",
                "WAV-Datei (16-Bit oder 32-Bit-Float, mono/stereo) als Sample-Zelle in den Mixer \
                 laden: 'path', optional 'spielen' (true = gleich anwerfen, 2D auf dem Master) — \
                 meldet Zelle, Rahmen, Rate und Stimme; das Blatt ändert sich nicht",
                json!({ "typ": "object", "felder": {
                    "path": { "typ": "string" },
                    "spielen": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let endung = pfad
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if endung != "wav" {
                    return Err(format!(
                        "unbekannte endung '.{endung}' — die Sample-Tür liest .wav \
                         (16-Bit-Pcm und 32-Bit-Float, mono/stereo)"
                    ));
                }
                let bytes = std::fs::read(&pfad).map_err(|err| format!("lesen: {err}"))?;
                let name = pfad
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "sample".to_string());
                let spielen = args
                    .get("spielen")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let (zelle, ramen, rate, griff) =
                    lock_engine(&e)?.sample_import(&name, &bytes, spielen)?;
                Ok(json!({
                    "zelle": zelle,
                    "rahmen": ramen,
                    "rate": rate,
                    "stimme": griff,
                    "pfad": raw,
                }))
            },
        );
    }
}

#[cfg(test)]
mod tests {
    // ── Box AI: die Helfer ──────────────────────────────────────────

    #[test]
    fn json_aus_antwort_liest_rein_und_zaunt() {
        let rein = json_aus_antwort(r#"{"art":"sinus","freq":440}"#).unwrap();
        assert_eq!(rein["art"], serde_json::json!("sinus"));
        let gezaeunt =
            json_aus_antwort("Hier dein Patch:\n```json\n{\"art\":\"sweep\"}\n```\n").unwrap();
        assert_eq!(gezaeunt["art"], serde_json::json!("sweep"));
        // Geschweiftes in Strings zaehlt nicht mit.
        let text = json_aus_antwort(r#"{"art":"rauschen","kommentar":"} { \""}"#).unwrap();
        assert_eq!(text["art"], serde_json::json!("rauschen"));
        // Ein Feld statt eines Objekts geht ebenfalls.
        let feld = json_aus_antwort("```\n[{\"art\":\"sinus\"}]\n```").unwrap();
        assert!(feld.is_array());
        assert!(json_aus_antwort("Ich kann das nicht.").is_err());
        assert!(json_aus_antwort("offenes { Objekt ohne Ende").is_err());
    }

    #[test]
    fn patch_klemmt_und_weist_fremde_felder_zurueck() {
        let patch = serde_json::json!({
            "art": "sweep", "freq": 5.0, "freq_ziel": 99999.0,
            "dauer": 500.0, "gain": -3.0, "pan": 2.0, "seed": 7
        });
        let e = patch_zu_event("ki-1", &patch, 1).unwrap();
        assert_eq!(
            (e.freq, e.freq_ziel, e.dauer, e.gain, e.pan, e.seed),
            (20.0, 20_000.0, 60.0, 0.0, 1.0, 7)
        );
        assert_eq!(e.form, SoundForm::Sweep);
        // Fehlende Felder: Standards; freq_ziel folgt freq.
        let knapp = patch_zu_event(
            "ki-2",
            &serde_json::json!({"art": "sinus", "freq": 100.0}),
            9,
        )
        .unwrap();
        assert_eq!(knapp.freq_ziel, 100.0);
        assert_eq!(knapp.seed, 9);
        assert!(knapp.bus.is_empty());
        // Fremde Felder werden beim Namen genannt.
        let fremd =
            patch_zu_event("ki-3", &serde_json::json!({"art": "sinus", "bpm": 90}), 1).unwrap_err();
        assert!(fremd.contains("bpm"), "{fremd}");
        assert!(patch_zu_event("ki-4", &serde_json::json!({"art": "saege"}), 1).is_err());
        assert!(patch_zu_event("ki-5", &serde_json::json!("kein objekt"), 1).is_err());
    }

    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    #[test]
    fn sample_tuer_liest_wav_und_mixed_die_zelle() {
        let ctx = ctx();
        // Bekanntes Signal bauen und als Float-WAV auf die Platte legen.
        let wellen: Vec<f32> = (0..441).map(|i| (i as f32 * 0.05).sin()).collect();
        let sample = re_audio::Sample::mono(wellen.clone()).at(44100);
        let mut bytes = Vec::new();
        re_audio::wav::encode(&sample, &mut bytes).unwrap();
        let name = format!("sample-test-{}.wav", std::process::id());
        std::fs::write(ctx.workspace.resolve(&name).unwrap(), &bytes).unwrap();
        let report = ctx
            .call("audio.sample.lade", json!({ "path": &name }))
            .unwrap();
        assert_eq!(report["rahmen"], json!(441));
        assert_eq!(report["rate"], json!(44100));
        assert_eq!(report["zelle"], json!(0));
        assert_eq!(
            report["stimme"],
            Value::Null,
            "ohne Flag wird nicht angefasst"
        );
        // Mit spielen: eine Stimme, und audio.stop(stimmname) greift nicht ins Leere.
        let report2 = ctx
            .call(
                "audio.sample.lade",
                json!({ "path": &name, "spielen": true }),
            )
            .unwrap();
        assert_eq!(report2["zelle"], json!(1));
        assert!(report2["stimme"].is_number(), "Griff gemeldet: {report2}");
        // Abgelehnt: falsche Endung, und die Sample-Zellen überleben den Ruf.
        let fremd = format!("sample-test-{}.ogg", std::process::id());
        std::fs::write(ctx.workspace.resolve(&fremd).unwrap(), b"oggs").unwrap();
        assert!(ctx
            .call("audio.sample.lade", json!({ "path": &fremd }))
            .unwrap_err()
            .to_string()
            .contains("wav"));
        // Undatiert: das Blatt wurde durch keinen der Rufe dirty.
        let kaputt = format!("sample-test-{}.wav", std::process::id() + 1);
        std::fs::write(ctx.workspace.resolve(&kaputt).unwrap(), b"keine wav").unwrap();
        assert!(ctx
            .call("audio.sample.lade", json!({ "path": &kaputt }))
            .unwrap_err()
            .to_string()
            .contains("wav"));
        for n in [&name, &fremd, &kaputt] {
            let _ = std::fs::remove_file(ctx.workspace.resolve(n).unwrap());
        }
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
            "audio.geraet.an",
            "audio.geraet.aus",
            "audio.demo",
            "audio.save",
            "audio.load",
            "audio.sample.lade",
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
    fn geraet_tueren_melden_die_wahrheit() {
        let ctx = ctx();
        // Ohne gebauten Kasten lehnen beide Türen ehrlich ab; mit
        // Kasten ist das Schließen ohne offenes Gerät ein Nichtstuer.
        #[cfg(feature = "sound")]
        {
            let aus = ctx.call("audio.geraet.aus", json!({})).unwrap();
            assert_eq!(aus["offen"], json!(false));
        }
        // Oeffnen: mit Feature `sound` mag ein Geraet kommen oder die
        // klare Absage (headless ohne Apparat) — ohne Feature immer
        // die Absage mit Grund. Panikfrei ist in beiden Welten Pflicht.
        let an = ctx.call("audio.geraet.an", json!({}));
        #[cfg(feature = "sound")]
        {
            match an {
                Ok(v) => {
                    assert_eq!(v["offen"], json!(true));
                    let tick = ctx.call("audio.tick", json!({ "sekunden": 0.05 })).unwrap();
                    assert_eq!(tick["hoeren"], json!("geraet"));
                    let zu = ctx.call("audio.geraet.aus", json!({})).unwrap();
                    assert_eq!(zu["offen"], json!(false));
                }
                Err(e) => assert!(
                    // Die Registry umhüllt die Absage („Werkzeug '…'
                    // fehlgeschlagen: device: …") — die Tür liefert den
                    // Grund, nicht das Anfang des Wortlauts. containment
                    // ist die ehrliche Prüfung (BUG-012).
                    e.contains("device:") || e.contains("sound"),
                    "Absage ohne Grund: {e}"
                ),
            }
        }
        #[cfg(not(feature = "sound"))]
        {
            let e = an.unwrap_err();
            assert!(e.contains("sound"), "Absage ohne Grund: {e}");
        }
        // Der stumme Takt bleibt unverletzt: hoeren meldet Stille.
        let tick = ctx.call("audio.tick", json!({ "sekunden": 0.05 })).unwrap();
        assert_eq!(tick["hoeren"], json!("stumm"));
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
