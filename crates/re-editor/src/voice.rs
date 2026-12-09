//! KI-Stimmen (M11 Stimmen-Kasten): Sprachausgabe ueber einen von
//! Menschenhand konfigurierten Endpunkt, NPC-Dialog ueber den Provider der
//! Agentin (Budget- und Sicherheitsstufe) und Lipsync-Kurven, die in
//! Animations-Clips zurueckgeschrieben werden. Plan: `docs/roadmap.md`
//! (AI voices); Provider-Vertrag nach ADR-0004 — die Engine bringt kein
//! Stimmmodell mit, sie spricht mit einem Endpunkt.
//!
//! Die Schiene ist von Anfang an auf Material-Eingang gebaut:
//! [`StimmKern::wandle`] ist der Platz, an dem die Aufnahme-Umwandlung
//! (Mikrofon-Box) andockt — die Tür `voice.convert` steht seitdem, ohne
//! dass eine Tür umgebaut werden musste. Beide Kerne sagen die Wandlung
//! selbst noch ehrlich ab, bis ein Konversions-Endpunkt gesetzt ist.
//!
//! Der lokale Referenzkern ist deterministisch und netzfrei: gleicher
//! Text, gleiche Stimme, gleiches PCM. Er ist Hoerprobe und Testboden,
//! nicht das Endprodukt — echte Sprachausgabe liefert der Netz-Kern ueber
//! denselben HTTP-Transport wie die Agentin (`/v1/audio/speech`).
//!
//! Wiedergabe laeuft durch denselben Strome-Pfad wie die M8-KI-Stimmen:
//! PCM in den [`re_audio::VoiceStream`]-Ring, der Mixer tastet ihn als
//! Stimme ab — Mouse, Konsole und Agentin hoeren dieselbe Stimme.

use std::sync::{Arc, Mutex};

use re_agent::capability::ToolSpec;
use re_audio::bwf;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::anim::SharedAnimDoc;
use crate::audio::{ki_sprechen, SharedAudioEngine};
use crate::context::SharedAgentCfg;
use crate::workspace::Workspace;

/// Laengste Sprachprobe, die die Naht durchlaeuft (in Zeichen).
pub const MAX_TEXT: usize = 4_000;

// ── Konfiguration ────────────────────────────────────────────────────────

/// Stand der Stimmen-Schiene: ohne `basis` gilt der lokale Referenzkern.
/// Umgebungs-Booting (RE_VOICE_*) folgt, wenn die Engine-Datei
/// (settings.rs) um einen Stimmen-Abschnitt erweitert wird.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StimmKonfig {
    /// Basis-URL des TTS-Endpunkts (nur http, ADR-0004); `None` = lokal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
    /// Modellname am Endpunkt.
    #[serde(default)]
    pub modell: String,
    /// Zielstimme (Name am Endpunkt, beim lokalen Kern Klang-Farbe).
    #[serde(default)]
    pub stimme: String,
}

pub type SharedStimmKonfig = Arc<Mutex<StimmKonfig>>;

impl StimmKonfig {
    /// Bootstand aus der Umgebung: RE_VOICE_BASE_URL, RE_VOICE_MODEL,
    /// RE_VOICE_STIMME. Fehlende oder leere Werte bleiben beim Default —
    /// ohne Basis-URL spricht der lokale Referenzkern.
    pub fn aus_umgebung() -> Self {
        let basis = std::env::var("RE_VOICE_BASE_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let modell = std::env::var("RE_VOICE_MODEL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_default();
        let stimme = std::env::var("RE_VOICE_STIMME")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "mann".to_string());
        Self {
            basis,
            modell,
            stimme,
        }
    }
}

fn klemm(args: &Value, feld: &str, standard: f32, lo: f32, hi: f32) -> f32 {
    args.get(feld)
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .map(|v| (v as f32).clamp(lo, hi))
        .unwrap_or(standard)
}

/// Eine Stimme braucht Klang, kein Whispers.
fn pruefe_text(text: &str) -> Result<(), String> {
    let anzahl = text.chars().count();
    if anzahl == 0 {
        return Err("leerer Text".to_string());
    }
    if anzahl > MAX_TEXT {
        return Err(format!(
            "text zu lang ({anzahl} Zeichen, hoechstens {MAX_TEXT})"
        ));
    }
    Ok(())
}

// ── Kern-Vertrag ─────────────────────────────────────────────────────────

/// Ein Stimmen-Erzeuger: Text (oder Material) rein, Mono-PCM raus.
/// Dieselbe Schiene fuer Referenzkern, Netz-TTS und spaeter die
/// Aufnahme-Umwandlung.
pub trait StimmKern: Send {
    /// Name fuer Berichte ("lokal", "netz").
    fn name(&self) -> &'static str;
    /// Text -> (Satzrate, Mono-PCM).
    fn spricht(&mut self, text: &str, stimme: &str) -> Result<(u32, Vec<f32>), String>;
    /// Material (rohe WAV-Bytes) -> (Satzrate, Mono-PCM). Noch in keinem
    /// Kern eroeffnet: ehrliche Absage statt stiller Stille.
    fn wandle(&mut self, wellen: &[u8], ziel: &str) -> Result<(u32, Vec<f32>), String>;
}

// ── Lokaler Referenzkern ─────────────────────────────────────────────────

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Deterministischer Rauschgeber (xorshift64, Einsatz nie null).
struct Rauschen(u64);

impl Rauschen {
    fn neu(seed: u64) -> Self {
        Self(seed | 1)
    }
    /// Wert in -1..=1 (nur Ganzzahl-Und, kein Transzendent).
    fn naechster(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        let anteil = ((x >> 32) as f64 / u32::MAX as f64) as f32; // 0..=1
        anteil * 2.0 - 1.0
    }
}

