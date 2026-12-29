//! Mikrofon (M11 Mikrofon-Box): Aufnahme am cpal-Eingang, WAV in die
//! Workspace, Spracherkennung über den Provider-Endpunkt — der Steg zu
//! „ins Mikrofon sprechen und es wird etwas daraus". Die Aufnahme lebt
//! auf einem eigenen Mikrofonfaden (cpal-Ströme sind bewusst `!Send` —
//! dieselbe Doktrin wie beim Tonfaden), damit jede Werkzeug-Tür `Send`
//! bleibt. Maus, Konsole und Agentin gehen durch dieselben fünf Türen;
//! ohne Feature `sound` sagen die Aufnahme-Türen ehrlich ab
//! („Feature 'sound' fehlt"), `mikro.hear` aber funktioniert weiter —
//! eine Workspace-WAV braucht kein Mikrofon.
//!
//! Plan: `docs/roadmap.md` (Sprachsteuerung); Provider-Schranken nach
//! ADR-0004 — die Engine hört nur einen von Menschenhand gesetzten
//! Endpunkt. Die Aufnahme-Umwandlung selbst (`voice.convert`) dockt in
//! `voice.rs` an [`crate::voice::StimmKern::wandle`] an und teilt sich
//! mit diesem Kasten die Material-Schiene.

use std::sync::{Arc, Mutex};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

use crate::context::SharedAgentCfg;
use crate::workspace::Workspace;

pub fn mikro_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-mikro-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "mikro.".into(),
        summary: "Mikrofon: Aufnahme am Eingabegerät, WAV in die Workspace, \
                  Spracherkennung über den Provider-Endpunkt"
            .into(),
    }
}

/// Die letzte Ernte: WAV-Bytes samt Herkunft — `voice.convert` und
/// `mikro.hear` greifen in dieselbe Schüssel, damit Datei und
/// Aufnahme gleiches Material liefern.
#[derive(Clone, Debug, Default)]
pub struct LetzteAufnahme {
    pub geraet: String,
    pub satzrate: u32,
    pub frames: usize,
    pub wav: Vec<u8>,
}

pub type SharedMikro = Arc<Mutex<LetzteAufnahme>>;

fn lock_letzte(m: &SharedMikro) -> Result<std::sync::MutexGuard<'_, LetzteAufnahme>, String> {
    m.lock()
        .map_err(|_| "Mikrofon-Sperre vergiftet".to_string())
}

fn dauer(frames: usize, satzrate: u32) -> f64 {
    if satzrate == 0 {
        0.0
    } else {
        frames as f64 / satzrate as f64
    }
}

fn letzte_json(l: &LetzteAufnahme) -> Value {
    if l.wav.is_empty() {
        Value::Null
    } else {
        json!({
            "geraet": l.geraet,
            "satzrate": l.satzrate,
            "frames": l.frames,
            "bytes": l.wav.len(),
            "dauer": dauer(l.frames, l.satzrate),
        })
    }
}

// ── Mikrofonfaden (nur mit Feature `sound`) ─────────────────────────────

/// Mikrofonfaden: der einzige Besitzer des cpal-Eingangs. Wie der
/// Tonfaden nimmt er Befehle über einen Kanal entgegen, weil cpals
/// Strom nicht `Send` ist.
#[cfg(feature = "sound")]
mod mikrofono {
    use re_audio::backend::device::Aufnahme;
    use std::sync::mpsc::{channel, Sender};
    use std::sync::{Mutex, MutexGuard, OnceLock};

    /// Ernte-Antwort: (Gerät, Satzrate, Mono-Samples).
    type Ernte = Result<(String, u32, Vec<f32>), String>;

    enum Befehl {
        Start {
            geraet: Option<usize>,
            antwort: Sender<Result<(String, u32), String>>,
        },
        Status {
            antwort: Sender<(bool, String, u32, usize)>,
        },
        Stop {
            antwort: Sender<Ernte>,
        },
    }

    struct Mikrofono {
        sender: Sender<Befehl>,
    }

    static MIKROFONO: OnceLock<Mutex<Mikrofono>> = OnceLock::new();

