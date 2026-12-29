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
use re_audio::{
    echo, hochpass, ruckwaerts, saettige, tiefpass, Handle, Mixer, MixerCfg, OwnedEngine, Rezept,
    Sample, VoiceCmd, VoiceFeed, Welle, MASTER,
};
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
    /// Saegezahn — Rampe von -1 nach +1 (`re_audio::wellen`).
    Saegezahn,
    /// Rechteck — halbe Periode +1, halbe -1 (`re_audio::wellen`).
    Rechteck,
    /// Dreieck — linear zwischen -1 und +1 (`re_audio::wellen`).
    Dreieck,
}

impl SoundForm {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "sinus" => Ok(Self::Sinus),
            "sweep" => Ok(Self::Sweep),
            "rauschen" => Ok(Self::Rauschen),
            "saegezahn" => Ok(Self::Saegezahn),
            "rechteck" => Ok(Self::Rechteck),
            "dreieck" => Ok(Self::Dreieck),
            other => Err(format!(
                "unbekannte Klangform '{other}' \
                 (sinus|sweep|rauschen|saegezahn|rechteck|dreieck)"
            )),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Sinus => "sinus",
            Self::Sweep => "sweep",
            Self::Rauschen => "rauschen",
            Self::Saegezahn => "saegezahn",
            Self::Rechteck => "rechteck",
            Self::Dreieck => "dreieck",
        }
    }

    /// Zaehlt die Form zu den dreien, die der Wellen-Kern baut?
    fn ist_welle(self) -> bool {
        matches!(self, Self::Saegezahn | Self::Rechteck | Self::Dreieck)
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
    /// Noten-Lattice: Kammzahn 0..=127 (69 = A4 = 440 Hz); wenn gesetzt,
    /// bestimmt er die Frequenz (`re_audio::noten`).
    #[serde(default)]
    pub note: Option<i32>,
    /// ADSR: Anstiegszeit in Sekunden (0..=10; 0 = sofort an).
    #[serde(default)]
    pub attack: f32,
    /// ADSR: Abfallzeit auf den Hallen in Sekunden (0..=10; 0 = keiner).
    #[serde(default)]
    pub decay: f32,
    /// ADSR: Hallen-Pegel (0..=1; alter Bau ohne Feld = 1 = Durchlass).
    #[serde(default = "sustain_voll")]
    pub sustain: f32,
    /// ADSR: Verklingzeit in Sekunden (0..=10; 0 = hartes Tor am Ende).
    #[serde(default)]
    pub release: f32,
    /// Hall-Weg 0..=1 (Kiste 7): wie viel vom Klang in den Raum geht;
    /// Altbau ohne Feld bleibt trocken (0).
    #[serde(default)]
    pub hall: f32,
}

/// Serde-Standard fuer ein fehlendes Hallen-Feld: volle Durchlasse-Kurve.
fn sustain_voll() -> f32 {
    1.0
}

impl SoundEvent {
    /// Die benannten vier Felder als Kurve des Kerns — klemmt Muell
    /// auf die Neutralwerte zurueck (Altbau bleibt bitgleich durchlassig).
    pub fn huellkurve(&self) -> re_audio::Adsr {
        re_audio::Adsr::neu(self.attack, self.decay, self.sustain, self.release)
    }
}

/// Ein Mischer-Bus mit Verstarkung — und (Kiste 7) seinem
/// Sidechain-Ducking: `key` nennt den Bus, dessen Pegel diesen hier
/// absenkt; ohne Key oder bei Ratio 1 bleibt die Schiene still.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioBus {
    pub name: String,
    pub gain: f32,
    /// Der Key-Bus beim Namen ('master' oder ein anderer Bus); None =
    /// kein Ducking. Altbau ohne Feld duckt nicht.
    #[serde(default)]
    pub key: Option<String>,
    /// Pegel, unter dem der Key nichts wirkt (0..=1).
    #[serde(default = "schwelle_haus")]
    pub threshold: f32,
    /// Kompressionsverhaltnis (1 = aus, 4 = 4:1).
    #[serde(default = "ratio_haus")]
    pub ratio: f32,
    /// Attack in Millisekunden (1..=1000).
    #[serde(default = "attack_haus")]
    pub attack_ms: f32,
    /// Release in Millisekunden (10..=4000).
    #[serde(default = "release_haus")]
    pub release_ms: f32,
}

/// Hausmasse der Ducking-Felder: eine Schiene ohne Key duckt nicht.
fn schwelle_haus() -> f32 {
    0.5
}
fn ratio_haus() -> f32 {
    1.0
}
fn attack_haus() -> f32 {
    20.0
}
fn release_haus() -> f32 {
    250.0
}

impl Default for AudioBus {
    /// Ein Bus wie das Haus ihn legt: Name plus Verstarkung, kein Ducking.
    fn default() -> Self {
        Self {
            name: String::new(),
            gain: 1.0,
            key: None,
            threshold: schwelle_haus(),
            ratio: ratio_haus(),
            attack_ms: attack_haus(),
            release_ms: release_haus(),
        }
    }
}

/// Das Takt-Dokument (Ton-Kit Kiste 3): Tempo als Daten — Schlaege pro
/// Minute, Schlaege pro Takt und die Unterteilung (Rasterstufen pro
/// Schlag). Der Default atmet 120/4/4; die Rechenknechte liefert
/// `re_audio::noten`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tempo {
    /// Schlaege pro Minute (klemmt auf 20..=300).
    pub bpm: f32,
    /// Schlaege pro Takt (klemmt auf 1..=16).
    pub schlaege: u32,
    /// Rasterstufen pro Schlag (klemmt auf 1..=16).
    pub stufen: u32,
}

impl Default for Tempo {
    fn default() -> Self {
        Tempo {
            bpm: re_audio::noten::STANDARD_BPM,
            schlaege: 4,
            stufen: 4,
        }
    }
}

impl Tempo {
    /// Klemmt jede Zahl in ihren Bereich; nicht-endliches Tempo wird
    /// Haus-Tempo (Kiste-1-Disziplin: Muell faellt aufs Neutrale).
    pub fn geklemmt(&mut self) {
        if !self.bpm.is_finite() {
            self.bpm = re_audio::noten::STANDARD_BPM;
        } else {
            self.bpm = self.bpm.clamp(20.0, 300.0);
        }
        self.schlaege = self.schlaege.clamp(1, 16);
        self.stufen = self.stufen.clamp(1, 16);
    }

    /// Sekunden pro Schlag.
    pub fn schlag(&self) -> f32 {
        re_audio::noten::schlag_zeit(self.bpm)
    }

    /// Sekunden pro Rasterstufe.
    pub fn stufe(&self) -> f32 {
        re_audio::noten::stufen_zeit(self.bpm, self.stufen)
    }

    /// Sekunden pro Takt (eine volle Runde).
    pub fn laenge(&self) -> f32 {
        self.schlag() * self.schlaege as f32
    }

    /// Die Takt-Angabe als JSON — dieselbe in `audio.get` und der Takt-Tuer.
    pub fn json(&self) -> Value {
        json!({
            "bpm": self.bpm, "schlaege": self.schlaege, "stufen": self.stufen,
            "schlag": self.schlag(), "stufe": self.stufe(), "laenge": self.laenge(),
        })
    }
}

/// Das Klangrezept eines Soundeffekts (Ton-Kit Kiste 4): Name plus
/// die neun Baukasten-Zahlen als Daten. Default ist das Haus-Rezept
/// aus `re_audio::effekte`; alle Zahlen klemmen beim Bauen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SfxRezept {
    pub name: String,
    /// Wellenform des tonalen Anteils (saegezahn|rechteck|dreieck).
    pub welle: String,
    pub ton: f32,
    pub freq: f32,
    pub freq_ziel: f32,
    pub dauer: f32,
    pub angriff: f32,
    pub klang: f32,
    pub wanken: f32,
    pub wanken_hz: f32,
    /// Stimmton 0..=1 (Kiste 7): Autotune-lite — wie hart die
    /// Frequenzen auf die Stimmung gerast werden; Altbau ohne Feld
    /// bleibt frei (0).
    #[serde(default)]
    pub stimmton: f32,
    /// Die Stimmung beim Namen ('chromatisch', 'dur', 'moll',
    /// 'pentatonisch', 'blues'); Altbau ohne Feld ist chromatisch.
    #[serde(default = "stimmung_chromatisch")]
    pub stimmung: String,
}

/// Serde-Standard fuer ein fehlendes Stimmung-Feld: chromatisch.
fn stimmung_chromatisch() -> String {
    "chromatisch".to_string()
}

impl Default for SfxRezept {
    /// Das Haus-Rezept: rechteck, rein tonal, 440 Hz, eine halbe Sekunde.
    fn default() -> Self {
        Self::aus_kern("", &Rezept::default())
    }
}

impl SfxRezept {
    /// Der Kern aus `re_audio::effekte` — unbekannte Welle wird Rechteck.
    pub fn kern(&self) -> Rezept {
        Rezept::baue(
            Welle::parse(&self.welle).unwrap_or(Welle::Rechteck),
            [
                self.ton,
                self.freq,
                self.freq_ziel,
                self.dauer,
                self.angriff,
                self.klang,
                self.wanken,
                self.wanken_hz,
            ],
        )
        .gestimmt(self.stimmton, stimmungstafel(&self.stimmung))
    }

    /// Ein Kern mit Namen — immer in Hausmass-Zahlen.
    pub fn aus_kern(name: &str, r: &Rezept) -> Self {
        Self {
            name: name.to_string(),
            welle: r.welle.as_str().to_string(),
            ton: r.ton,
            freq: r.freq,
            freq_ziel: r.freq_ziel,
            dauer: r.dauer,
            angriff: r.angriff,
            klang: r.klang,
            wanken: r.wanken,
            wanken_hz: r.wanken_hz,
            stimmton: r.stimmton,
            stimmung: stimmungsname(r.stimmung).to_string(),
        }
    }

    /// Die Rezept-Angabe als JSON — dieselbe in `audio.get` und der Tür.
    pub fn json(&self) -> Value {
        json!({
            "name": self.name, "welle": self.welle, "ton": self.ton,
            "freq": self.freq, "freq_ziel": self.freq_ziel, "dauer": self.dauer,
            "angriff": self.angriff, "klang": self.klang,
            "wanken": self.wanken, "wanken_hz": self.wanken_hz,
            "stimmton": self.stimmton, "stimmung": self.stimmung,
        })
    }
}

/// Die Stufen-Tafel zum Stimmungsnamen; chromatisch und unbekannte
/// Namen meinen keine Tafel (der Kern rastet dann auf Halbtöne).
fn stimmungstafel(name: &str) -> Option<&'static [i32]> {
    let voll = re_audio::noten::skala("chromatisch")?;
    re_audio::noten::skala(name).filter(|s| *s != voll)
}

/// Der Name einer Stufen-Tafel — das Gegenstück; ohne Treffer bleibt
/// die chromatische Leiter der Name.
fn stimmungsname(tafel: Option<&[i32]>) -> &'static str {
    match tafel {
        None => "chromatisch",
        Some(t) => re_audio::noten::SKALEN_NAMEN
            .iter()
            .copied()
            .find(|n| re_audio::noten::skala(n) == Some(t))
            .unwrap_or("chromatisch"),
    }
}