/// Vokal -> (Grund-Frequenz-Multiplikator, Laenge, Lautstaerke).
fn vokal(c: char) -> Option<(f32, f32, f32)> {
    match c {
        'a' => Some((1.0, 0.09, 0.8)),
        'e' => Some((1.4, 0.08, 0.7)),
        'i' => Some((1.9, 0.07, 0.6)),
        'o' => Some((0.8, 0.10, 0.8)),
        'u' => Some((0.7, 0.09, 0.7)),
        'ä' => Some((1.2, 0.09, 0.75)),
        'ö' => Some((0.9, 0.09, 0.75)),
        'ü' => Some((1.6, 0.07, 0.6)),
        _ => None,
    }
}

/// Der Referenzkern: Formel-Sprachsynthese ohne Netz, ohne Modelle,
/// ohne Zufall — Gleitkopf-Presets aus dem Text-Hash. Grob, aber hoerbar
/// und auf jedem Rechner gleich.
pub struct ReferenzKern;

impl StimmKern for ReferenzKern {
    fn name(&self) -> &'static str {
        "lokal"
    }

    fn spricht(&mut self, text: &str, stimme: &str) -> Result<(u32, Vec<f32>), String> {
        pruefe_text(text)?;
        let satzrate = 22_050u32;
        let grund = 90.0 + (fnv1a(stimme) % 120) as f32; // 90..210 Hz
        let mut rauschen = Rauschen::neu(fnv1a(text) ^ fnv1a(stimme));
        let mut pcm: Vec<f32> = Vec::new();
        let zeichen: Vec<char> = text.chars().collect();
        let mut silbe = 0usize;
        let mut i = 0usize;
        while i < zeichen.len() {
            let c = zeichen[i];
            if c == ' ' {
                pcm.resize(pcm.len() + (satzrate as f32 * 0.05) as usize, 0.0);
                i += 1;
                continue;
            }
            // Die ASCII-Schreibweise ae/oe/ue als Umlaut lesen.
            let zweier = matches!(zeichen.get(i + 1), Some('e')) && matches!(c, 'a' | 'o' | 'u');
            let vok = if zweier {
                match c {
                    'a' => vokal('ä'),
                    'o' => vokal('ö'),
                    _ => vokal('ü'),
                }
            } else {
                vokal(c)
            };
            let spruung = if zweier { 2 } else { 1 };
            match vok {
                Some((vielfalt, laenge, amp)) => {
                    let freq = grund * vielfalt;
                    let n = (satzrate as f32 * laenge) as usize;
                    // Phasenkurve: Dreieck mit Absenkung — Vokal-Obertoene
                    // ohne Sinus (Transzendenten bleiben draussen).
                    let phase_schritt = freq * 2.0 / satzrate as f32;
                    let mut phase = (silbe as f32 * 0.37) % 2.0;
                    for k in 0..n {
                        let kuell = if k * 6 < n {
                            k as f32 / (n as f32 / 6.0)
                        } else if k * 6 > n * 5 {
                            (n - k) as f32 / (n as f32 / 6.0)
                        } else {
                            1.0
                        };
                        let zahn = if phase < 1.0 { phase } else { 2.0 - phase };
                        let traeger = zahn * 2.0 - 1.0;
                        pcm.push(traeger * amp * kuell * 0.8);
                        phase += phase_schritt;
                        if phase >= 2.0 {
                            phase -= 2.0;
                        }
                    }
                    silbe += 1;
                }
                None => {
                    // Konsonant: kurzes Rauschpaket.
                    let n = (satzrate as f32 * 0.03) as usize;
                    for k in 0..n {
                        let kuell = 1.0 - k as f32 / n as f32;
                        pcm.push(rauschen.naechster() * 0.25 * kuell);
                    }
                }
            }
            i += spruung;
        }
        if pcm.is_empty() {
            return Err("text ohne Klangmaterial".to_string());
        }
        Ok((satzrate, pcm))
    }

    fn wandle(&mut self, _wellen: &[u8], _ziel: &str) -> Result<(u32, Vec<f32>), String> {
        Err("der lokale Kern kann keine Aufnahmen wandeln — dafuer braucht es einen Endpunkt (voice.config)".to_string())
    }
}

// ── Netz-Kern ────────────────────────────────────────────────────────────

/// Sprachausgabe am OpenAI-kompatiblen Endpunkt: Text rein, WAV raus,
/// decoded auf Mono-PCM. Kein Streaming, kein Chunked — der Transport
/// (re-agent::HttpProvider) haelt die Schranken.
pub struct NetzKern {
    provider: re_agent::HttpProvider,
}

impl NetzKern {
    pub fn neu(konfig: &StimmKonfig) -> Result<Self, String> {
        let basis = konfig
            .basis
            .as_deref()
            .ok_or("keine basis-URL gesetzt (nur der lokale Kern laeuft netzfrei)")?;
        if !basis.starts_with("http://") {
            return Err(
                "nur http-Endpunkte von Menschenhand (ADR-0004): basis muss mit http:// beginnen"
                    .to_string(),
            );
        }
        let zelle = re_agent::ProviderConfig {
            kind: re_agent::ProviderKind::OpenAiCompatible,
            base_url: basis.to_string(),
            model: konfig.modell.clone(),
            api_key_env: None,
        };
        Ok(Self {
            provider: re_agent::HttpProvider::new(zelle),
        })
    }
}

impl StimmKern for NetzKern {
    fn name(&self) -> &'static str {
        "netz"
    }

    fn spricht(&mut self, text: &str, stimme: &str) -> Result<(u32, Vec<f32>), String> {
        pruefe_text(text)?;
        let stimme = if stimme.is_empty() { "default" } else { stimme };
        let wellen = self
            .provider
            .sprachausgabe(text, stimme)
            .map_err(|e| e.to_string())?;
        let (rate, pcm) = bwf::decode_pcm(&wellen)?;
        if pcm.is_empty() {
            return Err("Endpunkt lieferte leeres Material".to_string());
        }
        Ok((rate, pcm))
    }

    fn wandle(&mut self, wellen: &[u8], ziel: &str) -> Result<(u32, Vec<f32>), String> {
        let _ = (wellen, ziel);
        Err("die Aufnahme-Umwandlung eroffnet der naechste Kasten (Mikrofon und voice.convert) — dieser Endpunkt spricht nur Text".to_string())
    }
}