    fn faden() -> MutexGuard<'static, Mikrofono> {
        MIKROFONO
            .get_or_init(|| Mutex::new(Mikrofono::start()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    impl Mikrofono {
        fn start() -> Self {
            let (tx, rx) = channel::<Befehl>();
            std::thread::Builder::new()
                .name("re-mik".into())
                .spawn(move || {
                    let mut aufnahme: Option<Aufnahme> = None;
                    for befehl in rx {
                        match befehl {
                            Befehl::Start { geraet, antwort } => {
                                if aufnahme.is_some() {
                                    let _ = antwort
                                        .send(Err("es läuft bereits eine Aufnahme".to_string()));
                                    continue;
                                }
                                let ausgang = match Aufnahme::starten(geraet) {
                                    Ok(a) => {
                                        let info = (a.name().to_string(), a.rate());
                                        aufnahme = Some(a);
                                        Ok(info)
                                    }
                                    Err(e) => Err(e),
                                };
                                let _ = antwort.send(ausgang);
                            }
                            Befehl::Status { antwort } => match &aufnahme {
                                Some(a) => {
                                    let proben =
                                        a.pegel().lock().map(|v| v.len()).unwrap_or_default();
                                    let _ = antwort.send((
                                        true,
                                        a.name().to_string(),
                                        a.rate(),
                                        proben,
                                    ));
                                }
                                None => {
                                    let _ = antwort.send((false, String::new(), 0, 0));
                                }
                            },
                            Befehl::Stop { antwort } => match aufnahme.take() {
                                Some(a) => {
                                    let info = (a.name().to_string(), a.rate(), a.wellen());
                                    let _ = antwort.send(Ok(info));
                                }
                                None => {
                                    let _ = antwort.send(Err("keine Aufnahme läuft".to_string()));
                                }
                            },
                        }
                    }
                })
                .expect("Mikrofonfaden lässt sich starten");
            Self { sender: tx }
        }
    }

    pub fn starten(geraet: Option<usize>) -> Result<(String, u32), String> {
        let (tx, rx) = channel();
        faden()
            .sender
            .send(Befehl::Start {
                geraet,
                antwort: tx,
            })
            .map_err(|_| "Mikrofonfaden ist tot".to_string())?;
        rx.recv()
            .map_err(|_| "Mikrofonfaden antwortet nicht".to_string())?
    }

    pub fn status() -> (bool, String, u32, usize) {
        let (tx, rx) = channel();
        if faden().sender.send(Befehl::Status { antwort: tx }).is_err() {
            return (false, String::new(), 0, 0);
        }
        rx.recv().unwrap_or((false, String::new(), 0, 0))
    }

    pub fn stoppen() -> Ernte {
        let (tx, rx) = channel();
        faden()
            .sender
            .send(Befehl::Stop { antwort: tx })
            .map_err(|_| "Mikrofonfaden ist tot".to_string())?;
        rx.recv()
            .map_err(|_| "Mikrofonfaden antwortet nicht".to_string())?
    }
}

// ── Türen ────────────────────────────────────────────────────────────────

/// Die fünf Mikrofon-Türen. Sie stehen immer — auch ohne Feature
/// `sound` (Paritäts-Doktrin: dieselben Türen für Menschen und
/// Agentinnen, ehrliche Absage statt unsichtbarer Tür).
pub fn register_mikro_tools(
    seam: &mut Seam,
    letzte: SharedMikro,
    provider: SharedAgentCfg,
    workspace: Arc<Workspace>,
) {
    // ── Geräte-Sicht ─────────────────────────────────────────────────
    seam.register(
        ToolSpec::simple(
            "mikro.geraete",
            "Eingabegeräte nennen (Index, Name, Kanäle, Satzrate) — die Grundlage für mikro.start",
        ),
        move |_| {
            #[cfg(feature = "sound")]
            {
                let liste: Vec<Value> = re_audio::backend::device::eingabe_geraete()
                    .into_iter()
                    .enumerate()
                    .map(|(i, (name, kanale, satzrate))| {
                        json!({ "index": i, "name": name, "kanale": kanale, "satzrate": satzrate })
                    })
                    .collect();
                Ok(json!({ "geraete": liste }))
            }
            #[cfg(not(feature = "sound"))]
            {
                Err("Mikrofon-Kasten ist nicht gebaut: Feature 'sound' fehlt (Editor mit --features sound starten)".to_string())
            }
        },
    );

    // ── Aufnahme ─────────────────────────────────────────────────────
    seam.register(
        ToolSpec::new(
            "mikro.start",
            "Aufnahme starten — 'geraet' (Index aus mikro.geraete) optional, sonst der Standardeingang",
            json!({ "typ": "object", "felder": {
                "geraet": { "typ": "integer" }
            } }),
        ),
        move |args| {
            #[cfg(feature = "sound")]
            {
                let geraet = args.get("geraet").and_then(|v| v.as_u64()).map(|v| v as usize);
                let (name, satzrate) = mikrofono::starten(geraet)?;
                Ok(json!({ "laeuft": true, "geraet": name, "satzrate": satzrate }))
            }
            #[cfg(not(feature = "sound"))]
            {
                let _ = args;
                Err("Mikrofon-Kasten ist nicht gebaut: Feature 'sound' fehlt (Editor mit --features sound starten)".to_string())
            }
        },
    );
    {
        let l = letzte.clone();
        seam.register(
            ToolSpec::simple(
                "mikro.status",
                "Läuft eine Aufnahme? Was liegt als letzte in der Schüssel?",
            ),
            move |_| {
                let l = lock_letzte(&l)?.clone();
                #[cfg(feature = "sound")]
                let (laeuft, geraet, satzrate, proben) = mikrofono::status();
                #[cfg(not(feature = "sound"))]
                let (laeuft, geraet, satzrate, proben) = (false, String::new(), 0u32, 0usize);
                Ok(json!({
                    "gebaut": cfg!(feature = "sound"),
                    "laeuft": laeuft,
                    "geraet": geraet,
                    "satzrate": satzrate,
                    "proben": proben,
                    "letzte": letzte_json(&l),
                }))
            },
        );
    }
    {
        let l = letzte.clone();
        let ws = workspace.clone();
        seam.register(
            ToolSpec::new(
                "mikro.stop",
                "Aufnahme stoppen, WAV in die Schüssel legen und nach 'ziel' schreiben \
                 (Standard 'mikrofon/aufnahme.wav'; '' = nur Schüssel)",
                json!({ "typ": "object", "felder": {
                    "ziel": { "typ": "string" }
                } }),
            ),
            move |args| {
                #[cfg(feature = "sound")]
                {
                    let (name, satzrate, pcm) = mikrofono::stoppen()?;
                    let wav = re_audio::wav::pcm16_wav(&pcm, satzrate)
                        .map_err(|e| format!("aufnahme: {e}"))?;
                    {
                        let mut schuessel = lock_letzte(&l)?;
                        schuessel.geraet = name.clone();
                        schuessel.satzrate = satzrate;
                        schuessel.frames = pcm.len();
                        schuessel.wav = wav.clone();
                    }
                    let ziel = args
                        .get("ziel")
                        .and_then(|v| v.as_str())
                        .unwrap_or("mikrofon/aufnahme.wav")
                        .trim()
                        .to_string();
                    let mut r = json!({
                        "geraet": name,
                        "satzrate": satzrate,
                        "frames": pcm.len(),
                        "dauer": dauer(pcm.len(), satzrate),
                        "bytes": wav.len(),
                        "pfad": Value::Null,
                    });
                    if !ziel.is_empty() {
                        let pfad = ws.resolve(&ziel)?;
                        if let Some(vater) = pfad.parent() {
                            std::fs::create_dir_all(vater)
                                .map_err(|e| format!("ordner {}: {e}", vater.display()))?;
                        }
                        // Atomar: tmp + rename, wie im Sequenzer.
                        let tmp = pfad.with_extension("wav.tmp");
                        std::fs::write(&tmp, &wav)
                            .map_err(|e| format!("schreiben {}: {e}", tmp.display()))?;
                        std::fs::rename(&tmp, &pfad)
                            .map_err(|e| format!("umbenennen -> {}: {e}", pfad.display()))?;
                        r["pfad"] = json!(ziel);
                    }
                    Ok(r)
                }
                #[cfg(not(feature = "sound"))]
                {
                    let _ = (args, &l, &ws);
                    Err("Mikrofon-Kasten ist nicht gebaut: Feature 'sound' fehlt (Editor mit --features sound starten)".to_string())
                }
            },
        );
    }

    // ── Hören: WAV -> Text über den Provider-Endpunkt ────────────────
    {
        let l = letzte.clone();
        let pv = provider.clone();
        let ws = workspace.clone();
        seam.register(
            ToolSpec::new(
                "mikro.hear",
                "Aufnahme verstehen: WAV (Standard: die letzte Aufnahme, alternativ \
                 'datei' aus der Workspace) an den OpenAI-kompatiblen Erkennungs-Endpunkt \
                 ('modell' optional) — gibt den erkannten Text zurück. Läuft auch ohne \
                 Feature 'sound', solange eine Datei genannt wird",
                json!({ "typ": "object", "felder": {
                    "datei": { "typ": "string" },
                    "modell": { "typ": "string" }
                } }),
            ),
            move |args| {
                let (quelle, wellen) =
                    if let Some(raw) = args
                        .get("datei")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.trim().is_empty())
                    {
                        let raw = raw.trim();
                        let pfad = ws.resolve(raw)?;
                        let daten = std::fs::read(&pfad)
                            .map_err(|e| format!("lesen {}: {e}", pfad.display()))?;
                        (raw.to_string(), daten)
                    } else {
                        let schuessel = lock_letzte(&l)?;
                        if schuessel.wav.is_empty() {
                            return Err(
                                "keine Aufnahme — erst mikro.start/mikro.stop, oder 'datei' auf eine Workspace-WAV nennen"
                                    .to_string(),
                            );
                        }
                        (
                            format!("aufnahme:{}", schuessel.geraet),
                            schuessel.wav.clone(),
                        )
                    };
                if wellen.is_empty() {
                    return Err("Wellen sind leer".to_string());
                }
                if wellen.len() > 32 * 1024 * 1024 {
                    return Err("Wellen über 32 MiB".to_string());
                }
                let konfig = pv
                    .lock()
                    .map_err(|_| "Agent-Konfiguration-Sperre vergiftet".to_string())?
                    .konfig
                    .clone()
                    .ok_or(concat!(
                        "kein Provider konfiguriert — agent.config oder ",
                        "RE_AGENT_KIND/RE_AGENT_BASE_URL/RE_AGENT_MODEL"
                    ))?;
                let modell = args
                    .get("modell")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let anbieter = re_agent::HttpProvider::new(konfig);
                let text = anbieter
                    .transkription(&wellen, &modell)
                    .map_err(|e| format!("Provider: {e}"))?;
                Ok(json!({
                    "text": text,
                    "zeichen": text.chars().count(),
                    "quelle": quelle,
                }))
            },
        );
    }
}

// ── Plugin ───────────────────────────────────────────────────────────────

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `mikro.*`-Türen über der
/// Aufnahme-Schiene. Kiste UE14 gab den Aufnahme- und Schall-Türen
/// zusammen das Panel `klang` — ein Pult für Aufnahme, Hören und die
/// reine Raum-Akustik; es ist hier angemeldet, weil die Aufnahme den
/// Lebenslauf-Halter hat, die `schall.*`-Türen aber dieselbe Kappe
/// bedienen (beide Kasten hängen in jedem Profil).
pub struct MikroPlugin {
    desc: PluginDescriptor,
    letzte: SharedMikro,
    provider: SharedAgentCfg,
    workspace: Arc<Workspace>,
}

impl MikroPlugin {
    pub fn new(workspace: Arc<Workspace>, provider: SharedAgentCfg) -> Self {
        Self {
            desc: mikro_descriptor(),
            letzte: Arc::new(Mutex::new(LetzteAufnahme::default())),
            provider,
            workspace,
        }
    }
}

impl EnginePlugin for MikroPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_mikro_tools(
            &mut seam,
            self.letzte.clone(),
            self.provider.clone(),
            self.workspace.clone(),
        );
        // Kiste UE12: Mikrofon und Raum-Akustik bekommen ein gemeinsames
        // Pult — zehn Türen, dieselben Türen wie für die Agentin. Nichts
        // ist default-sichtbar: die Fläche holt sich ihren Platz über
        // `editor.panels.sicht`.
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "klang".into(),
                title: "Klang".into(),
                capabilities: vec![
                    "mikro.geraete".into(),
                    "mikro.hear".into(),
                    "mikro.start".into(),
                    "mikro.status".into(),
                    "mikro.stop".into(),
                    "schall.bett".into(),
                    "schall.betten".into(),
                    "schall.hall".into(),
                    "schall.lage".into(),
                    "schall.ort".into(),
                ],
                default_visible: false,
            },
        )?;
        Ok(())
    }
}

// ── Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::AgentCfg;
    use re_agent::capability::CapabilityRegistry;
    use re_plugin::DirectDock;

    /// Registry mit den fünf Mikrofon-Türen, eigener Workspace-Ordner
    /// unter dem Temp-Verzeichnis (das die Projekt-Regel auf
    /// .tmp/rustengine lenkt).
    fn apparat(marken: &str) -> (CapabilityRegistry, Arc<Workspace>, std::path::PathBuf) {
        let ordner =
            std::env::temp_dir().join(format!("re-mikro-{}-{}", std::process::id(), marken));
        std::fs::remove_dir_all(&ordner).ok();
        std::fs::create_dir_all(&ordner).unwrap();
        let ws = Arc::new(Workspace::new(&ordner));
        let provider: SharedAgentCfg = Arc::new(Mutex::new(AgentCfg::default()));
        let letzte: SharedMikro = Arc::new(Mutex::new(LetzteAufnahme::default()));
        let mut reg = CapabilityRegistry::new();
        {
            let mut dock = DirectDock(&mut reg);
            let mut seam = Seam::new(&mut dock, mikro_descriptor());
            register_mikro_tools(&mut seam, letzte, provider, ws.clone());
        }
        (reg, ws, ordner)
    }

    #[test]
    fn funf_tueren_stehen_bereit() {
        let (reg, _ws, ordner) = apparat("tueren");
        for name in [
            "mikro.geraete",
            "mikro.start",
            "mikro.status",
            "mikro.stop",
            "mikro.hear",
        ] {
            assert!(reg.has(name), "{name} fehlt");
        }
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn status_meldet_die_leere_schuessel() {
        let (reg, _ws, ordner) = apparat("status");
        let r = reg.call("mikro.status", json!({})).unwrap();
        assert_eq!(r["laeuft"], json!(false));
        assert_eq!(r["letzte"], Value::Null);
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[cfg(not(feature = "sound"))]
    #[test]
    fn ohne_bau_sagt_die_aufnahme_schiene_ehrlich_ab() {
        // Parität: Die Türen stehen, aber ohne cpal-Pfad kommt nur
        // eine klare Ansage — nie Verschweigen.
        let (reg, _ws, ordner) = apparat("abage");
        for name in ["mikro.geraete", "mikro.start", "mikro.stop"] {
            let e = reg
                .call(name, json!({}))
                .expect_err("ohne Feature muss abgelehnt werden");
            assert!(e.to_string().contains("'sound'"), "{name}: {e}");
        }
        let r = reg.call("mikro.status", json!({})).unwrap();
        assert_eq!(r["gebaut"], json!(false));
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[cfg(feature = "sound")]
    #[test]
    fn mit_bau_ist_die_welt_offen_oder_ehrlich() {
        // Mit Feature: Geräte nennen klagt nie, stop ohne start
        // sagt klar ab. Ob ein Mikrofon da ist, entscheidet die
        // Maschine — nicht unser Schweigen.
        let (reg, _ws, ordner) = apparat("gebaut");
        reg.call("mikro.geraete", json!({})).unwrap();
        let r = reg.call("mikro.status", json!({})).unwrap();
        assert_eq!(r["gebaut"], json!(true));
        let e = reg
            .call("mikro.stop", json!({}))
            .expect_err("ohne laufende Aufnahme darf nichts geerntet werden");
        assert!(e.to_string().contains("keine Aufnahme läuft"), "{e}");
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn hear_ohne_aufnahme_und_ohne_datei_sagt_ab() {
        let (reg, _ws, ordner) = apparat("hear-leer");
        let e = reg
            .call("mikro.hear", json!({}))
            .expect_err("ohne Material darf kein Netz gefragt werden");
        assert!(e.to_string().contains("keine Aufnahme"), "{e}");
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn hear_mit_datei_ohne_provider_sagt_ab() {
        // Die Datei-Tür läuft ohne Mikrofon-Kasten — aber ohne
        // von Menschenhand gesetzten Endpunkt endet sie ehrlich.
        let (reg, ws, ordner) = apparat("hear-ohne");
        let wav = re_audio::wav::pcm16_wav(&[0.1, -0.2, 0.3], 48_000).unwrap();
        std::fs::write(ws.resolve("ton.wav").unwrap(), &wav).unwrap();
        let e = reg
            .call("mikro.hear", json!({ "datei": "ton.wav" }))
            .expect_err("ohne Provider darf kein Socket entstehen");
        assert!(e.to_string().contains("kein Provider"), "{e}");
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn hear_liest_dateifehler_ehrlich() {
        let (reg, _ws, ordner) = apparat("hear-fehlt");
        let e = reg
            .call("mikro.hear", json!({ "datei": "weg.wav" }))
            .expect_err("fehlende Datei ist ein Fehler, keine Leere");
        assert!(e.to_string().contains("lesen"), "{e}");
        std::fs::remove_dir_all(&ordner).ok();
    }
}