/// Das Audio-Dokument: rein datenhaltig, klonbar fuer Undo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioDoc {
    pub buses: Vec<AudioBus>,
    pub events: Vec<SoundEvent>,
    /// Das Takt-Dokument: Altdokumente ohne dieses Feld atmen 120/4/4.
    #[serde(default)]
    pub tempo: Tempo,
    /// Die eigenen Klangrezepte (Ton-Kit Kiste 4): Altdokumente ohne
    /// dieses Feld kennen nur den Vorrat des Kastens.
    #[serde(default)]
    pub rezepte: Vec<SfxRezept>,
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

    fn find_rezept(&self, name: &str) -> Option<&SfxRezept> {
        self.rezepte.iter().find(|r| r.name == name)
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
/// ein-/ausgeblendet (kein Klick) — oder, wenn die vier ADSR-Felder
/// eine Kurve formen, diese Kurve statt der Blende. Gleiche Ein- und
/// Ausgaben wie der spatere Geraetepfad — die Referenz sitzt hier.
pub fn synthetisiere(e: &SoundEvent, rate: u32) -> Vec<f32> {
    let n = (e.dauer as f64 * rate as f64).round() as usize;
    let mut aus = vec![0.0f32; n];
    let ramp = ((0.005 * rate as f32) as usize).min(n / 2);
    let kurve = e.huellkurve();
    let geformt = !kurve.eben();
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
        form => {
            // Saegezahn, Rechteck, Dreieck: der Kern traegt die Kurve
            // schon Punkt fuer Punkt in sich — stuecklinear, ohne
            // Transzendente, bitgleich auf jeder Plattform.
            let welle = match form {
                SoundForm::Saegezahn => re_audio::Welle::Saegezahn,
                SoundForm::Rechteck => re_audio::Welle::Rechteck,
                _ => re_audio::Welle::Dreieck,
            };
            let kern = re_audio::wellen::ton(welle, e.freq, &kurve, e.dauer, rate);
            for (a, k) in aus.iter_mut().zip(kern) {
                *a = k * 0.25;
            }
        }
    }
    if !geformt {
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
        return aus;
    }
    if e.form.ist_welle() {
        return aus;
    }
    // Sinus, Sweep, Rauschen mit benannter Kurve: die Kurve tritt an
    // die Stelle der Blende — An- und Abschwellen besorgen die Felder.
    let rate_f = rate.max(1) as f32;
    let halte = (e.dauer - kurve.release).max(0.0);
    for (i, a) in aus.iter_mut().enumerate() {
        *a *= kurve.pegel(i as f32 / rate_f, halte);
    }
    aus
}