/// Den Kern aus der Konfiguration bauen: mit Basis der Netz-Kern,
/// ohne der lokale Referenzkern.
pub fn kern_aus(konfig: &StimmKonfig) -> Result<Box<dyn StimmKern>, String> {
    if konfig.basis.is_some() {
        Ok(Box::new(NetzKern::neu(konfig)?))
    } else {
        Ok(Box::new(ReferenzKern))
    }
}

// ── Lipsync ──────────────────────────────────────────────────────────────

/// Grobe Lippenoeffnung aus PCM: RMS je Fenster, normiert auf 0..=1.
/// Bewusst kein Modell — eine huellfoermige Kurve, die der Animator
/// nachfaehrbt oder die Agentin direkt ins Clip-Dokument backt.
pub fn oeffnungskurve(pcm: &[f32], satzrate: u32) -> Vec<[f32; 2]> {
    let fenster = (satzrate as usize / 40).max(1); // 25 Bilder pro Sekunde
    let mut spitze = 0.0f32;
    let mut werte: Vec<f32> = Vec::new();
    for scheibe in pcm.chunks(fenster) {
        let mut summe = 0.0f32;
        for v in scheibe {
            summe += v * v;
        }
        let rms = (summe / scheibe.len().max(1) as f32).sqrt();
        spitze = spitze.max(rms);
        werte.push(rms);
    }
    if spitze <= 0.0 {
        return Vec::new();
    }
    werte
        .iter()
        .enumerate()
        .map(|(i, v)| {
            [
                (i * fenster) as f32 / satzrate as f32,
                (v / spitze).clamp(0.0, 1.0),
            ]
        })
        .collect()
}

fn kurve_json(kurve: &[[f32; 2]]) -> Value {
    json!(kurve
        .iter()
        .map(|[zeit, offnung]| json!({ "zeit": zeit, "offnung": offnung }))
        .collect::<Vec<_>>())
}

/// Kurve aus den Tuer-Argumenten: fertig mitgegeben (`kurve`), aus einer
/// WAV-Datei im Workspace (`datei`) oder aus Text erzeugt (`text`).
fn kurve_lesen(
    args: &Value,
    kern: &mut dyn StimmKern,
    stimme: &str,
    workspace: &Workspace,
) -> Result<Vec<[f32; 2]>, String> {
    if let Some(feld) = args.get("kurve").and_then(|v| v.as_array()) {
        let mut kurve = Vec::with_capacity(feld.len());
        for punkt in feld {
            let zeit = punkt
                .get("zeit")
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .ok_or("kurve-Punkt ohne 'zeit'")? as f32;
            let offnung = punkt
                .get("offnung")
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .map(|v| v as f32)
                .unwrap_or(0.0);
            kurve.push([zeit, offnung]);
        }
        kurve.sort_by(|a, b| a[0].total_cmp(&b[0]));
        if kurve.is_empty() {
            return Err("leere kurve".to_string());
        }
        return Ok(kurve);
    }
    if let Some(raw) = args.get("datei").and_then(|v| v.as_str()) {
        let pfad = workspace.resolve(raw)?;
        let bytes = std::fs::read(&pfad).map_err(|e| format!("lesen {raw}: {e}"))?;
        let (rate, pcm) = bwf::decode_pcm(&bytes).map_err(|e| format!("{raw}: {e}"))?;
        return Ok(oeffnungskurve(&pcm, rate));
    }
    let text = args
        .get("text")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or("Parameter 'kurve' oder 'text' fehlt")?;
    let (rate, pcm) = kern.spricht(text.trim(), stimme)?;
    Ok(oeffnungskurve(&pcm, rate))
}

// ── Deskriptor und Plugin ────────────────────────────────────────────────

pub fn voice_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-voice-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "voice.".into(),
        summary: "KI-Stimmen: Sprachausgabe (lokaler Kern oder Netz-Endpunkt), \
                  NPC-Dialog ueber den Provider, Lipsync-Kurven bis ins Clip-Dokument"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `voice.*`-Türen ueber der
/// Stimmen-Schiene.
pub struct VoicePlugin {
    desc: PluginDescriptor,
    konfig: SharedStimmKonfig,
    engine: SharedAudioEngine,
    provider: SharedAgentCfg,
    anim: SharedAnimDoc,
    workspace: Arc<Workspace>,
}

impl VoicePlugin {
    pub fn new(
        konfig: SharedStimmKonfig,
        engine: SharedAudioEngine,
        provider: SharedAgentCfg,
        anim: SharedAnimDoc,
        workspace: Arc<Workspace>,
    ) -> Self {
        Self {
            desc: voice_descriptor(),
            konfig,
            engine,
            provider,
            anim,
            workspace,
        }
    }
}

impl EnginePlugin for VoicePlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_voice_tools(
            &mut seam,
            self.konfig.clone(),
            self.engine.clone(),
            self.provider.clone(),
            self.anim.clone(),
            self.workspace.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "voice".into(),
                title: "Stimmen".into(),
                capabilities: vec!["voice.kernel".into(), "voice.say".into()],
                default_visible: false,
            },
        )
    }
}

// ── Dialog-Stufe (Sicherheits- und BudgetLayer) ──────────────────────────

const DIALOG_SYSTEM: &str = "Du bist die Stimme einer Spielfigur in einem Editor. \
Du bekommst eine Anweisung, wer in welcher Stimmung was sagt. Antworte NUR mit \
JSON in genau dieser Form: {\"text\": \"der gesprochene Satz\"} — ein einzelner \
Satz, keineerklaerungen, keine Buehnenanweisungen, keine Anfuehrungszeichen im Satz.";

/// Modelltext zahm machen: Steuerzeichen und Zeilenspruenge zu Leerzeichen,
/// whitespace bereinigt, auf Budgetlaenge gekuerzt (Zeichen, keine Bytes).
fn sanfte(text: &str, budget: usize) -> String {
    let gefiltert: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let bereinigt = gefiltert.split_whitespace().collect::<Vec<_>>().join(" ");
    bereinigt.chars().take(budget).collect()
}

/// Der Text des Models, nicht der Regieanweisung folgen: nur die
/// Textfelder verlassen diese Funktion.
fn dialog_text(antwort: &Value, budget: usize) -> Result<String, String> {
    let roh = antwort
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or("Antwort hat kein Textfeld 'text'")?;
    let text = sanfte(roh, budget);
    if text.is_empty() {
        return Err("Antwort enthaelt keinen sprechbaren Text".to_string());
    }
    Ok(text)
}

// ── Werkzeug-Türen ───────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub fn register_voice_tools(
    seam: &mut Seam,
    konfig: SharedStimmKonfig,
    engine: SharedAudioEngine,
    provider: SharedAgentCfg,
    anim: SharedAnimDoc,
    workspace: Arc<Workspace>,
) {
    {
        let k = konfig.clone();
        let e = engine.clone();
        seam.register(
            ToolSpec::simple(
                "voice.kernel",
                "Aktueller Stimmkern und Konfiguration berichten",
            ),
            move |_args| {
                let konf = k
                    .lock()
                    .map_err(|_| "Stimmen-Sperre vergiftet".to_string())?
                    .clone();
                let aktiv = crate::audio::lock_engine(&e)?.aktive();
                Ok(json!({
                    "kern": if konf.basis.is_some() { "netz" } else { "lokal" },
                    "basis": konf.basis,
                    "modell": konf.modell,
                    "stimme": konf.stimme,
                    "aktiv": aktiv,
                }))
            },
        );
    }
    {
        let k = konfig.clone();
        seam.register(
            ToolSpec::new(
                "voice.config",
                "Stimmen-Schiene stellen: 'basis' (http://-Endpunkt, '' = lokal), 'modell', 'stimme'",
                json!({ "typ": "object", "felder": {
                    "basis": { "typ": "string" },
                    "modell": { "typ": "string" },
                    "stimme": { "typ": "string" }
                } }),
            ),
            move |args| {
                let mut konf = k
                    .lock()
                    .map_err(|_| "Stimmen-Sperre vergiftet".to_string())?;
                if let Some(basis) = args.get("basis").and_then(|v| v.as_str()) {
                    let basis = basis.trim();
                    if basis.is_empty() {
                        konf.basis = None;
                    } else {
                        if !basis.starts_with("http://") {
                            return Err(
                                "nur http-Endpunkte von Menschenhand (ADR-0004): basis muss mit http:// beginnen"
                                    .to_string(),
                            );
                        }
                        if basis.chars().any(|c| c.is_control() || c == ' ') {
                            return Err("basis enthaelt unzulässige Zeichen".to_string());
                        }
                        konf.basis = Some(basis.to_string());
                    }
                }
                if let Some(modell) = args.get("modell").and_then(|v| v.as_str()) {
                    konf.modell = modell.trim().to_string();
                }
                if let Some(stimme) = args.get("stimme").and_then(|v| v.as_str()) {
                    if !stimme.trim().is_empty() {
                        konf.stimme = stimme.trim().to_string();
                    }
                }
                // Der Kernbau prueft die URL — kaputte Basis wird hier
                // schon abgewiesen, nicht erst beim ersten Sprechen.
                let kern = kern_aus(&konf)?;
                Ok(json!({
                    "kern": kern.name(),
                    "basis": konf.basis,
                    "modell": konf.modell,
                    "stimme": konf.stimme,
                }))
            },
        );
    }
    {
        let (k, e) = (konfig.clone(), engine.clone());
        seam.register(
            ToolSpec::new(
                "voice.say",
                "Text sprechen lassen: Kern synthetisiert (lokal) oder Endpunkt liefert, \
                 die Stimme laeuft durch den Live-Mischer; 'spielen', 'kurve', 'tempo', \
                 'lautstaerke', 'pan', 'stimme' optional",
                json!({ "typ": "object", "felder": {
                    "text": { "typ": "string" },
                    "stimme": { "typ": "string" },
                    "spielen": { "typ": "boolean" },
                    "kurve": { "typ": "boolean" },
                    "tempo": { "typ": "number" },
                    "lautstaerke": { "typ": "number" },
                    "pan": { "typ": "number" }
                } }),
            ),
            move |args| {
                let text = args
                    .get("text")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().to_string())
                    .ok_or("Parameter 'text' fehlt")?;
                pruefe_text(&text)?;
                let konf = k
                    .lock()
                    .map_err(|_| "Stimmen-Sperre vergiftet".to_string())?
                    .clone();
                let stimme = args
                    .get("stimme")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&konf.stimme)
                    .to_string();
                let (rate, pcm) = kern_aus(&konf)?.spricht(&text, &stimme)?;
                let frames = pcm.len();
                let dauer = rate_to_dauer(frames, rate);
                let spielen = args
                    .get("spielen")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let kurve = args
                    .get("kurve")
                    .and_then(|v| v.as_bool())
                    .filter(|b| *b)
                    .map(|_| kurve_json(&oeffnungskurve(&pcm, rate)));
                let spielt = if spielen {
                    let name = format!("stimme:{}", text.chars().take(24).collect::<String>());
                    crate::audio::lock_engine(&e)?.sprich(
                        pcm,
                        rate,
                        &name,
                        klemm(&args, "lautstaerke", 1.0, 0.0, 2.0),
                        klemm(&args, "pan", 0.0, -1.0, 1.0),
                        klemm(&args, "tempo", 1.0, 0.25, 4.0),
                    )
                } else {
                    false
                };
                let mut r = json!({
                    "kern": if konf.basis.is_some() { "netz" } else { "lokal" },
                    "stimme": stimme,
                    "dauer": dauer,
                    "frames": frames,
                    "spielt": spielt,
                });
                if let Some(kurve) = kurve {
                    r["kurve"] = kurve;
                }
                Ok(r)
            },
        );
    }
    {
        let (k, ws) = (konfig.clone(), workspace.clone());
        seam.register(
            ToolSpec::new(
                "voice.lipsync",
                "Lippenoeffnungs-Kurve backen: aus 'kurve' (umformatieren), 'datei' (WAV \
                 im Workspace) oder 'text' (Kern laeuft ohne Wiedergabe); optional als \
                 JSON in 'pfad' sichern",
                json!({ "typ": "object", "felder": {
                    "kurve": { "typ": "array" },
                    "datei": { "typ": "string" },
                    "text": { "typ": "string" },
                    "stimme": { "typ": "string" },
                    "pfad": { "typ": "string" }
                } }),
            ),
            move |args| {
                let konf = k
                    .lock()
                    .map_err(|_| "Stimmen-Sperre vergiftet".to_string())?
                    .clone();
                let stimme = args
                    .get("stimme")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&konf.stimme)
                    .to_string();
                let kurve = kurve_lesen(&args, &mut *kern_aus(&konf)?, &stimme, &ws)?;
                let dauer = kurve.last().map(|p| p[0]).unwrap_or(0.0);
                let mut meldung = json!({
                    "schluessel": kurve.len(),
                    "dauer": dauer,
                    "kurve": kurve_json(&kurve),
                });
                if let Some(raw) = args.get("pfad").and_then(|v| v.as_str()) {
                    let pfad = ws.resolve(raw)?;
                    if let Some(vater) = pfad.parent() {
                        std::fs::create_dir_all(vater)
                            .map_err(|e| format!("ordner {}: {e}", vater.display()))?;
                    }
                    let text = serde_json::to_string_pretty(&json!({
                        "version": 1,
                        "kurve": kurve_json(&kurve),
                    }))
                    .map_err(|e| format!("serialisieren: {e}"))?;
                    // Atomar: tmp + rename, wie im Sequenzer.
                    let tmp = pfad.with_extension("json.tmp");
                    std::fs::write(&tmp, text)
                        .map_err(|e| format!("schreiben {}: {e}", tmp.display()))?;
                    std::fs::rename(&tmp, &pfad)
                        .map_err(|e| format!("umbenennen -> {}: {e}", pfad.display()))?;
                    meldung["pfad"] = json!(raw);
                }
                Ok(meldung)
            },
        );
    }
    {
        let (k, a, ws) = (konfig.clone(), anim.clone(), workspace.clone());
        seam.register(
            ToolSpec::new(
                "voice.bake",
                "Lipsync in den aktiven Animations-Clip backen: Kurve aus 'kurve', 'datei' \
                 oder 'text'; 'clip' (Id) und 'gelenk' (Name, Standard kiefer) optional; \
                 Rotation um die X-Achse, 'winkel' = Maximaleinschnitt (rad)",
                json!({ "typ": "object", "felder": {
                    "kurve": { "typ": "array" },
                    "datei": { "typ": "string" },
                    "text": { "typ": "string" },
                    "stimme": { "typ": "string" },
                    "clip": { "typ": "integer" },
                    "gelenk": { "typ": "string" },
                    "winkel": { "typ": "number" }
                } }),
            ),
            move |args| {
                let konf = k
                    .lock()
                    .map_err(|_| "Stimmen-Sperre vergiftet".to_string())?
                    .clone();
                let stimme = args
                    .get("stimme")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&konf.stimme)
                    .to_string();
                let kurve = kurve_lesen(&args, &mut *kern_aus(&konf)?, &stimme, &ws)?;
                let gelenk = args
                    .get("gelenk")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("kiefer")
                    .to_string();
                let winkel = klemm(&args, "winkel", 0.45, 0.05, 1.4);
                let mut doku = a
                    .lock()
                    .map_err(|_| "Animations-Sperre vergiftet".to_string())?;
                let id = match args.get("clip").and_then(|v| v.as_u64()) {
                    Some(n) => re_core::id::AnimationId(n as u32),
                    None => doku.active.ok_or(
                        "kein aktiver Clip — zuerst waehlen (anim.select) oder 'clip' geben",
                    )?,
                };
                let clip = doku
                    .clips
                    .get_mut(&id)
                    .ok_or(format!("Clip {} existiert nicht", id.0))?;
                let kanal = clip
                    .channels
                    .iter()
                    .position(|c| {
                        matches!(&c.target, re_core::animation::Target::Joint(j) if j == &gelenk)
                            && c.path == re_core::animation::ChannelPath::Rotation
                    })
                    .unwrap_or_else(|| {
                        clip.channels.push(re_core::animation::Channel::new(
                            re_core::animation::Target::Joint(gelenk.clone()),
                            re_core::animation::ChannelPath::Rotation,
                        ));
                        clip.channels.len() - 1
                    });
                {
                    let kanal_ref = &mut clip.channels[kanal];
                    kanal_ref.interpolation = re_core::animation::Interpolation::Linear;
                    for [zeit, offnung] in &kurve {
                        let q = glam::Quat::from_axis_angle(
                            glam::Vec3::X,
                            offnung.clamp(0.0, 1.0) * winkel,
                        )
                        .to_array();
                        kanal_ref.set_key(*zeit, re_core::animation::KeyValue::Quat(q));
                    }
                }
                Ok(json!({
                    "clip": id.0,
                    "kanal": kanal,
                    "gelenk": gelenk,
                    "schluessel": kurve.len(),
                }))
            },
        );
    }
    {
        let (k, e, p) = (konfig.clone(), engine.clone(), provider.clone());
        seam.register(
            ToolSpec::new(
                "voice.dialogue",
                "NPC-Satz generieren und sprechen: das Sprachmodell der Agentin schreibt \
                 den Text (JSON-Vertrag, Budget 'max_zeichen', Steuerzeichen gefiltert), \
                 der Stimmkern liefert die Hoerprobe",
                json!({ "typ": "object", "felder": {
                    "anweisung": { "typ": "string" },
                    "max_zeichen": { "typ": "integer" },
                    "stimme": { "typ": "string" },
                    "spielen": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let anweisung = args
                    .get("anweisung")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| s.trim().to_string())
                    .ok_or("Parameter 'anweisung' fehlt")?;
                let budget = args
                    .get("max_zeichen")
                    .and_then(|v| v.as_u64())
                    .map(|v| (v as usize).clamp(20, MAX_TEXT))
                    .unwrap_or(240);
                let antwort = ki_sprechen(
                    &p,
                    DIALOG_SYSTEM,
                    &format!("Anweisung (Budget {budget} Zeichen): {anweisung}"),
                )?;
                let text = dialog_text(&antwort, budget)?;
                let konf = k
                    .lock()
                    .map_err(|_| "Stimmen-Sperre vergiftet".to_string())?
                    .clone();
                let stimme = args
                    .get("stimme")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&konf.stimme)
                    .to_string();
                let (rate, pcm) = kern_aus(&konf)?.spricht(&text, &stimme)?;
                let dauer = rate_to_dauer(pcm.len(), rate);
                let spielen = args
                    .get("spielen")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let spielt = if spielen {
                    let name = format!("stimme:{}", text.chars().take(24).collect::<String>());
                    crate::audio::lock_engine(&e)?.sprich(pcm, rate, &name, 1.0, 0.0, 1.0)
                } else {
                    false
                };
                Ok(json!({
                    "text": text,
                    "kern": if konf.basis.is_some() { "netz" } else { "lokal" },
                    "stimme": stimme,
                    "dauer": dauer,
                    "spielt": spielt,
                }))
            },
        );
    }
    {
        let (k, e, ws) = (konfig.clone(), engine.clone(), workspace.clone());
        seam.register(
            ToolSpec::new(
                "voice.convert",
                "Material wandeln (Mikrofon-Box): Workspace-WAV aus 'datei' (z. B. aus \
                 mikro.stop) nimmt der Kern, 'stimme' nennt die Zielstimme; 'spielen' und \
                 'pfad' (WAV-Sicherung) optional. Ohne Konversions-Endpunkt sagt der Kern \
                 ehrlich ab — die Schiene steht, das Modell folgt",
                json!({ "typ": "object", "felder": {
                    "datei": { "typ": "string" },
                    "stimme": { "typ": "string" },
                    "spielen": { "typ": "boolean" },
                    "pfad": { "typ": "string" }
                } }),
            ),
            move |args| {
                let raw = args
                    .get("datei")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("Parameter 'datei' fehlt (Workspace-WAV, z. B. mikrofon/aufnahme.wav)")?
                    .trim()
                    .to_string();
                let pfad = ws.resolve(&raw)?;
                let wellen =
                    std::fs::read(&pfad).map_err(|er| format!("lesen {}: {er}", pfad.display()))?;
                if wellen.is_empty() {
                    return Err("Wellen sind leer".to_string());
                }
                if wellen.len() > 48 * 1024 * 1024 {
                    return Err("Wellen über 48 MiB".to_string());
                }
                let konf = k
                    .lock()
                    .map_err(|_| "Stimmen-Sperre vergiftet".to_string())?
                    .clone();
                let ziel = args
                    .get("stimme")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&konf.stimme)
                    .to_string();
                let (rate, pcm) = kern_aus(&konf)?.wandle(&wellen, &ziel)?;
                let dauer = rate_to_dauer(pcm.len(), rate);
                let spielen = args
                    .get("spielen")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let spielt = if spielen {
                    crate::audio::lock_engine(&e)?.sprich(
                        pcm.clone(),
                        rate,
                        &format!("wandlung:{raw}"),
                        1.0,
                        0.0,
                        1.0,
                    )
                } else {
                    false
                };
                let mut r = json!({
                    "kern": if konf.basis.is_some() { "netz" } else { "lokal" },
                    "datei": raw,
                    "ziel_stimme": ziel,
                    "dauer": dauer,
                    "frames": pcm.len(),
                    "spielt": spielt,
                });
                if let Some(sichern) = args
                    .get("pfad")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    let sichern = sichern.trim();
                    let wav = re_audio::wav::pcm16_wav(&pcm, rate)
                        .map_err(|er| format!("wandlung: {er}"))?;
                    let ziel_pfad = ws.resolve(sichern)?;
                    if let Some(vater) = ziel_pfad.parent() {
                        std::fs::create_dir_all(vater)
                            .map_err(|er| format!("ordner {}: {er}", vater.display()))?;
                    }
                    // Atomar: tmp + rename, wie im Sequenzer.
                    let tmp = ziel_pfad.with_extension("wav.tmp");
                    std::fs::write(&tmp, &wav)
                        .map_err(|er| format!("schreiben {}: {er}", tmp.display()))?;
                    std::fs::rename(&tmp, &ziel_pfad)
                        .map_err(|er| format!("umbenennen -> {}: {er}", ziel_pfad.display()))?;
                    r["pfad"] = json!(sichern);
                    r["bytes"] = json!(wav.len());
                }
                Ok(r)
            },
        );
    }
}