/// Offline-Mischung des Dokuments: frischer Mixer, jedes Ereignis als
/// Stimme, gerendert bis zum spaetesten Ende. Liefert Statistik und
/// (auf Wunsch) den Stereo-Puffer.
pub fn mischen(d: &AudioDoc, rate: u32) -> Result<(MixStats, Vec<f32>), String> {
    let dauer = d.dauer().clamp(0.0, 60.0) as f64;
    let rahmen = (dauer * rate as f64).round() as usize;
    // Hall (Kiste 7): nur wenn wirklich ein Ereignis in den Raum will,
    // bekommt der Mischer eine Hall-Zone — sonst bleibt der Weg, der
    // die Alterung bitgleich laesst, unangetastet.
    let hall_noetig = d.events.iter().any(|e| e.hall > 0.0);
    let mut m = Mixer::new(MixerCfg {
        sample_rate: rate,
        voices: 32,
        reverb_bus: hall_noetig.then_some(1 + d.buses.len()),
        ..Default::default()
    });
    let mut bus_idx: Vec<(String, usize)> = Vec::new();
    for b in &d.buses {
        let i = m.add_bus(&b.name);
        let bus = m.bus_mut(i);
        bus.gain = b.gain;
        // Ohne Zapfen zum Master verpufft der Klang in der Schiene —
        // jede Schiene reicht ihr gewichtetes Eigen unveraendert durch.
        bus.sends.push(re_audio::bus::Send {
            bus: MASTER,
            gain: 1.0,
        });
        bus_idx.push((b.name.clone(), i));
    }
    if hall_noetig {
        m.add_bus("hall");
    }
    // Die Keys erst nach allen Bussen — ein Schluessel darf auf jeden
    // Bus zeigen, auch auf einen, der spaeter in der Liste steht, und
    // auf die zwei festen Schienen 'master' und 'hall' (Kiste 7).
    let schiene = |name: &str| -> Option<usize> {
        bus_idx
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, i)| *i)
            .or_else(|| match name {
                "master" => Some(MASTER),
                "hall" if hall_noetig => Some(1 + d.buses.len()),
                _ => None,
            })
    };
    for b in &d.buses {
        let Some(schluessel) = b.key.as_deref().and_then(schiene) else {
            continue;
        };
        let Some(&(_, ziel)) = bus_idx.iter().find(|(n, _)| n == &b.name) else {
            continue;
        };
        if schluessel == ziel {
            continue;
        }
        let bus = m.bus_mut(ziel);
        bus.key = Some(schluessel);
        bus.threshold = b.threshold;
        bus.ratio = b.ratio;
        bus.attack_ms = b.attack_ms;
        bus.release_ms = b.release_ms;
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
                hall: e.hall,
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

/// Wie ein geworfener Effekt auf dem Live-Mischer klingt (Ton-Kit
/// Kiste 5): die Mischpult-Regler, die Maus und Agentin durch die
/// Türen reichen. Default ist der Stand von Kiste 4: Master, trocken,
/// einfach, ohne Versatz.
#[derive(Clone, Copy, Debug)]
pub struct Wurf {
    pub gain: f32,
    pub pan: f32,
    /// Wiedergabe-Multiplikator (0.25..=4) — senkt und hebt Tonhöhe
    /// und Tempo zugleich.
    pub speed: f32,
    /// Hall-Weg 0..=1 — pre-fade-Zapfen in die Hall-Zone.
    pub hall: f32,
    /// Zielbus-Index auf der Live-Schiene (0 = Master). Ein
    /// ungültiger Index fällt stumm auf den Master zurück — die
    /// Tür lehnt unbekannte Namen vorher ab.
    pub bus: usize,
    /// Startversatz in Rahmen: so viel Stille liegt vor den Rahmen,
    /// damit der Mischer dafür keinen neuen Zustand kennen muss.
    pub anfang: usize,
}

impl Default for Wurf {
    fn default() -> Self {
        Wurf {
            gain: 1.0,
            pan: 0.0,
            speed: 1.0,
            hall: 0.0,
            bus: 0,
            anfang: 0,
        }
    }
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
            // Ton-Kit Kiste 5: ein Hall-Bus wohnt von Boot an auf Index 1
            // (Master ist 0) — jede Stimme kann ihn über VoiceCmd::hall
            // anzapfen. Die Nachhallzeit steht im Hausmaß des MixerCfg.
            reverb_bus: Some(1),
            ..Default::default()
        });
        mixer.add_bus("hall");
        // Master- und Hall-Bus allein sind gueltig; ohne validate malt
        // der Mixer bewusst Stille.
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

    /// Ein Ereignis live anwerfen (Synthese wie im Offline-Mix);
    /// Zielbus und Hall-Weg des Dokuments gelten auch hier (Kiste 7) —
    /// ein Bus, den die Live-Schiene nicht kennt, spielt nach Master.
    pub fn spielen(&mut self, e: &SoundEvent) -> u32 {
        let s = Sample::mono(synthetisiere(e, self.rate)).at(self.rate);
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let bus = if e.bus.is_empty() {
            MASTER
        } else {
            mixer.find_bus(&e.bus).unwrap_or(MASTER)
        };
        let h = mixer.play(
            s,
            VoiceCmd {
                gain: e.gain,
                pan: e.pan.clamp(-1.0, 1.0),
                looping: e.looping,
                hall: e.hall,
                bus,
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

    /// Partitur-Kern (M28 Kiste 8): ein Ereignis mit Start-Rampe
    /// anwerfen — dasselbe Synthese-Bild wie `spielen`, doch die
    /// Stimmeblende fährt über `blend_sekunden` von der Stille herauf
    /// (0 = hart an). Meldet den Stimm-Griff.
    pub fn spielen_mit_blende(&mut self, e: &SoundEvent, blend_sekunden: f32) -> u32 {
        let s = Sample::mono(synthetisiere(e, self.rate)).at(self.rate);
        let blend = blend_sekunden.max(0.0);
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let bus = if e.bus.is_empty() {
            MASTER
        } else {
            mixer.find_bus(&e.bus).unwrap_or(MASTER)
        };
        let h = mixer.play(
            s,
            VoiceCmd {
                gain: e.gain,
                pan: e.pan.clamp(-1.0, 1.0),
                looping: e.looping,
                hall: e.hall,
                bus,
                ..Default::default()
            },
        );
        if blend > 0.0 {
            mixer.set_fade_in(h, blend);
        }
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

    /// Partitur-Kern (M28 Kiste 8): eine Stimme weich ablösen —
    /// Rampe über `blend_sekunden` hinab, dann ist der Weg frei.
    /// Meldet `false`, wenn der Griff nicht (mehr) lebt.
    pub fn stimmen_blende(&mut self, griff: u32, blend_sekunden: f32) -> bool {
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let h = Handle(griff);
        if mixer.voice_cmd(h).is_none() {
            return false;
        }
        let blend = blend_sekunden.max(0.0);
        if blend > 0.0 {
            mixer.stop_release(h, blend);
        } else {
            mixer.stop(h);
        }
        self.stimmen.retain(|s| s.griff != h);
        true
    }

    /// Einen Soundeffekt live in den Mixer werfen (Ton-Kit Kiste 4,
    /// Regler aus Kiste 5): die Rahmen sind schon gebacken, `wurf`
    /// traegt Pan, Verstarkung, Geschwindigkeit, Hall-Weg, Zielbus
    /// und Startversatz — der Versatz liegt als Stille vor den
    /// Rahmen, bitgenau und ohne Mischer-Zustand. Meldet
    /// (Griff, Peak, Rahmen inkl. Versatz).
    pub fn werfen(&mut self, name: &str, wellen: &[f32], wurf: &Wurf) -> (u32, f32, usize) {
        let peak = wellen.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        let mut puffer = vec![0.0f32; wurf.anfang];
        puffer.extend_from_slice(wellen);
        let rahmen = puffer.len();
        let dauer = rahmen as f64 / self.rate.max(1) as f64;
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let bus = if wurf.bus > 0 && wurf.bus < mixer.bus_count() {
            wurf.bus
        } else {
            0
        };
        let h = mixer.play(
            Sample::mono(puffer).at(self.rate),
            VoiceCmd {
                gain: wurf.gain,
                pan: wurf.pan.clamp(-1.0, 1.0),
                speed: if wurf.speed.is_finite() {
                    wurf.speed.clamp(0.25, 4.0)
                } else {
                    1.0
                },
                hall: wurf.hall,
                bus,
                ..Default::default()
            },
        );
        drop(mixer);
        self.stimmen.push(LebendeStimme {
            ereignis: name.to_string(),
            griff: h,
            ende: self.takt + (dauer * self.rate as f64).round() as u64,
        });
        (h.0, peak, rahmen)
    }

    /// Bus auf die Live-Schiene heben (Kiste 5): unbekannter Name wird
    /// angehaengt, bekannter bekommt nur die Verstarkung; meldet den
    /// Index. Ein neuer Bus bekommt sogleich den Zapfen zum Master —
    /// ohne ihn ware die Schiene eine Sackgasse. Validiert neu; der
    /// Hall-Zapfen bleibt stehen.
    pub fn bus_hinzufuegen(&mut self, name: &str, gain: f32) -> usize {
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = mixer.find_bus(name) {
            mixer.bus_mut(i).gain = gain;
            return i;
        }
        let i = mixer.add_bus(name);
        let bus = mixer.bus_mut(i);
        bus.gain = gain;
        bus.sends.push(re_audio::bus::Send {
            bus: MASTER,
            gain: 1.0,
        });
        let _ = mixer.validate();
        i
    }

    /// Bus-Index auf der Live-Schiene; None fuer unbekannte Namen.
    pub fn bus_index(&self, name: &str) -> Option<usize> {
        let mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        mixer.find_bus(name)
    }

    /// Die Bus-Namen der Live-Schiene, Index-Reihenfolge.
    pub fn bus_namen(&self) -> Vec<String> {
        let mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        mixer.bus_names().iter().map(|s| s.to_string()).collect()
    }

    /// Sidechain-Ducking auf der Live-Schiene setzen (Kiste 7): Key
    /// beim Namen, None loest das Ducking; meldet, ob Bus und Key da waren.
    pub fn set_bus_duck(
        &mut self,
        name: &str,
        key: Option<&str>,
        threshold: f32,
        ratio: f32,
        attack_ms: f32,
        release_ms: f32,
    ) -> bool {
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        let ziel = match mixer.find_bus(name) {
            Some(i) => i,
            None => return false,
        };
        let k = match key {
            None => None,
            Some(k) => match mixer.find_bus(k) {
                Some(i) if i != ziel => Some(i),
                _ => return false,
            },
        };
        let bus = mixer.bus_mut(ziel);
        bus.key = k;
        bus.threshold = threshold;
        bus.ratio = ratio;
        bus.attack_ms = attack_ms;
        bus.release_ms = release_ms;
        true
    }

    /// Bus-Verstaerkung auf der Live-Schiene; meldet, ob es den Bus gab.
    pub fn set_bus_gain(&mut self, name: &str, gain: f32) -> bool {
        let mut mixer = self.mixer.lock().unwrap_or_else(|e| e.into_inner());
        match mixer.find_bus(name) {
            Some(i) => {
                mixer.bus_mut(i).gain = gain;
                true
            }
            None => false,
        }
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
                // Kiste UE13: die Kappe bindet jetzt jede Tür, die das
                // Panel geht (audio.tick ist editor-loop, kein Panel-Werk).
                capabilities: vec![
                    "audio.get".into(),
                    "audio.demo".into(),
                    "audio.mix".into(),
                    "audio.stop".into(),
                    "audio.play".into(),
                    "audio.load".into(),
                    "audio.save".into(),
                    "audio.wav".into(),
                    "audio.tempo.set".into(),
                    "audio.sfx.list".into(),
                    "audio.sfx.set".into(),
                    "audio.sfx.play".into(),
                    "audio.event.add".into(),
                    "audio.event.set".into(),
                    "audio.event.remove".into(),
                    "audio.bus.add".into(),
                    "audio.bus.gain.set".into(),
                    "audio.bus.duck.set".into(),
                    "audio.geraet.an".into(),
                    "audio.geraet.aus".into(),
                    "audio.ai.generate".into(),
                    "audio.ai.music".into(),
                    "audio.sample.lade".into(),
                ],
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
    "JSON-Objekt ohne Text drumherum: {\"art\":\"sinus|sweep|rauschen|saegezahn|rechteck|dreieck\", ",
    "\"freq\": Hz 20-20000, \"note\": Halbton 0-127 (69 = A4 = 440 Hz, ",
    "ueberstimmt freq), \"freq_ziel\": Hz, \"dauer\": Sekunden ",
    "0.05-60, \"gain\": 0-2, \"pan\": -1..1, \"seed\": ganze Zahl, ",
    "\"attack/decay/release\": Sekunden 0-10, \"sustain\": 0-1}. ",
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
const PATCH_FELDER: [&str; 13] = [
    "art",
    "freq",
    "freq_ziel",
    "dauer",
    "gain",
    "pan",
    "seed",
    "note",
    "attack",
    "decay",
    "sustain",
    "release",
    "hall",
];

/// Halbton-Angabe eines Argumentbündels: gerundet auf den Kammzahn
/// 0..=127; fehlt das Feld (oder ist keine Zahl), gibt es keinen Zahn.
fn halbton_aus(args: &Value) -> Option<i32> {
    args.get("note")
        .and_then(|v| v.as_f64())
        .map(|h| (h.round() as i32).clamp(re_audio::noten::TIEFSTER, re_audio::noten::HOECHSTER))
}

/// Kammzahn -> Ereignis-Frequenz: der Zahn, in den Tür-Bereich geklemmt.
fn kamm_freq(note: i32) -> f32 {
    re_audio::note_hz(note).clamp(20.0, 20_000.0)
}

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
    // Der Zahn ist die melodische Wahrheit: wenn er da ist, bestimmt er
    // die Frequenz und ueberstimmt das geschriebene `freq`.
    let note = halbton_aus(patch);
    let freq = match note {
        Some(n) => kamm_freq(n),
        None => geklemmt(patch, "freq", 440.0, 20.0, 20_000.0),
    };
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
        note,
        attack: geklemmt(patch, "attack", 0.0, 0.0, re_audio::wellen::SEK_KAPPE),
        decay: geklemmt(patch, "decay", 0.0, 0.0, re_audio::wellen::SEK_KAPPE),
        sustain: geklemmt(patch, "sustain", 1.0, 0.0, 1.0),
        release: geklemmt(patch, "release", 0.0, 0.0, re_audio::wellen::SEK_KAPPE),
        hall: geklemmt(patch, "hall", 0.0, 0.0, 1.0),
    })
}

/// Musik-Patche zu Ereignissen buendeln: dieselben Schranken wie
/// `patch_zu_event`, dazu optional das Einrasten in den Noten-Kamm
/// (`skala`) und das Takt-Raster (`raster`) — die Musik-Tuer und ihr
/// Tor zapfen dieselbe Wahrheit an.
fn musik_buendel(
    liste: &[Value],
    basis: &str,
    bus: &str,
    skala: Option<&str>,
    raster: Option<f32>,
) -> Result<Vec<SoundEvent>, String> {
    if liste.is_empty() || liste.len() > 8 {
        return Err(format!(
            "das Feld traegt {} Patches — 1..=8 erlaubt",
            liste.len()
        ));
    }
    let stufen = match skala {
        Some(name) => Some(re_audio::noten::skala(name).ok_or_else(|| {
            format!(
                "unbekannte Skala '{name}' ({})",
                re_audio::noten::SKALEN_NAMEN.join("|")
            )
        })?),
        None => None,
    };
    let mut buendel = Vec::with_capacity(liste.len());
    for (i, patch) in liste.iter().enumerate() {
        let mut e = patch_zu_event(&format!("{basis}-{}", i + 1), patch, (i as u64) + 1)?;
        if let Some(stufen) = stufen {
            // Der Zahn rastet ein, die Frequenz folgt ihm — auch wer
            // nur eine Frequenz schickte, findet seinen naechsten Zahn.
            let grund = e
                .note
                .or_else(|| re_audio::noten::naechster_halbton(e.freq))
                .unwrap_or(re_audio::noten::KAMMERTON);
            let zahn = re_audio::noten::schnappe(grund, stufen);
            e.note = Some(zahn);
            e.freq = kamm_freq(zahn);
        }
        if let Some(schritt) = raster {
            e.dauer = re_audio::noten::raster_zeit(e.dauer, schritt).clamp(0.05, 60.0);
        }
        e.bus = bus.to_string();
        buendel.push(e);
    }
    Ok(buendel)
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
            ..Default::default()
        }],
        tempo: Tempo::default(),
        rezepte: Vec::new(),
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
                note: None,
                attack: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.0,
                hall: 0.0,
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
                note: None,
                attack: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.0,
                hall: 0.0,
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
                note: None,
                attack: 0.0,
                decay: 0.0,
                sustain: 1.0,
                release: 0.0,
                hall: 0.0,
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

/// Die vier ADSR-Felder eines Argumentbündels, stets klemmend: Sekunden
/// in 0..=10, Hallen in 0..=1; fehlende Felder geben die Durchlasse-Kurve.
fn huellkurve_aus(args: &Value) -> (f32, f32, f32, f32) {
    let k = re_audio::wellen::SEK_KAPPE;
    (
        geklemmt(args, "attack", 0.0, 0.0, k),
        geklemmt(args, "decay", 0.0, 0.0, k),
        geklemmt(args, "sustain", 1.0, 0.0, 1.0),
        geklemmt(args, "release", 0.0, 0.0, k),
    )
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
            ToolSpec::simple(
                "audio.get",
                "Busse, Ereignisse, Live-Stimmen und letzte Mix-Statistik",
            ),
            move |_| {
                let summary = {
                    let doc = lock_doc(&d)?;
                    json!({
                        "busse": doc.buses.iter().map(|b| json!({"name": b.name, "gain": b.gain,
                            "ducking": b.key.as_ref().map(|k| json!({"key": k,
                                "threshold": b.threshold, "ratio": b.ratio,
                                "attack_ms": b.attack_ms, "release_ms": b.release_ms}))
                            })).collect::<Vec<_>>(),
                        "ereignisse": doc.events.iter().map(|ev| json!({
                            "name": ev.name, "art": ev.form.as_str(), "dauer": ev.dauer,
                            "gain": ev.gain, "bus": ev.bus, "looping": ev.looping,
                            "freq": ev.freq, "note": ev.note,
                            "adsr": { "attack": ev.attack, "decay": ev.decay,
                                      "sustain": ev.sustain, "release": ev.release },
                            "hall": ev.hall,
                        })).collect::<Vec<_>>(),
                        "dauer": doc.dauer(),
                        "tempo": doc.tempo.json(),
                        "rezepte": doc.rezepte.iter().map(|r| r.json()).collect::<Vec<_>>(),
                    })
                };
                let eng = lock_engine(&e)?;
                Ok(json!({
                    "busse": summary["busse"],
                    "ereignisse": summary["ereignisse"],
                    "dauer": summary["dauer"],
                    "tempo": summary["tempo"],
                    "rezepte": summary["rezepte"],
                    "stimmen": eng.aktive(),
                    "laufende": eng.aktive_namen(),
                    "busse_lebendig": eng.bus_namen(),
                    "takt": eng.takt(),
                    "letzter_mix": eng.letzter_mix().map(|m| json!({
                        "dauer": m.dauer, "peak": m.peak, "rms": m.rms,
                    })),
                }))
            },
        );
    }
    {
        let (d, st, k, e) = (doc.clone(), state.clone(), stack.clone(), engine.clone());
        seam.register(
            ToolSpec::new(
                "audio.bus.add",
                "Bus anlegen: 'name', 'gain' (0..=4, Standard 1) — der Bus lebt sogleich auch auf der Live-Schiene (Ton-Kit Kiste 5)",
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
                if name.is_empty() || name == "master" || name == "hall" {
                    return Err("Bus-Name leer oder reserviert ('master', 'hall')".into());
                }
                let gain = geklemmt(&args, "gain", 1.0, 0.0, 4.0);
                let live = name.clone();
                let out = edit(&d, &st, &k, &format!("Bus '{name}' anlegen"), move |doc| {
                    if doc.buses.iter().any(|b| b.name == name) {
                        return Err(format!("Bus '{name}' existiert schon"));
                    }
                    doc.buses.push(AudioBus {
                        name: name.clone(),
                        gain,
                        ..Default::default()
                    });
                    Ok(json!({ "bus": name, "gain": gain }))
                })?;
                // Kiste 5: die Bank spiegelt den Bus auf die Live-Schiene —
                // Agentin und Panel hoeren dieselben Namen wie das Dokument.
                // Undo kehrt nur das Dokument um; die Live-Busse bleiben
                // stehen (Wiedergabe aendert nie Historie — hier umgekehrt).
                lock_engine(&e)?.bus_hinzufuegen(&live, gain);
                Ok(out)
            },
        );
    }
    {
        let (d, st, k, e) = (doc.clone(), state.clone(), stack.clone(), engine.clone());
        seam.register(
            ToolSpec::new(
                "audio.bus.duck.set",
                "Sidechain-Ducking eines Buses (Kiste 7): 'name', 'key' (Bus-Name, leer = aus) sowie 'threshold' (0-1), 'ratio' (1-20, 1 = aus), 'attack_ms' (1-1000), 'release_ms' (10-4000) — auch auf der Live-Schiene",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "key": { "typ": "string" },
                    "threshold": { "typ": "number" },
                    "ratio": { "typ": "number" },
                    "attack_ms": { "typ": "number" },
                    "release_ms": { "typ": "number" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                // Der Key: genannt oder geerbt; leer ist kein Schluessel.
                let heil = {
                    let doc = lock_doc(&d)?;
                    doc.buses
                        .iter()
                        .find(|b| b.name == name)
                        .cloned()
                        .ok_or_else(|| format!("Bus '{name}' existiert nicht"))?
                };
                let key = match args.get("key") {
                    Some(v) => match v.as_str() {
                        Some("") | None => None,
                        Some(k) => Some(k.trim().to_string()),
                    },
                    None => heil.key.clone(),
                };
                if let Some(k) = &key {
                    if k == &name {
                        return Err("Ein Bus darf nicht sein eigener Schluessel sein".into());
                    }
                    let doc = lock_doc(&d)?;
                    if *k != "master"
                        && *k != "hall"
                        && !doc.buses.iter().any(|b| b.name == *k)
                    {
                        return Err(format!("Key-Bus '{k}' fehlt (audio.get zeigt die Busse)"));
                    }
                }
                let zahl = |schluessel: &str, heil: f32| -> f32 {
                    args.get(schluessel)
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(heil)
                };
                let threshold = zahl("threshold", heil.threshold).clamp(0.0, 1.0);
                let ratio = zahl("ratio", heil.ratio).clamp(1.0, 20.0);
                let attack_ms = zahl("attack_ms", heil.attack_ms).clamp(1.0, 1_000.0);
                let release_ms = zahl("release_ms", heil.release_ms).clamp(10.0, 4_000.0);
                let innere = key.clone();
                let live_name = name.clone();
                let out = edit(
                    &d,
                    &st,
                    &k,
                    &format!("Bus '{name}' Ducking"),
                    move |doc| {
                        let b = doc
                            .buses
                            .iter_mut()
                            .find(|b| b.name == name)
                            .ok_or_else(|| format!("Bus '{name}' existiert nicht"))?;
                        b.key = innere.clone();
                        b.threshold = threshold;
                        b.ratio = ratio;
                        b.attack_ms = attack_ms;
                        b.release_ms = release_ms;
                        Ok(json!({
                            "bus": name, "key": b.key, "threshold": b.threshold,
                            "ratio": b.ratio, "attack_ms": b.attack_ms,
                            "release_ms": b.release_ms,
                        }))
                    },
                )?;
                // Kiste 7: dieselbe Bewegung auf der Live-Schiene.
                let live = lock_engine(&e)?.set_bus_duck(
                    &live_name,
                    key.as_deref(),
                    threshold,
                    ratio,
                    attack_ms,
                    release_ms,
                );
                let mut antwort = out;
                if let Some(obj) = antwort.as_object_mut() {
                    obj.insert("live".into(), json!(live));
                }
                Ok(antwort)
            },
        );
    }
    {
        let (d, st, k, e) = (doc.clone(), state.clone(), stack.clone(), engine.clone());
        seam.register(
            ToolSpec::new(
                "audio.bus.gain.set",
                "Bus-Verstarkung setzen: 'name', 'gain' (0..=4) — auch auf der Live-Schiene (Ton-Kit Kiste 5)",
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
                let live = name.clone();
                let out = edit(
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
                )?;
                // Kiste 5: dieselbe Verstarkung auch auf der Live-Schiene.
                lock_engine(&e)?.set_bus_gain(&live, geklemmt(&args, "gain", 1.0, 0.0, 4.0));
                Ok(out)
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "audio.tempo.set",
                "Takt-Dokument setzen: 'bpm' (20-300), 'schlaege' (1-16 pro Takt), 'stufen' (1-16 Rasterstufen pro Schlag) — jedes Feld einzeln andernbar; gibt die Sekunden aus",
                json!({ "typ": "object", "felder": {
                    "bpm": { "typ": "number" },
                    "schlaege": { "typ": "integer" },
                    "stufen": { "typ": "integer" }
                } }),
            ),
            move |args| {
                if args
                    .get("bpm")
                    .or(args.get("schlaege"))
                    .or(args.get("stufen"))
                    .is_none()
                {
                    return Err("kein Takt-Feld gesetzt ('bpm', 'schlaege' oder 'stufen')".into());
                }
                let bpm = args.get("bpm").and_then(|v| v.as_f64()).map(|v| v as f32);
                let schlaege = args.get("schlaege").and_then(|v| v.as_u64()).map(|v| v as u32);
                let stufen = args.get("stufen").and_then(|v| v.as_u64()).map(|v| v as u32);
                edit(
                    &d,
                    &st,
                    &k,
                    "Takt-Dokument geaendert",
                    move |doc| {
                        if let Some(v) = bpm {
                            doc.tempo.bpm = v;
                        }
                        if let Some(v) = schlaege {
                            doc.tempo.schlaege = v;
                        }
                        if let Some(v) = stufen {
                            doc.tempo.stufen = v;
                        }
                        doc.tempo.geklemmt();
                        Ok(doc.tempo.json())
                    },
                )
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "audio.sfx.list",
                "Vorrat des Effekte-Baukastens und die eigenen Rezepte des Dokuments",
            ),
            move |_| {
                let eigene = lock_doc(&d)?
                    .rezepte
                    .iter()
                    .map(|r| r.json())
                    .collect::<Vec<_>>();
                Ok(json!({
                    "vorrat": re_audio::vorrat()
                        .iter()
                        .map(|(name, klang)| json!({"name": name, "klang": klang}))
                        .collect::<Vec<_>>(),
                    "eigene": eigene,
                }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "audio.sfx.set",
                "Klangrezept anlegen oder ändern: 'name' plus Baukasten-Zahlen — 'welle' (saegezahn|rechteck|dreieck), 'ton' (0-1 Ton-Anteil, Rest Rauschen), 'freq' und 'freq_ziel' (Hz, linear gleitend), 'dauer' (0.01-10 s), 'angriff' (s), 'klang' (0-1 Daempfung), 'wanken' und 'wanken_hz' (Schwank), sowie die Stimmung: 'stimmton' (0-1 Autotune-lite) und 'stimmung' (chromatisch|dur|moll|pentatonisch|blues) — jedes Feld einzeln anderbar, alles klemmt, gibt die Hausmass-Zahlen zurück",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "welle": { "typ": "string" },
                    "ton": { "typ": "number" },
                    "freq": { "typ": "number" },
                    "freq_ziel": { "typ": "number" },
                    "dauer": { "typ": "number" },
                    "angriff": { "typ": "number" },
                    "klang": { "typ": "number" },
                    "wanken": { "typ": "number" },
                    "wanken_hz": { "typ": "number" },
                    "stimmton": { "typ": "number" },
                    "stimmung": { "typ": "string" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .trim()
                    .to_string();
                if name.is_empty() {
                    return Err("'name' ist leer".into());
                }
                // Rohe Zahlen: gegeben, oder was das bestehende Rezept
                // traegt, oder Hausmass — die Tuer aendert nur, was sie nennt.
                let heil = lock_doc(&d)?.find_rezept(&name).cloned().unwrap_or_default();
                let welle = match args.get("welle").and_then(|v| v.as_str()) {
                    Some(w) => Welle::parse(w)?,
                    None => Welle::parse(&heil.welle).unwrap_or(Welle::Rechteck),
                };
                let zahl = |key: &str, heil: f32| -> f32 {
                    args.get(key)
                        .and_then(|v| v.as_f64())
                        .map(|v| v as f32)
                        .unwrap_or(heil)
                };
                let roh = [
                    zahl("ton", heil.ton),
                    zahl("freq", heil.freq),
                    zahl("freq_ziel", heil.freq_ziel),
                    zahl("dauer", heil.dauer),
                    zahl("angriff", heil.angriff),
                    zahl("klang", heil.klang),
                    zahl("wanken", heil.wanken),
                    zahl("wanken_hz", heil.wanken_hz),
                ];
                // Die Stimmung (Kiste 7): gegeben oder geerbt; ein
                // unbekannter Name ist ein Fehler, kein Ratespiel.
                let stimmung = match args.get("stimmung").and_then(|v| v.as_str()) {
                    Some(s) => {
                        let gerufen = s.trim().to_lowercase();
                        if re_audio::noten::skala(&gerufen).is_none() {
                            return Err(format!(
                                "Stimmung '{s}' fehlt (eine von: {})",
                                re_audio::noten::SKALEN_NAMEN.join("|")
                            ));
                        }
                        gerufen
                    }
                    None => heil.stimmung.clone(),
                };
                let stimmton = zahl("stimmton", heil.stimmton).clamp(0.0, 1.0);
                let eintrag =
                    SfxRezept::aus_kern(&name, &Rezept::baue(welle, roh).gestimmt(stimmton, {
                        stimmungstafel(&stimmung)
                    }));
                edit(&d, &st, &k, "Klangrezept geaendert", move |doc| {
                    match doc.rezepte.iter_mut().find(|r| r.name == eintrag.name) {
                        Some(alt) => *alt = eintrag.clone(),
                        None => doc.rezepte.push(eintrag.clone()),
                    }
                    Ok(eintrag.json())
                })
            },
        );
    }
    {
        let (d, e) = (doc.clone(), engine.clone());
        seam.register(
            ToolSpec::new(
                "audio.sfx.play",
                "Soundeffekt live anwerfen: 'name' (eigenes Rezept aus 'audio.sfx.set' oder Vorrat: klick, schritt, schlag, explosion, surren, piep, platscher, wischen), optional 'seed', 'gain' (0-4), 'pan' (-1..=1), die Mischpult-Regler (Kiste 5): 'speed' (0.25-4, Tonhoehe und Tempo zugleich), 'hall' (0-1 Hall-Weg), 'bus' (Zielbus-Name, 'audio.get' zeigt die lebendigen), 'verzoegerung' (0-10 s Startversatz) oder 'schlag' (Versatz in Schlaegen gemuenzt vom Takt-Dokument, ueberstimmt 'verzoegerung'), sowie die Kuenste (Kiste 6): 'ruckwaerts' (Schalt), 'echo' (Schalt, mit 'echo_zeit' in Sekunden und 'echo_ruck' 0-1), 'sat' (0-1 Saettigung), 'pass' ('tief' oder 'hoch') mit 'pass_hz' — ohne Geraet stumm, Zahlen wahr; derselbe Same backt bitgleich",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "seed": { "typ": "integer" },
                    "gain": { "typ": "number" },
                    "pan": { "typ": "number" },
                    "speed": { "typ": "number" },
                    "hall": { "typ": "number" },
                    "bus": { "typ": "string" },
                    "verzoegerung": { "typ": "number" },
                    "schlag": { "typ": "number" },
                    "ruckwaerts": { "typ": "boolean" },
                    "echo": { "typ": "boolean" },
                    "echo_zeit": { "typ": "number" },
                    "echo_ruck": { "typ": "number" },
                    "sat": { "typ": "number" },
                    "pass": { "typ": "string" },
                    "pass_hz": { "typ": "number" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let (kern, quelle) = {
                    let doc = lock_doc(&d)?;
                    match doc.find_rezept(&name) {
                        Some(r) => (r.kern(), "eigen"),
                        None => match re_audio::rezept(&name) {
                            Some(r) => (r, "vorrat"),
                            None => {
                                return Err(format!(
                                    "Rezept '{name}' fehlt (audio.sfx.list zeigt den Vorrat)"
                                ))
                            }
                        },
                    }
                };
                let seed = args.get("seed").and_then(|v| v.as_u64()).unwrap_or(7);
                let gain = args
                    .get("gain")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(1.0)
                    .clamp(0.0, 4.0);
                let pan = args
                    .get("pan")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(0.0);
                // Mischpult-Regler (Kiste 5): Muell faellt auf neutral.
                let zahl = |key: &str, heil: f64| -> f64 {
                    args.get(key)
                        .and_then(|v| v.as_f64())
                        .unwrap_or(heil)
                };
                let speed = zahl("speed", 1.0).clamp(0.25, 4.0);
                let hall = zahl("hall", 0.0).clamp(0.0, 1.0);
                // Zielbus: Name auf der Live-Schiene; 'master' ist Standard.
                let bus_name = args
                    .get("bus")
                    .and_then(|v| v.as_str())
                    .unwrap_or("master")
                    .to_string();
                let bus = lock_engine(&e)?
                    .bus_index(&bus_name)
                    .ok_or_else(|| format!("Bus '{bus_name}' fehlt (audio.get zeigt die Busse)"))?;
                // Startversatz: 'schlag' muenzt der Takt des Dokuments in
                // Zeit und ueberstimmt 'verzoegerung'; beides in Rahmen
                // gemuenzt, die werfen als Stille vorlegt.
                let takt_s = {
                    let doc = lock_doc(&d)?;
                    f64::from(doc.tempo.schlag())
                };
                let versatz_s = match args.get("schlag").and_then(|v| v.as_f64()) {
                    Some(b) => b.max(0.0) * takt_s,
                    None => zahl("verzoegerung", 0.0).max(0.0),
                }
                .min(10.0);
                let rate = lock_engine(&e)?.rate();
                let anfang = (versatz_s * rate as f64).round() as usize;
                // Die Kuenste (Kiste 6) reiten auf den gebackenen
                // Rahmen, ehe der Versatz vorlegt: Saettigung, Pass,
                // Echo, Umkehrung — jede bei neutraler Zahl ein
                // Durchlaeufer, also bleibt jederaeltere Ruf bitgleich.
                let sat = zahl("sat", 0.0).clamp(0.0, 1.0) as f32;
                let pass = args
                    .get("pass")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_lowercase();
                let pass_hz = zahl("pass_hz", 1_200.0).clamp(20.0, 20_000.0) as f32;
                let echo_an = args
                    .get("echo")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let echo_zeit = zahl("echo_zeit", 0.18).clamp(0.001, 2.0) as f32;
                let echo_ruck = zahl("echo_ruck", 0.4).clamp(0.0, 0.95) as f32;
                let ruckwaerts_an = args
                    .get("ruckwaerts")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let wellen = {
                    let mut w = kern.backen(seed, rate);
                    w = saettige(w, sat);
                    match pass.as_str() {
                        "tief" => w = tiefpass(w, pass_hz, rate),
                        "hoch" => w = hochpass(w, pass_hz, rate),
                        _ => {}
                    }
                    if echo_an {
                        w = echo(w, echo_zeit, echo_ruck, rate);
                    }
                    if ruckwaerts_an {
                        w = ruckwaerts(w);
                    }
                    w
                };
                let (griff, peak, rahmen) = lock_engine(&e)?.werfen(
                    &name,
                    &wellen,
                    &Wurf {
                        gain,
                        pan,
                        speed: speed as f32,
                        hall: hall as f32,
                        bus,
                        anfang,
                    },
                );
                Ok(json!({
                    "gestartet": name, "quelle": quelle, "stimme": griff,
                    "peak": peak, "rahmen": rahmen, "seed": seed,
                    "speed": speed, "hall": hall, "bus": bus_name,
                    "anfang": anfang, "sat": sat, "pass": pass,
                    "echo": echo_an, "ruckwaerts": ruckwaerts_an,
                }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "audio.event.add",
                "Ereignis anlegen: 'name', 'art' (sinus|sweep|rauschen|saegezahn|rechteck|dreieck), 'freq', 'freq_ziel', 'dauer', 'gain', 'looping', 'bus', 'pan', 'seed', 'note' (Halbton 0-127, ueberstimmt 'freq'), ADSR 'attack', 'decay', 'sustain', 'release' und 'hall' (0-1 Hall-Weg)",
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
                    "seed": { "typ": "integer" },
                    "note": { "typ": "integer" },
                    "attack": { "typ": "number" },
                    "decay": { "typ": "number" },
                    "sustain": { "typ": "number" },
                    "release": { "typ": "number" },
                    "hall": { "typ": "number" }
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
                // Der Zahn ueberstimmt das geschriebene 'freq'.
                let note = halbton_aus(&args);
                let freq = match note {
                    Some(n) => kamm_freq(n),
                    None => freq,
                };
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
                let (attack, decay, sustain, release) = huellkurve_aus(&args);
                let hall = geklemmt(&args, "hall", 0.0, 0.0, 1.0);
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
                        note,
                        attack,
                        decay,
                        sustain,
                        release,
                        hall,
                    });
                    Ok(json!({
                        "ereignis": name, "art": form.as_str(), "dauer": dauer,
                        "freq": freq, "note": note, "hall": hall,
                    }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "audio.event.set",
                "Ereignis-Felder andern: 'name' plus beliebige von 'freq', 'freq_ziel', 'dauer', 'gain', 'looping', 'bus', 'pan', 'seed', 'note' (Halbton 0-127, ueberstimmt 'freq'), 'attack', 'decay', 'sustain', 'release' und 'hall' (0-1 Hall-Weg, Kiste 7)",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "freq": { "typ": "number" },
                    "freq_ziel": { "typ": "number" },
                    "dauer": { "typ": "number" },
                    "gain": { "typ": "number" },
                    "looping": { "typ": "boolean" },
                    "bus": { "typ": "string" },
                    "pan": { "typ": "number" },
                    "seed": { "typ": "integer" },
                    "note": { "typ": "integer" },
                    "attack": { "typ": "number" },
                    "decay": { "typ": "number" },
                    "sustain": { "typ": "number" },
                    "release": { "typ": "number" },
                    "hall": { "typ": "number" }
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
                    // Der Zahn zuletzt: er ueberstimmt ein in derselben
                    // Runde gesetztes 'freq' und bleibt als Zahn stehen.
                    if let Some(n) = halbton_aus(&args) {
                        ev.note = Some(n);
                        ev.freq = kamm_freq(n);
                    }
                    if let Some(v) = args.get("attack").and_then(|v| v.as_f64()) {
                        ev.attack = (v as f32).clamp(0.0, re_audio::wellen::SEK_KAPPE);
                    }
                    if let Some(v) = args.get("decay").and_then(|v| v.as_f64()) {
                        ev.decay = (v as f32).clamp(0.0, re_audio::wellen::SEK_KAPPE);
                    }
                    if let Some(v) = args.get("sustain").and_then(|v| v.as_f64()) {
                        ev.sustain = (v as f32).clamp(0.0, 1.0);
                    }
                    if let Some(v) = args.get("release").and_then(|v| v.as_f64()) {
                        ev.release = (v as f32).clamp(0.0, re_audio::wellen::SEK_KAPPE);
                    }
                    if let Some(v) = args.get("hall").and_then(|v| v.as_f64()) {
                        ev.hall = (v as f32).clamp(0.0, 1.0);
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
                "Aus einer Beschreibung ein Bund Klang-Ereignisse (Musik-Bausteine) erzeugen: die Agentin antwortet mit einem JSON-Feld von Patchen (1..=8) — einer undo-Schritt, benannt name-1..n; optional 'skala' (chromatisch|dur|moll|pentatonisch|blues) rastet Toene ein, 'raster' (Sekunden) rundet Laengen, 'takt_raster' nimmt dafuer die Rasterstufe des Takt-Dokuments",
                json!({ "typ": "object", "felder": {
                    "prompt": { "typ": "string" },
                    "name": { "typ": "string" },
                    "bus": { "typ": "string" },
                    "skala": { "typ": "string" },
                    "raster": { "typ": "number" },
                    "takt_raster": { "typ": "boolean" }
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
                let skala = args
                    .get("skala")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().to_string());
                let raster = args
                    .get("raster")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .filter(|v| v.is_finite() && *v > 0.0);
                // Takt-Reiten (Kiste 3): ohne eigenes 'raster' darf die
                // Tuer die Rasterstufe des Dokument-Takts nehmen.
                let raster = match raster {
                    Some(r) => Some(r),
                    None if args
                        .get("takt_raster")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false) =>
                    {
                        let tempo = lock_doc(&d)?.tempo;
                        Some(tempo.stufe())
                    }
                    None => None,
                };
                // Die Modellstimme erfaehrt, was die Tuer nachher rastet —
                // surprise-freies Komponieren.
                let mut zusatz = String::new();
                if let Some(s) = &skala {
                    zusatz.push_str(&format!(
                        " Halptoene und Frequenzen werden in die Skala '{s}' eingerastet."
                    ));
                }
                if raster.is_some() {
                    zusatz.push_str(" Laengen werden auf das Takt-Raster gerundet.");
                }
                let antwort = ki_sprechen(
                    &pv,
                    &format!(
                        "{PATCH_SYSTEM} Für Musik: antworte mit ein JSON-Feld [..] von 1 bis 8 solcher Objekte.{zusatz}"
                    ),
                    &prompt,
                )?;
                let liste = antwort
                    .as_array()
                    .ok_or("die Modell-Antwort ist kein JSON-Feld")?;
                let buendel = musik_buendel(liste, &basis, &bus, skala.as_deref(), raster)?;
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

    fn ereignis<'a>(get: &'a Value, name: &str) -> &'a Value {
        get["ereignisse"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == json!(name))
            .unwrap_or_else(|| panic!("Ereignis '{name}' nicht im Stand: {get}"))
    }

    #[test]
    fn die_neuen_formen_und_die_adsr_gehen_durch_die_tuer() {
        let ctx = ctx();
        // Alle drei Wellenformen durch die Add-Tuer — gemeldet und
        // zurueckgelesen, auch die Kurve steht im Stand.
        ctx.call(
            "audio.event.add",
            json!({ "name": "zahn", "art": "saegezahn", "freq": 100.0, "dauer": 1.0,
                    "attack": 0.25, "decay": 0.5, "sustain": 0.5, "release": 0.25 }),
        )
        .unwrap();
        ctx.call(
            "audio.event.add",
            json!({ "name": "kant", "art": "rechteck", "freq": 100.0 }),
        )
        .unwrap();
        ctx.call(
            "audio.event.add",
            json!({ "name": "spitz", "art": "dreieck", "freq": 100.0 }),
        )
        .unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert_eq!(ereignis(&get, "zahn")["art"], json!("saegezahn"));
        assert_eq!(ereignis(&get, "kant")["art"], json!("rechteck"));
        assert_eq!(ereignis(&get, "spitz")["art"], json!("dreieck"));
        let kurve = &ereignis(&get, "zahn")["adsr"];
        assert_eq!(
            (
                kurve["attack"].as_f64().unwrap(),
                kurve["decay"].as_f64().unwrap(),
                kurve["sustain"].as_f64().unwrap(),
                kurve["release"].as_f64().unwrap()
            ),
            (0.25, 0.5, 0.5, 0.25)
        );
        // Ohne Felder: die gerade Durchlasse-Kurve.
        let kurve = &ereignis(&get, "kant")["adsr"];
        assert_eq!(
            (
                kurve["attack"].as_f64().unwrap(),
                kurve["decay"].as_f64().unwrap(),
                kurve["sustain"].as_f64().unwrap(),
                kurve["release"].as_f64().unwrap()
            ),
            (0.0, 0.0, 1.0, 0.0)
        );
        // Klemmung an der Tür: Ueberlauf-Sekunden und Ueberlauf-Hallen.
        ctx.call(
            "audio.event.add",
            json!({ "name": "riesig", "art": "sinus", "attack": 99.0, "sustain": 4.0 }),
        )
        .unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        let kurve = &ereignis(&get, "riesig")["adsr"];
        assert_eq!(kurve["attack"].as_f64().unwrap(), 10.0);
        assert_eq!(kurve["sustain"].as_f64().unwrap(), 1.0);
        // Und das Setzen formt nach: die Senke nimmt, was die Quelle gab.
        // Messstelle auf dem Achtel 0.125 — in f32 wie JSON exakt.
        ctx.call(
            "audio.event.set",
            json!({ "name": "kant", "attack": 0.125, "release": -2.0 }),
        )
        .unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        let kurve = &ereignis(&get, "kant")["adsr"];
        assert_eq!(kurve["attack"].as_f64().unwrap(), 0.125);
        assert_eq!(kurve["release"].as_f64().unwrap(), 0.0);
    }

    #[test]
    fn der_patch_kennt_form_und_kurve() {
        let e = patch_zu_event(
            "ki",
            &json!({ "art": "dreieck", "freq": 220.0,
                     "attack": 99.0, "decay": -1.0, "sustain": 0.4, "release": 2.0 }),
            5,
        )
        .unwrap();
        assert_eq!(e.form, SoundForm::Dreieck);
        assert_eq!(
            (e.attack, e.decay, e.sustain, e.release),
            (10.0, 0.0, 0.4, 2.0)
        );
        // Altbau-Patch ohne die vier Felder: Durchlasse-Kurve.
        let alt = patch_zu_event("alt", &json!({ "art": "sinus" }), 1).unwrap();
        assert!(alt.huellkurve().eben());
        // Fremde Felder bleiben beim Namen genannt — auch alte Kandidaten.
        assert!(
            patch_zu_event("x", &json!({ "art": "sinus", "huelle": 0.5 }), 1)
                .unwrap_err()
                .contains("huelle")
        );
    }

    #[test]
    fn altpapier_faellt_in_die_durchlasse_kurve_zurueck() {
        // Ein Dokumentblatt von vor der Kurve: keine vier Felder im
        // JSON — beim Laden Durchlasse-Werte, und die Synthese bleibt
        // bitgleich dem alten Pfad (Rampe statt Kurve).
        let alt: SoundEvent = serde_json::from_str(
            r#"{"name":"alt","form":"sinus","freq":440.0,"freq_ziel":440.0,
               "dauer":0.5,"gain":1.0,"looping":false,"bus":"master","pan":0.0,"seed":3}"#,
        )
        .unwrap();
        assert_eq!(
            (alt.attack, alt.decay, alt.sustain, alt.release),
            (0.0, 0.0, 1.0, 0.0)
        );
        assert!(alt.huellkurve().eben());
        let wie_neu = SoundEvent {
            name: "alt".into(),
            form: SoundForm::Sinus,
            freq: 440.0,
            freq_ziel: 440.0,
            dauer: 0.5,
            gain: 1.0,
            looping: false,
            bus: "master".into(),
            pan: 0.0,
            seed: 3,
            note: None,
            attack: 0.0,
            decay: 0.0,
            sustain: 1.0,
            release: 0.0,
            hall: 0.0,
        };
        let a: Vec<u32> = synthetisiere(&alt, 44100)
            .iter()
            .map(|v| v.to_bits())
            .collect();
        let b: Vec<u32> = synthetisiere(&wie_neu, 44100)
            .iter()
            .map(|v| v.to_bits())
            .collect();
        assert_eq!(a, b, "Altpapier darf nicht anders klingen");
        assert_eq!(a[0], 0.0f32.to_bits(), "Randblende steht noch");
    }

    #[test]
    fn wellen_formen_mischen_bitgleich_und_im_rahmen() {
        let base = SoundEvent {
            name: "welle".into(),
            form: SoundForm::Rechteck,
            freq: 440.0,
            freq_ziel: 440.0,
            dauer: 0.5,
            gain: 1.0,
            looping: false,
            bus: "master".into(),
            pan: 0.0,
            seed: 1,
            note: None,
            attack: 0.05,
            decay: 0.1,
            sustain: 0.6,
            release: 0.2,
            hall: 0.0,
        };
        let a: Vec<u32> = synthetisiere(&base, 44100)
            .iter()
            .map(|v| v.to_bits())
            .collect();
        let b: Vec<u32> = synthetisiere(&base, 44100)
            .iter()
            .map(|v| v.to_bits())
            .collect();
        assert_eq!(a, b, "derselbe Ton meldete zwei Wahrheiten");
        let aus = synthetisiere(&base, 44100);
        assert!(
            aus.iter().all(|v| v.abs() <= 0.25 + 1.0e-7),
            "Rahmen 0.25 haelt"
        );
        assert!(aus[0].abs() < 1.0e-6, "die Kurve schwillt an, kein Klick");
        assert!(aus[aus.len() - 1].abs() < 1.0e-3, "die Kurve verklingt");
        // Der Kern darunter: dieselben Punkte, die `wellen::ton` baut —
        // die Tür scalaert sie nur auf 0.25.
        let dreieck = SoundEvent {
            form: SoundForm::Dreieck,
            ..base.clone()
        };
        let kern = re_audio::wellen::ton(
            re_audio::Welle::Dreieck,
            base.freq,
            &base.huellkurve(),
            base.dauer,
            44100,
        );
        assert!(
            synthetisiere(&dreieck, 44100)
                .iter()
                .zip(&kern)
                .all(|(v, k)| (v * 4.0 - k).abs() <= 1.0e-7),
            "die Tür baut einen anderen Ton als der Kern"
        );
    }

    #[test]
    fn der_patch_kennt_den_kamm() {
        // Der Zahn ueberstimmt das geschriebene freq — melodiöse Wahrheit.
        let e = patch_zu_event(
            "ki",
            &json!({ "art": "sinus", "note": 69, "freq": 100.0 }),
            1,
        )
        .unwrap();
        assert_eq!(e.note, Some(69));
        assert_eq!(e.freq, 440.0);
        // Float-Glueck wird gerundet, Ueberlauf klemmt auf den Randzahn.
        let e = patch_zu_event("ki", &json!({ "art": "sinus", "note": 60.4 }), 1).unwrap();
        assert_eq!(e.note, Some(60));
        assert!((e.freq - 261.6256).abs() < 0.01, "middle C: {}", e.freq);
        let e = patch_zu_event("ki", &json!({ "art": "sinus", "note": 9999 }), 1).unwrap();
        assert_eq!(e.note, Some(127));
        // Ohne Zahn: alles beim Alten, freq gilt wie bisher.
        let alt = patch_zu_event("alt", &json!({ "art": "sinus", "freq": 300.0 }), 1).unwrap();
        assert_eq!(alt.note, None);
        assert_eq!(alt.freq, 300.0);
    }

    #[test]
    fn die_tueren_setzen_den_zahn() {
        let ctx = ctx();
        ctx.call(
            "audio.event.add",
            json!({ "name": "kamm", "art": "sinus", "note": 69, "freq": 100.0 }),
        )
        .unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        let kamm = ereignis(&get, "kamm");
        assert_eq!(kamm["note"], json!(69));
        assert_eq!(kamm["freq"].as_f64().unwrap(), 440.0);
        // Nachsetzen: eine Oktave hoeher, der Zahn bleibt stehen.
        ctx.call("audio.event.set", json!({ "name": "kamm", "note": 81 }))
            .unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert_eq!(ereignis(&get, "kamm")["freq"].as_f64().unwrap(), 880.0);
        assert_eq!(ereignis(&get, "kamm")["note"], json!(81));
        // Der Kammerton-Punkt ohne Zahn: null, nicht 69.
        ctx.call(
            "audio.event.add",
            json!({ "name": "frei", "art": "sinus", "freq": 123.0 }),
        )
        .unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert!(ereignis(&get, "frei")["note"].is_null());
        assert_eq!(ereignis(&get, "frei")["freq"].as_f64().unwrap(), 123.0);
        // Undo nimmt den Zahn wieder mit fort — drei Schritte, drei zurueck.
        ctx.call("editor.undo", json!({})).unwrap();
        ctx.call("editor.undo", json!({})).unwrap();
        ctx.call("editor.undo", json!({})).unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert!(get["ereignisse"].as_array().unwrap().is_empty());
    }

    #[test]
    fn das_musikbuendel_snapped_und_rastert() {
        let liste = vec![
            json!({ "art": "saegezahn", "note": 63, "dauer": 0.6 }),
            json!({ "art": "sinus", "freq": 300.0, "dauer": 0.2 }),
        ];
        let b = musik_buendel(&liste, "lied", "master", Some("dur"), Some(0.25)).unwrap();
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].name, "lied-1");
        assert_eq!(
            b[0].note,
            Some(62),
            "D# rastet zu C# (Gleichstand abwaerts)"
        );
        assert_eq!(b[1].note, Some(62), "300 Hz finden den naechsten Zahn");
        assert!((b[0].freq - re_audio::note_hz(62)).abs() < 1.0e-6);
        assert_eq!(b[0].dauer, 0.5, "das Raster hobelt auf Viertelstufen");
        assert_eq!(b[1].dauer, 0.25);
        assert_eq!(b[0].bus, "master");
        // Unbekannte Skala wird beim Namen genannt; Muell-Zahlen bleiben weg.
        let err = musik_buendel(&liste, "x", "master", Some("maulorgel"), None).unwrap_err();
        assert!(err.contains("maulorgel"), "{err}");
        assert!(musik_buendel(&[], "x", "master", None, None).is_err());
        // Ohne Skala und Raster bleibt jeder Ton, wie er kam.
        let b = musik_buendel(&liste, "x", "sfx", None, None).unwrap();
        assert_eq!(b[0].note, Some(63));
        assert_eq!(b[0].dauer, 0.6);
        assert_eq!(b[1].note, None);
        assert_eq!(b[1].freq, 300.0);
        assert_eq!(b[0].bus, "sfx");
    }

    #[test]
    fn das_takt_dokument_atmet_durch_die_tuer() {
        let ctx = ctx();
        // Frische Zelle: das Haus atmet 120/4/4 — halbe Schlaege,
        // achtel-Achtel-Stufen, zwei Sekunden pro Takt.
        let get = ctx.call("audio.get", json!({})).unwrap();
        let tempo = &get["tempo"];
        assert_eq!(tempo["bpm"].as_f64().unwrap(), 120.0);
        assert_eq!(tempo["schlaege"].as_u64().unwrap(), 4);
        assert_eq!(tempo["stufen"].as_u64().unwrap(), 4);
        assert_eq!(tempo["schlag"].as_f64().unwrap(), 0.5);
        assert_eq!(tempo["stufe"].as_f64().unwrap(), 0.125);
        assert_eq!(tempo["laenge"].as_f64().unwrap(), 2.0);
        // Umbauen: 100 bpm und halbierte Stufen — 0,6 s pro Schlag,
        // 0,3 s pro Stufe; das unberuehrte Feld bleibt stehen.
        let out = ctx
            .call("audio.tempo.set", json!({ "bpm": 100.0, "stufen": 2 }))
            .unwrap();
        assert_eq!(out["schlaege"].as_u64().unwrap(), 4);
        assert!((out["schlag"].as_f64().unwrap() - 0.6).abs() < 1.0e-6);
        assert!((out["stufe"].as_f64().unwrap() - 0.3).abs() < 1.0e-6);
        // Klemmung: ueber die Welt_atmung hinaus gibt es nur Randwerte.
        let out = ctx.call("audio.tempo.set", json!({ "bpm": 1e9 })).unwrap();
        assert_eq!(out["bpm"].as_f64().unwrap(), 300.0);
        let out = ctx
            .call("audio.tempo.set", json!({ "schlaege": 0 }))
            .unwrap();
        assert_eq!(out["schlaege"].as_u64().unwrap(), 1);
        // Ein leeres Buendel baut nichts um — es meldet nur.
        assert!(ctx.call("audio.tempo.set", json!({})).is_err());
        // Undo nimmt jeden Tritt zurueck — drei Tritte, drei zurueck.
        for _ in 0..3 {
            ctx.call("editor.undo", json!({})).unwrap();
        }
        let get = ctx.call("audio.get", json!({})).unwrap();
        assert_eq!(get["tempo"]["bpm"].as_f64().unwrap(), 120.0);
        assert_eq!(get["tempo"]["schlaege"].as_u64().unwrap(), 4);
        assert_eq!(get["tempo"]["stufen"].as_u64().unwrap(), 4);
        // Altpapier ohne Takt-Fall faellt in die Hausatmung zurueck.
        let alt: AudioDoc = serde_json::from_value(json!({ "buses": [], "events": [] })).unwrap();
        assert_eq!(alt.tempo, Tempo::default());
    }

    #[test]
    fn die_effekt_bank_klingt_aus_dem_vorrat() {
        let ctx = ctx();
        // Die Bank zeigt acht Rezepte und (noch) keine eigenen.
        let liste = ctx.call("audio.sfx.list", json!({})).unwrap();
        assert_eq!(liste["vorrat"].as_array().unwrap().len(), 8);
        assert!(liste["eigene"].as_array().unwrap().is_empty());
        // Aus dem Vorrat werfen: Zahlen wahr, auch ohne Geraet.
        let klang = ctx
            .call("audio.sfx.play", json!({ "name": "klick" }))
            .unwrap();
        assert_eq!(klang["quelle"], json!("vorrat"));
        assert!(klang["rahmen"].as_u64().unwrap() > 0);
        assert!(klang["peak"].as_f64().unwrap() > 0.1, "{klang}");
        // Derselbe Same backt bitgleich — die Bank wuerfelt nicht zweimal.
        let wieder = ctx
            .call("audio.sfx.play", json!({ "name": "klick" }))
            .unwrap();
        assert_eq!(klang["peak"], wieder["peak"]);
        assert_eq!(klang["rahmen"], wieder["rahmen"]);
        // Eine andere Saat wuerfelt hoerenwert anders (Rausch-Rezept).
        let fremd = ctx
            .call("audio.sfx.play", json!({ "name": "wischen", "seed": 99 }))
            .unwrap();
        assert_ne!(
            fremd["peak"],
            ctx.call("audio.sfx.play", json!({ "name": "wischen", "seed": 7 }))
                .unwrap()["peak"]
        );
        // Erfundene Namen backt nicht — die Bank nennt den Weg.
        let fehler = ctx
            .call("audio.sfx.play", json!({ "name": "maulorgel" }))
            .unwrap_err();
        assert!(fehler.contains("audio.sfx.list"), "{fehler}");
        // Das Spiel darf die Stimme wieder einfangen.
        assert_eq!(
            ctx.call("audio.stop", json!({ "name": "klick" })).unwrap()["gestoppt"],
            json!(2)
        );
    }

    #[test]
    fn eigene_rezepte_wandern_mit_dokument_undo_und_tuer() {
        let ctx = ctx();
        // Muell durch die Tuer wird Hausmass: jede Zahl klemmt.
        let out = ctx
            .call(
                "audio.sfx.set",
                json!({
                    "name": "donner", "welle": "saegezahn", "ton": 5.0,
                    "freq": -9000.0, "freq_ziel": 90000.0, "dauer": 2.0,
                    "klang": 4.0, "wanken_hz": -7.0,
                }),
            )
            .unwrap();
        assert_eq!(out["ton"].as_f64().unwrap(), 1.0);
        assert_eq!(out["freq"].as_f64().unwrap(), 1.0);
        assert_eq!(out["freq_ziel"].as_f64().unwrap(), 20000.0);
        assert_eq!(out["klang"].as_f64().unwrap(), 1.0);
        assert_eq!(out["wanken_hz"].as_f64().unwrap(), 0.0);
        // Das Dokument traegt das Rezept — die Bank zeigt es unter eigenen.
        assert_eq!(
            ctx.call("audio.get", json!({})).unwrap()["rezepte"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            ctx.call("audio.sfx.list", json!({})).unwrap()["eigene"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        // Teilen wie der Vorrat ruft, und nur das genannte Feld wandert.
        let klang = ctx
            .call("audio.sfx.play", json!({ "name": "donner" }))
            .unwrap();
        assert_eq!(klang["quelle"], json!("eigen"));
        assert!(klang["peak"].as_f64().unwrap() > 0.1, "{klang}");
        let out = ctx
            .call("audio.sfx.set", json!({ "name": "donner", "freq": 60.0 }))
            .unwrap();
        assert_eq!(out["freq"].as_f64().unwrap(), 60.0);
        assert_eq!(out["freq_ziel"].as_f64().unwrap(), 20000.0);
        assert_eq!(out["dauer"].as_f64().unwrap(), 2.0);
        // Eine unbekannte Welle wird genannt, bevor nichts angefasst wird.
        assert!(ctx
            .call(
                "audio.sfx.set",
                json!({ "name": "x", "welle": "maulorgel" })
            )
            .is_err());
        // Undo nimmt beide Tritte zurueck — das Dokument wird heil.
        ctx.call("editor.undo", json!({})).unwrap();
        ctx.call("editor.undo", json!({})).unwrap();
        assert!(ctx.call("audio.get", json!({})).unwrap()["rezepte"]
            .as_array()
            .unwrap()
            .is_empty());
        assert!(ctx
            .call("audio.sfx.play", json!({ "name": "donner" }))
            .is_err());
        // Altpapier ohne Rezepte-Feld bleibt leer.
        let alt: AudioDoc = serde_json::from_value(json!({ "buses": [], "events": [] })).unwrap();
        assert!(alt.rezepte.is_empty());
    }

    #[test]
    fn mischpult_regler_gehen_durch_die_tuer() {
        let ctx = ctx();
        // Bus auf der Live-Schiene: bus.add spiegelt ihn, audio.get
        // zeigt ihn lebendig — samt dem Hall-Bus, der von Boot an wohnt.
        ctx.call("audio.bus.add", json!({ "name": "drum" }))
            .unwrap();
        let get = ctx.call("audio.get", json!({})).unwrap();
        let lebendig: Vec<&str> = get["busse_lebendig"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap_or_default())
            .collect();
        assert!(
            lebendig.contains(&"hall"),
            "der Hall-Bus wohnt von Boot an: {lebendig:?}"
        );
        assert!(
            lebendig.contains(&"drum"),
            "die Tuer spiegelt den Bus: {lebendig:?}"
        );
        // 'hall' ist reserviert — niemand darf dem Raum den Bus wegnehmen.
        assert!(ctx
            .call("audio.bus.add", json!({ "name": "hall" }))
            .is_err());
        // Reglerreihe durch die Tür: speed, hall, bus, Versatz — die
        // Tür meldet jede Zahl zurück, die Stimme läuft.
        let klang = ctx
            .call(
                "audio.sfx.play",
                json!({ "name": "klick", "speed": 2.0, "hall": 0.5,
                        "bus": "drum", "verzoegerung": 0.5 }),
            )
            .unwrap();
        assert_eq!(klang["speed"], json!(2.0));
        assert_eq!(klang["hall"], json!(0.5));
        assert_eq!(klang["bus"], json!("drum"));
        assert_eq!(klang["anfang"], json!(24000), "0.5 s bei 48 kHz");
        assert!(klang["peak"].as_f64().unwrap() > 0.1, "{klang}");
        assert!(ctx.call("audio.get", json!({})).unwrap()["laufende"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "klick"));
        // Erfundener Bus: die Tür lehnt ab und nennt den Weg.
        let fehler = ctx
            .call(
                "audio.sfx.play",
                json!({ "name": "klick", "bus": "maulklang" }),
            )
            .unwrap_err();
        assert!(fehler.contains("audio.get"), "{fehler}");
        // Müll klemmt: speed 100 wird 4, hall 4 wird volle Breite.
        let klemm = ctx
            .call(
                "audio.sfx.play",
                json!({ "name": "klick", "speed": 100.0, "hall": 4.0 }),
            )
            .unwrap();
        assert_eq!(klemm["speed"], json!(4.0));
        assert_eq!(klemm["hall"], json!(1.0));
    }

    #[test]
    fn schlag_muenzt_den_versatz_aufs_takt_dokument() {
        let ctx = ctx();
        // Haus-Tempo 120: Schlag = 0,5 s — zwei Schläge sind 48000 Rahmen.
        ctx.call("audio.tempo.set", json!({ "bpm": 120.0 }))
            .unwrap();
        let klang = ctx
            .call("audio.sfx.play", json!({ "name": "klick", "schlag": 2.0 }))
            .unwrap();
        assert_eq!(klang["anfang"], json!(48000));
        // Schnelleres Tempo, kürzerer Weg: 240 bpm → Schlag = 0,25 s.
        ctx.call("audio.tempo.set", json!({ "bpm": 240.0 }))
            .unwrap();
        let schnell = ctx
            .call("audio.sfx.play", json!({ "name": "klick", "schlag": 2.0 }))
            .unwrap();
        assert_eq!(schnell["anfang"], json!(24000));
        // 'schlag' überstimmt 'verzoegerung' — der Taktstock gilt vor
        // der Stoppuhr; die Rahmen zählen den Versatz mit (die Stimme
        // lebt länger).
        let zweier = ctx
            .call(
                "audio.sfx.play",
                json!({ "name": "klick", "schlag": 1.0, "verzoegerung": 9.0 }),
            )
            .unwrap();
        assert_eq!(zweier["anfang"], json!(12000));
        assert!(zweier["rahmen"].as_u64().unwrap() > 12000);
    }

    #[test]
    fn die_kuenste_gehen_durch_die_tuer_und_sind_neutral_wahr_los() {
        let ctx = ctx();
        let trocken = ctx
            .call("audio.sfx.play", json!({ "name": "piep", "seed": 3 }))
            .unwrap();
        // Alle Kuenste in neutraler Stellung: Rahmenlaenge und Peak
        // muessen bitgenau dieselben bleiben wie ohne Ruf.
        let neutral = ctx
            .call(
                "audio.sfx.play",
                json!({ "name": "piep", "seed": 3, "sat": 0.0, "pass": "",
                        "echo": false, "ruckwaerts": false }),
            )
            .unwrap();
        assert_eq!(neutral["rahmen"], trocken["rahmen"]);
        assert_eq!(neutral["peak"], trocken["peak"]);
        assert_eq!(neutral["echo"], json!(false));
        assert_eq!(neutral["pass"], json!(""));
        // Echo: der Schwanz traegt Raeume dazu, der Peak bleibt heil.
        let nass = ctx
            .call(
                "audio.sfx.play",
                json!({ "name": "piep", "seed": 3, "echo": true,
                        "echo_zeit": 0.05, "echo_ruck": 0.6 }),
            )
            .unwrap();
        assert!(nass["rahmen"].as_u64().unwrap() > trocken["rahmen"].as_u64().unwrap());
        assert!(nass["peak"].as_f64().unwrap() <= 1.0);
        // Pass und Saettigung melden ihre Zahlen zurueck und klemmen.
        let dunkel = ctx
            .call(
                "audio.sfx.play",
                json!({ "name": "schlag", "sat": 9.0, "pass": "tief", "pass_hz": 4000.0 }),
            )
            .unwrap();
        assert_eq!(dunkel["sat"], json!(1.0));
        assert_eq!(dunkel["pass"], json!("tief"));
        // Umgekehrter Klang: die Tuer meldet die umgekehrte Huelse —
        // der Peak bleibt derselbe (Umkehrung aendert keine Menge),
        // aber die Rahmenzahl bleibt gleich und der Weg hoert sich
        // anders an; das Kern-Tor in effekte.rs prueft die Ordnung.
        let verkehrt = ctx
            .call(
                "audio.sfx.play",
                json!({ "name": "schlag", "seed": 5, "ruckwaerts": true }),
            )
            .unwrap();
        let gerade = ctx
            .call("audio.sfx.play", json!({ "name": "schlag", "seed": 5 }))
            .unwrap();
        assert_eq!(verkehrt["rahmen"], gerade["rahmen"]);
        assert_eq!(
            verkehrt["peak"], gerade["peak"],
            "die Umkehrung staucht nicht"
        );
    }

    #[test]
    fn die_stimmung_reist_durch_die_tuer() {
        let ctx = ctx();
        let out = ctx
            .call(
                "audio.sfx.set",
                json!({ "name": "lied", "welle": "saegezahn", "freq": 437.0,
                        "freq_ziel": 437.0, "dauer": 0.25,
                        "stimmton": 3.0, "stimmung": "Dur" }),
            )
            .unwrap();
        // Der Stimmton klemmt auf die volle Breite, die Stimmung wird
        // hausmassig klein geschrieben.
        assert_eq!(out["stimmton"].as_f64().unwrap(), 1.0, "{out}");
        assert_eq!(out["stimmung"], json!("dur"));
        // Das Dokument traegt beides — audio.get zeigt dieselbe Wahrheit.
        let get = ctx.call("audio.get", json!({})).unwrap();
        let eigen = &get["rezepte"].as_array().unwrap()[0];
        assert_eq!(eigen["stimmton"].as_f64().unwrap(), 1.0);
        assert_eq!(eigen["stimmung"], json!("dur"));
        // Ein erfundener Name wird beim Namen genannt, nichts wandert.
        assert!(ctx
            .call(
                "audio.sfx.set",
                json!({ "name": "lied", "stimmung": "maulorgel" })
            )
            .is_err());
        // Der Rast selbst: 437 Hz mit vollem Stimmton backt bitgleich wie
        // die rein gerufene 440; halb gerast steht sie noch daneben.
        let rezept = |freq: f32, stimmton: f32| SfxRezept {
            name: "t".into(),
            welle: "saegezahn".into(),
            freq,
            freq_ziel: freq,
            dauer: 0.25,
            stimmton,
            stimmung: "chromatisch".into(),
            ..Default::default()
        };
        assert_eq!(
            rezept(437.0, 1.0).kern().backen(7, 48_000),
            rezept(440.0, 0.0).kern().backen(7, 48_000),
            "437 rastet auf die 440"
        );
        assert_ne!(
            rezept(437.0, 0.5).kern().backen(7, 48_000),
            rezept(440.0, 0.0).kern().backen(7, 48_000),
            "ein halber Stimmton steht noch schief"
        );
        // Altbau ohne die beiden Felder bleibt frei und chromatisch.
        let alt: SfxRezept = serde_json::from_value(json!({
            "name": "alt", "welle": "saegezahn", "ton": 1.0, "freq": 437.0,
            "freq_ziel": 437.0, "dauer": 0.25, "angriff": 0.0, "klang": 0.0,
            "wanken": 0.0, "wanken_hz": 0.0
        }))
        .unwrap();
        assert_eq!(alt.stimmton, 0.0);
        assert_eq!(alt.stimmung, "chromatisch");
    }

    #[test]
    fn ein_ereignis_findet_den_raum() {
        // Ein kurzer Schlag plus ein stummer Atmer, der die Zelle offen
        // haelt: ohne Hall-Weg bleibt nach dem Schlag Stille, mit vollem
        // Weg klingt der Raum bis zum Ende nach.
        let zelle = |hall: f32| -> AudioDoc {
            let schlag = patch_zu_event(
                "schlag",
                &json!({ "art": "saegezahn", "freq": 220.0, "dauer": 0.25, "hall": hall }),
                1,
            )
            .unwrap();
            let atmer = patch_zu_event(
                "atmer",
                &json!({ "art": "sinus", "freq": 110.0, "dauer": 2.0, "gain": 0.0 }),
                2,
            )
            .unwrap();
            AudioDoc {
                buses: Vec::new(),
                events: vec![schlag, atmer],
                tempo: Tempo::default(),
                rezepte: Vec::new(),
            }
        };
        let rate = 22_050;
        let (stats_trocken, trocken) = mischen(&zelle(0.0), rate).unwrap();
        let (stats_nass, nass) = mischen(&zelle(0.9), rate).unwrap();
        assert_eq!(trocken.len(), nass.len());
        assert!(nass.iter().all(|v| v.abs() <= 1.0), "der Master klemmt");
        // Der Puffer liegt verschachtelt (Frame fuer Frame) da — das
        // Fenster wird rahmenweise geschnitten, nicht nach Abstoessen.
        let kanal = nass.len() / stats_nass.rahmen;
        let schwanz = |w: &[f32]| -> f32 {
            let a = (0.4 * rate as f32) as usize * kanal;
            w[a..].iter().map(|v| v * v).sum::<f32>()
        };
        assert_eq!(schwanz(&trocken), 0.0, "ohne Hall bleibt der Schwanz still");
        assert!(schwanz(&nass) > 0.0, "der Raum klingt nach");
        assert!(stats_trocken.peak > 0.0);
        // Altbau ohne hall-Feld mischt bitgleich trocken — die Alterung
        // bleibt, wie sie gerufen war.
        let mut papier = serde_json::to_value(zelle(0.0)).unwrap();
        for e in papier["events"].as_array_mut().unwrap() {
            e.as_object_mut().unwrap().remove("hall");
        }
        let alt: AudioDoc = serde_json::from_value(papier).unwrap();
        assert_eq!(alt.events[0].hall, 0.0);
        let (_, wie_neu) = mischen(&alt, rate).unwrap();
        assert_eq!(
            wie_neu.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            trocken.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            "ein Dokument ohne hall-Feld mischt bitgleich"
        );
    }

    #[test]
    fn die_schiene_duckt_den_ton() {
        // Ein lauter Schlag auf Master, dahinter ein Ton auf eigener
        // Schiene: mit Sidechain sinkt der Ton, ohne Schluessel steht er.
        let zelle = |schluessel: Option<&str>| -> AudioDoc {
            let schlag = patch_zu_event(
                "schlag",
                &json!({ "art": "saegezahn", "freq": 90.0, "dauer": 0.3 }),
                1,
            )
            .unwrap();
            let mut ton = patch_zu_event(
                "ton",
                &json!({ "art": "sinus", "freq": 300.0, "dauer": 2.0 }),
                2,
            )
            .unwrap();
            ton.bus = "mus".into();
            ton.gain = 0.5;
            AudioDoc {
                buses: vec![AudioBus {
                    name: "mus".into(),
                    gain: 1.0,
                    key: schluessel.map(str::to_string),
                    threshold: 0.1,
                    ratio: 8.0,
                    attack_ms: 5.0,
                    release_ms: 1_000.0,
                }],
                events: vec![schlag, ton],
                tempo: Tempo::default(),
                rezepte: Vec::new(),
            }
        };
        let rate = 22_050;
        let (stats_frei, frei) = mischen(&zelle(None), rate).unwrap();
        let (_, geduckt) = mischen(&zelle(Some("master")), rate).unwrap();
        let kanal = frei.len() / stats_frei.rahmen;
        let menge = |w: &[f32]| -> f32 {
            let a = (0.5 * rate as f32) as usize * kanal;
            let b = ((1_9 * rate / 10) as usize) * kanal;
            w[a..b].iter().map(|v| v * v).sum::<f32>()
        };
        assert!(menge(&frei) > 0.0, "der Ton laeuft");
        assert!(
            menge(&geduckt) < menge(&frei),
            "der Schluessel hebt den Ton nicht"
        );
    }

    #[test]
    fn die_duck_tuer_spiegelt_auf_die_schiene() {
        let ctx = ctx();
        ctx.call("audio.bus.add", json!({ "name": "mus" })).unwrap();
        let aus = ctx
            .call(
                "audio.bus.duck.set",
                json!({ "name": "mus", "key": "master", "threshold": 0.2,
                        "ratio": 8.0, "attack_ms": 5.0, "release_ms": 500.0 }),
            )
            .unwrap();
        assert_eq!(aus["key"], json!("master"));
        assert_eq!(aus["ratio"].as_f64().unwrap(), 8.0);
        assert_eq!(aus["live"], json!(true), "die Live-Schiene ist mitgegangen");
        // audio.get meldet das Ducking bei der Schiene.
        let bus_von = |ctx: &EditorContext| -> Value {
            let get = ctx.call("audio.get", json!({})).unwrap();
            get["busse"]
                .as_array()
                .unwrap()
                .iter()
                .find(|b| b["name"] == json!("mus"))
                .cloned()
                .unwrap()
        };
        assert_eq!(bus_von(&ctx)["ducking"]["key"], json!("master"));
        // Zwei Absagen: niemand ist sein eigener Schluessel, und ein
        // erfundener Name wird genannt.
        assert!(ctx
            .call("audio.bus.duck.set", json!({ "name": "mus", "key": "mus" }))
            .is_err());
        assert!(ctx
            .call(
                "audio.bus.duck.set",
                json!({ "name": "mus", "key": "keller" })
            )
            .is_err());
        // Muell klemmt: Ratio 0 wird 1 (aus), Attack 0 wird 1 ms.
        let aus = ctx
            .call(
                "audio.bus.duck.set",
                json!({ "name": "mus", "ratio": 0.0, "attack_ms": 0.0,
                        "release_ms": 0.0, "threshold": 9.0 }),
            )
            .unwrap();
        assert_eq!(aus["ratio"].as_f64().unwrap(), 1.0);
        assert_eq!(aus["attack_ms"].as_f64().unwrap(), 1.0);
        assert_eq!(aus["release_ms"].as_f64().unwrap(), 10.0);
        assert_eq!(aus["threshold"].as_f64().unwrap(), 1.0);
        // Ein leerer Key macht die Schiene still.
        let aus = ctx
            .call("audio.bus.duck.set", json!({ "name": "mus", "key": "" }))
            .unwrap();
        assert_eq!(aus["key"], Value::Null);
        assert_eq!(bus_von(&ctx)["ducking"], Value::Null);
        // Undo tritt die Historie Schritt fuer Schritt zurueck: erst das
        // Leeren, dann das Klemmen, dann der erste Tritt — danach ist die
        // Schiene wieder ohne Schluessel. Die Live-Schiene behaelt jeden
        // Stand ehrlich, wie bei 'audio.bus.add' (Kiste 5).
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(bus_von(&ctx)["ducking"]["key"], json!("master"));
        ctx.call("editor.undo", json!({})).unwrap();
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(bus_von(&ctx)["ducking"], Value::Null);
        // Altbau ohne die Ducking-Felder duckt nicht.
        let alt: AudioBus = serde_json::from_value(json!({ "name": "alt", "gain": 0.5 })).unwrap();
        assert_eq!(alt.key, None);
        assert_eq!(alt.ratio, 1.0);
        assert_eq!(alt.threshold, 0.5);
        assert_eq!(alt.attack_ms, 20.0);
    }
}