/// Dauer in Sekunden aus Frames und Satzrate.
fn rate_to_dauer(frames: usize, rate: u32) -> f64 {
    frames as f64 / rate as f64
}

// ── Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::AnimDoc;
    use crate::audio::AudioEngine;
    use crate::context::AgentCfg;
    use re_agent::capability::CapabilityRegistry;
    use re_core::id::AnimationId;
    use re_plugin::DirectDock;

    /// Registry mit den voice-Türen, eigener Workspace-Ordner unter dem
    /// Temp-Verzeichnis (das die Projekt-Regel auf .tmp/rustengine lenkt).
    fn apparat(
        marken: &str,
    ) -> (
        CapabilityRegistry,
        SharedAudioEngine,
        SharedAnimDoc,
        Arc<Workspace>,
        std::path::PathBuf,
    ) {
        let ordner =
            std::env::temp_dir().join(format!("re-voice-{}-{}", std::process::id(), marken));
        std::fs::remove_dir_all(&ordner).ok();
        std::fs::create_dir_all(&ordner).unwrap();
        let ws = Arc::new(Workspace::new(&ordner));
        let konfig: SharedStimmKonfig = Arc::new(Mutex::new(StimmKonfig::default()));
        let engine: SharedAudioEngine = Arc::new(Mutex::new(AudioEngine::new()));
        let mut doku = AnimDoc::new();
        doku.demo();
        let anim: SharedAnimDoc = Arc::new(Mutex::new(doku));
        let provider: SharedAgentCfg = Arc::new(Mutex::new(AgentCfg::default()));
        let mut reg = CapabilityRegistry::new();
        {
            let mut dock = DirectDock(&mut reg);
            let mut seam = Seam::new(&mut dock, voice_descriptor());
            register_voice_tools(
                &mut seam,
                konfig,
                engine.clone(),
                provider,
                anim.clone(),
                ws.clone(),
            );
        }
        (reg, engine, anim, ws, ordner)
    }

    /// Minimal-WAV (PCM16 mono) als Provider-Stellvertreter.
    fn wellen(rate: u32, daten: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        let riff_len = 4 + 8 + 16 + 8 + daten.len() as u32;
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&riff_len.to_le_bytes());
        b.extend_from_slice(b"WAVE");
        b.extend_from_slice(b"fmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes()); // PCM
        b.extend_from_slice(&1u16.to_le_bytes()); // mono
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * 2).to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(daten.len() as u32).to_le_bytes());
        b.extend_from_slice(daten);
        b
    }

    #[test]
    fn referenzkern_isst_denselben_text_zweimal_gleich() {
        let mut kern = ReferenzKern;
        let (a, erst) = kern.spricht("hallo welt", "mann").unwrap();
        let (b, zweiter) = kern.spricht("hallo welt", "mann").unwrap();
        assert_eq!(a, b);
        assert_eq!(
            erst, zweiter,
            "derselbe Text, dieselbe Stimme, gleiches PCM"
        );
        let (_, fremd) = kern.spricht("hallo welt", "frau").unwrap();
        assert!(
            erst.iter().zip(&fremd).any(|(x, y)| x != y),
            "andere Stimme muss anders klingen"
        );
        assert!(kern.spricht("", "mann").is_err());
        assert!(kern.spricht(&"a".repeat(MAX_TEXT + 1), "mann").is_err());
    }

    #[test]
    fn tueren_sind_da_und_melden_den_lokalen_kern() {
        let (reg, _e, _a, _ws, ordner) = apparat("tueren");
        for name in [
            "voice.kernel",
            "voice.config",
            "voice.say",
            "voice.lipsync",
            "voice.bake",
            "voice.dialogue",
            "voice.convert",
        ] {
            assert!(reg.has(name), "{name} fehlt");
        }
        let r = reg.call("voice.kernel", json!({})).unwrap();
        assert_eq!(r["kern"], json!("lokal"));
        assert_eq!(r["aktiv"], json!(0));
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn say_laesst_die_stimme_im_takt_enden() {
        let (reg, engine, _a, _ws, ordner) = apparat("say");
        let r = reg
            .call(
                "voice.say",
                json!({ "text": "die kaelte nacht rauscht", "kurve": true }),
            )
            .unwrap();
        assert_eq!(r["spielt"], json!(true));
        assert!(r["dauer"].as_f64().unwrap() > 0.3, "{r}");
        assert!(r["kurve"].is_array());
        {
            let e = engine.lock().unwrap();
            assert_eq!(e.aktive(), 1);
            assert!(e.aktive_namen()[0].starts_with("stimme:"));
        }
        let bis = r["dauer"].as_f64().unwrap() as f32 + 0.5;
        engine.lock().unwrap().tick(bis);
        assert_eq!(engine.lock().unwrap().aktive(), 0, "Stimme muss enden");
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn stoppen_trifft_auch_die_stroeme() {
        let (reg, engine, _a, _ws, ordner) = apparat("stopp");
        reg.call("voice.say", json!({ "text": "hallo" })).unwrap();
        assert_eq!(engine.lock().unwrap().aktive(), 1);
        let anzahl = engine.lock().unwrap().stoppen(None);
        assert_eq!(anzahl, 1, "Strom-Stimme muss mitzaehlen");
        assert_eq!(engine.lock().unwrap().aktive(), 0);
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn config_stellt_den_kern_und_der_netzweg_ist_ohne_netz_ehrlich() {
        let (reg, _e, _a, _ws, ordner) = apparat("config");
        let f = reg
            .call(
                "voice.config",
                json!({ "basis": "https://cloud.example/v1" }),
            )
            .unwrap_err();
        assert!(f.to_string().contains("http://"), "{f}");
        reg.call(
            "voice.config",
            json!({ "basis": "http://127.0.0.1:1/v1", "modell": "tts" }),
        )
        .unwrap();
        let r = reg.call("voice.kernel", json!({})).unwrap();
        assert_eq!(r["kern"], json!("netz"));
        let f = reg
            .call("voice.say", json!({ "text": "hallo" }))
            .unwrap_err();
        assert!(f.to_string().contains("Transport"), "{f}");
        reg.call("voice.config", json!({ "basis": "" })).unwrap();
        let r = reg
            .call("voice.say", json!({ "text": "hallo", "spielen": false }))
            .unwrap();
        assert_eq!(r["kern"], json!("lokal"));
        assert_eq!(r["spielt"], json!(false));
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn lipsync_aus_text_als_datei_und_aus_wav() {
        let (reg, _e, _a, _ws, ordner) = apparat("lips");
        let r = reg
            .call(
                "voice.lipsync",
                json!({ "text": "guten tag", "pfad": "kurve.json" }),
            )
            .unwrap();
        assert!(r["schluessel"].as_u64().unwrap() >= 3, "{r}");
        assert!(ordner.join("kurve.json").exists());
        assert_eq!(
            r["kurve"].as_array().unwrap().len(),
            r["schluessel"].as_u64().unwrap() as usize
        );
        // Zeitan aufsteigend, Oeffnung normiert.
        let kurve = r["kurve"].as_array().unwrap();
        let zeit = |v: &Value| v["zeit"].as_f64().unwrap();
        assert!(kurve.windows(2).all(|p| zeit(&p[0]) < zeit(&p[1])));
        assert!(kurve.iter().all(|p| {
            let o = p["offnung"].as_f64().unwrap();
            (0.0..=1.0).contains(&o)
        }));
        //ieselbe Tuer, anderes Material: PCM16-WAV vom Endpunkt-Stellvertreter.
        let roh: Vec<u8> = (0..4_000i16)
            .flat_map(|i| (i.wrapping_mul(i)).to_le_bytes())
            .collect();
        std::fs::write(ordner.join("ton.wav"), wellen(22_050, &roh)).unwrap();
        let r2 = reg
            .call("voice.lipsync", json!({ "datei": "ton.wav" }))
            .unwrap();
        assert!(r2["schluessel"].as_u64().unwrap() > 1);
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn bake_backlt_die_kurve_in_den_aktiven_clip() {
        let (reg, _e, anim, _ws, ordner) = apparat("bake");
        let r = reg
            .call(
                "voice.bake",
                json!({ "text": "hallo welt", "gelenk": "kiefer" }),
            )
            .unwrap();
        assert_eq!(r["clip"], json!(0));
        let schluessel = r["schluessel"].as_u64().unwrap() as usize;
        {
            let d = anim.lock().unwrap();
            let clip = d.clips.get(&AnimationId(0)).unwrap();
            let kanal = clip
                .channels
                .iter()
                .find(
                    |c| matches!(&c.target, re_core::animation::Target::Joint(j) if j == "kiefer"),
                )
                .expect("Kiefer-Kanal muss existieren");
            assert_eq!(kanal.keys.len(), schluessel);
        }
        // Zweiter Back auf dasselbe Gelenk: derselbe Kanal, keine Duplikat-Spur.
        let r2 = reg
            .call(
                "voice.bake",
                json!({ "text": "hallo welt", "gelenk": "kiefer" }),
            )
            .unwrap();
        assert_eq!(r2["kanal"], r["kanal"]);
        {
            let d = anim.lock().unwrap();
            // Demo-Puppe: der "wippen"-Clip startet mit einem Kanal.
            assert_eq!(d.clips.get(&AnimationId(0)).unwrap().channels.len(), 2);
        }
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn dialog_ohne_provider_und_zahmes_anwort() {
        let (reg, _e, _a, _ws, ordner) = apparat("dialog");
        let f = reg
            .call(
                "voice.dialogue",
                json!({ "anweisung": "Ein alter Seemann gruendet" }),
            )
            .unwrap_err();
        assert!(f.to_string().contains("agent.config"), "{f}");
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn sanitfaelt_steuerzeichen_und_kuerzt_budget() {
        assert_eq!(sanfte("a\nb\u{1}c   d", 240), "a b c d");
        assert_eq!(sanfte("ueber lang".repeat(30).as_str(), 8), "ueber la");
        let text = dialog_text(&json!({ "text": "  dienste, mein herr  " }), 240).unwrap();
        assert_eq!(text, "dienste, mein herr");
        assert!(dialog_text(&json!({ "rede": "kein text-feld" }), 240).is_err());
        assert!(dialog_text(&json!({ "text": "\n\u{2} " }), 240).is_err());
    }

    #[test]
    fn wandle_sagt_beiden_kernen_ehrlich_ab() {
        let mut lokal = ReferenzKern;
        let f = lokal.wandle(b"RIFFwhatever", "frau").unwrap_err();
        assert!(f.contains("wandeln"), "{f}");
        let konf = StimmKonfig {
            basis: Some("http://127.0.0.1:9/v1".into()),
            modell: "tts".into(),
            stimme: "x".into(),
        };
        let mut netz = NetzKern::neu(&konf).unwrap();
        let f = netz.wandle(b"", "frau").unwrap_err();
        assert!(f.contains("Mikrofon"), "{f}");
    }

    #[test]
    fn voice_convert_reicht_material_an_den_kern_weiter() {
        // Die Mikrofon-Box liefert Material, der Kern entscheidet.
        // Noch verweigern beide Kerne die Wandlung — aber erst nach
        // Datei- und Schranken-Prüfung, mit klarem Grund.
        let (reg, _e, _a, ws, ordner) = apparat("convert");
        let wav = re_audio::wav::pcm16_wav(&[0.1, -0.2, 0.3], 48_000).unwrap();
        std::fs::write(ws.resolve("ton.wav").unwrap(), &wav).unwrap();
        let e = reg
            .call("voice.convert", json!({ "datei": "ton.wav" }))
            .expect_err("der lokale Kern wandelt noch nicht");
        assert!(e.to_string().contains("Endpunkt"), "{e}");
        // Netz-Kern: gleiche Schiene, eigene ehrliche Absage.
        reg.call("voice.config", json!({ "basis": "http://127.0.0.1:1/v1" }))
            .unwrap();
        let e = reg
            .call("voice.convert", json!({ "datei": "ton.wav" }))
            .expect_err("der Netz-Kern wandelt noch nicht");
        assert!(e.to_string().contains("voice.convert"), "{e}");
        std::fs::remove_dir_all(&ordner).ok();
    }
}
