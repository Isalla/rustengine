//! Kompositionswurzel des Editors (M4).
//!
//! [`EditorContext`] hält alle geteilten Handles — Editor-Zustand,
//! Undo-Stack, Projekt-Dokument, ECS-Welt und Component-Registry — und
//! vereint sie in *einer* [`CapabilityRegistry`]. GUI, Konsole und
//! Agentin nutzen exakt denselben Einstieg (doppelte Adressierbarkeit,
//! M11): jede Fähigkeit, die das Fenster später per Knopf auslöst, ist
//! bereits über die Registry adressierbar und umgekehrt.

use std::sync::{Arc, Mutex};

use glam::Vec3;
use re_agent::capability::CapabilityRegistry;
use re_agent::ToolSpec;
use re_core::transform::Transform;
use re_ecs::World;
use re_plugin::{PluginHost, PluginSet};
use serde_json::Value;

use crate::anim::{AnimPlugin, SharedAnimDoc};
use crate::layout::LayoutManifest;
use crate::outliner::SharedWorld;
use crate::plugin::{
    builtin_panels, registry_audit, EditorCapabilityDock, EditorPanelDock, SharedPanelCatalog,
};
use crate::project::ProjectDoc;
use crate::scene_view::BoneTable;
use crate::vfx::{SharedVfxDoc, VfxPlugin};
use crate::workspace::Workspace;
use crate::{
    register_editor_tools, register_import_tools, register_outliner_tools, register_project_tools,
    register_undo_tools, CommandStack, ComponentRegistry, EditorState, Name, SharedCommandStack,
    SharedEditorState, SharedProjectDoc, SharedRegistry, Visible,
};

/// Historien-Tiefe des Standard-Undo-Stacks.
const UNDO_LIMIT: usize = 128;

/// Alle Editor-Handles plus die eine Registry, die sie adressiert.
pub struct EditorContext {
    pub state: SharedEditorState,
    pub undo: SharedCommandStack<EditorState>,
    pub project: SharedProjectDoc,
    pub world: SharedWorld,
    pub registry: SharedRegistry,
    pub vfx: SharedVfxDoc,
    pub anim: SharedAnimDoc,
    pub workspace: Arc<Workspace>,
    pub capabilities: CapabilityRegistry,
    /// Panel-Katalog als gemeinsame Zelle: Kern-Panels plus die der
    /// Stufen-1-Plugins (und, mit Feature `dynamic`, der später
    /// geladenen). Jedes Eintrag nennt mindestens eine Capability-Tür
    /// (ADR-0007).
    pub panels: SharedPanelCatalog,
    /// Handles dynamischer Bibliotheken (Stufe 2, Feature `dynamic`):
    /// sie halten jede `.so` so lange im Adressraum, wie ihre
    /// Werkzeuge leben — ein Entladen wäre der hängende Zeiger.
    #[cfg(feature = "dynamic")]
    pub plugin_halte: crate::dynplugin::HalteZelle,

    /// Wasm-Sandkasten-Zelle (ADR-0007 Stufe 3): geladene Module leben
    /// so lange wie der Editor; `plugin.wasm.*` greift durch sie hindurch.
    pub wasm_zelle: crate::wasmplug::WasmZelle,
    /// Was `plugin.list` meldet: die Dateinamen in Ladeordnung.
    #[cfg(feature = "dynamic")]
    pub plugin_liste: crate::dynplugin::ListeZelle,
    /// Raster-Einstellungen des Level-Editors (Panel und Werkzeuge
    /// teilen denselben Stand).
    pub level: crate::level::SharedLevelSettings,
    /// Sequenzer-Dokument (Spuren fuer Kamera, Eigenschaft, Anim, FX).
    pub seq: crate::seq::SharedSeqDoc,
    /// M15-1: die Sequenz-Bibliothek — eine Zelle fuer die aktive
    /// Sequenz; Tueren und Panel teilen sie (keine zweite Wahrheit).
    pub seq_bibliothek: crate::seq::SharedSeqBibliothek,
    /// M15-3: der Laufzeit-Spieler — eine Zelle fuer seine eigene Uhr;
    /// die Tueren `cutscene.*` und der Application-Takt teilen sie.
    pub cutscene: crate::seq::SharedCutscenePlayer,
    /// Audio-Dokument (Busse und Klang-Ereignisse des Audio-Editors).
    pub audio: crate::audio::SharedAudioDoc,
    /// Live-Mischer des Editors (Stimmen, Takt, letzte Mix-Statistik).
    pub audio_engine: crate::audio::SharedAudioEngine,
    /// Verhaltens-Dokument (Zustandsmaschine des Verhalten-Editors).
    pub behavior: crate::behavior::SharedBehaviorDoc,
    /// Lebender Simulator (Position, Blackboard, Spur, Takt).
    pub behavior_sim: crate::behavior::SharedBehaviorSim,
    /// Navigations-Dokument (Raster und Blockliste des Navigation-Editors).
    pub nav: crate::nav::SharedNavDoc,
    /// Vorschau der letzten Pfad-Anfrage (kein Historieneintrag).
    pub nav_preview: crate::nav::SharedNavPreview,
    /// Terrain-Dokument (Höhentabelle des Terrain-Editors).
    pub terrain: crate::terrain::SharedTerrainDoc,
    /// Rollender Profiler (Frame-Zeiten und Abschnitte der Hauptschleife).
    pub prof: crate::profile::SharedProfiler,
    /// Rollende Absturz-Spur (Krümel der Hauptschleife für den Bericht).
    pub spur: crate::absturz::SharedSpur,
    /// RTS-Vertikale: die spielbare Scheibe (Auswahl, Befehle, Handoff).
    pub scheibe: crate::rts::SharedScheibe,
    /// Gischt-Verbraucher: dieselbe Sammlung, die die `gischt.*`-Türen
    /// füllen — der Bildpfad holt über diesen Handle die Charge ab.
    pub gischt: crate::gischt::SharedGischt,
    /// Materialgraph-Dokument (Knoten und Kanalausgaenge).
    pub material: crate::material::SharedMaterialDoc,
    /// M27 Kiste 1: die Substanz-Tafel — eine Zelle fuer alles:
    /// Tueren, spaeter Panel und Shader; `substanz.lesen` und
    /// `substanz.setzen` teilen denselben Stand.
    pub substanz: crate::substanz::SharedSubstanzTafel,
    /// Die zentrale Provider-Einstellung (Box AG): eine Zelle fuer
    /// alles — Panel, Fenster, Agentin; `agent.run` verweigert ohne
    /// sie ehrlich.
    pub agent_cfg: SharedAgentCfg,
    /// M11 Stimmen-Kasten: die Konfiguration der Stimmen-Schiene (ohne
    /// Basis-URL der lokale Referenzkern, mit ihm ein http-TTS-Endpunkt).
    /// Panel, Tueren und Dialogkette lesen denselben Stand.
    pub stimm_konfig: crate::voice::SharedStimmKonfig,
    /// Box AH: das Engine-Blatt — die flachen zentralen
    /// Engine-Einstellungen, die im Engine-Fenster liegen und in der
    /// Engine-Datei wohnen.
    pub engine_cfg: crate::settings::SharedEngineDoc,
    /// Die Datei, in die das Blatt schreibt; `None` = persistence
    /// ehrlich aus (keine RE_ENGINE_SETTINGS, kein HOME/XDG).
    pub engine_datei: Option<std::path::PathBuf>,
    /// Die zwei zentralen Fenster: Engine und Projekt — Flaggen,
    /// die `settings.window` setzt und der Viewport liest.
    pub fenster: crate::settings::SharedFenster,
    /// Wunsch-Tab (Panel-Id), den `editor.tab.aktivieren` stellt und
    /// der Rahmen im nächsten Takt in den Dock-Baum umsetzt — damit
    /// auch die Agentin Fenstergruppen holen kann, nicht nur die Maus.
    pub tab_wunsch: SharedTabWunsch,
    /// Dock-Kompass (Kiste UE6): Umschalt-Wünsche (Panel, sichtbar)
    /// legt jede Hand in `anfragen`, der Rahmen nimmt sie beim nächsten
    /// Takt an und meldet in `sichtbar`, welche Flächen er zeigt.
    pub dock: SharedDockZustand,
}

/// Eine angeforderte Tab-Aktivierung: die Panel-Id oder None.
pub type SharedTabWunsch = Arc<Mutex<Option<String>>>;

/// Der geteilte Dock-Zustand (Kiste UE6) — eine Zelle für Maus und
/// Agentin, nach dem Muster der Fenster-Flaggen.
#[derive(Clone, Debug, Default)]
pub struct DockZustand {
    /// Offene Umschalt-Wünsche: (Panel-Id, soll sichtbar sein).
    pub anfragen: Vec<(String, bool)>,
    /// Was der Rahmen gerade zeigt — vom Rahmen gemeldet, für Türen
    /// und Menümarken dieselbe Wahrheit.
    pub sichtbar: Vec<String>,
}

/// Die Dock-Zelle (Arc — Türen, Menümarken und Rahmen teilen sie).
pub type SharedDockZustand = Arc<Mutex<DockZustand>>;

/// Die zentrale Provider-Einstellung (Box AG): genau ein Ort gilt
/// fuer alle — Panels und Fenster lesen dieselbe Zelle, `agent.run`
/// und spaetere KI-Ketten (Sprachsteuerung, KI-Sound) zapfen genau
/// hier, und `agent.config` ist die einzige Schraube. Beim Start
/// booten erst die Engine-Datei, dann die Umgebung (RE_AGENT_*) in
/// dieselbe Zelle — die Umgebung hat das letzte Wort.
#[derive(Clone, Debug, Default)]
pub struct AgentCfg {
    pub konfig: Option<re_agent::ProviderConfig>,
    /// Woher sie kommt: None = keine, "datei" = Provider-Abschnitt
    /// der Engine-Datei, "umgebung" = RE_AGENT_*, "sitzung" = von
    /// `agent.config` in diesem Lauf gesetzt.
    pub quelle: Option<&'static str>,
}

/// Die Konfigurations-Zelle (Arc — Tueren, Fenster und Panels teilen
/// genau diese eine).
pub type SharedAgentCfg = Arc<Mutex<AgentCfg>>;

/// Provider-Art aus Tuer-Text — die eine Schranke, die jeder Anwender
/// durchlaufen muss (`agent.config` wie die Umgebung).
pub fn agentart_aus_text(s: &str) -> Result<re_agent::ProviderKind, String> {
    match s.to_lowercase().as_str() {
        "ollama" => Ok(re_agent::ProviderKind::Ollama),
        "llama" | "llama.cpp" | "llamacpp" => Ok(re_agent::ProviderKind::LlamaCpp),
        "openai" | "openai_compatible" => Ok(re_agent::ProviderKind::OpenAiCompatible),
        "system" | "ross" => Ok(re_agent::ProviderKind::System),
        fremd => Err(format!(
            "Provider-Art '{fremd}' hat noch keinen http-Transport"
        )),
    }
}

fn art_name(art: re_agent::ProviderKind) -> &'static str {
    match art {
        re_agent::ProviderKind::Ollama => "ollama",
        re_agent::ProviderKind::LlamaCpp => "llama",
        re_agent::ProviderKind::OpenAiCompatible => "openai",
        re_agent::ProviderKind::Anthropic => "anthropic",
        re_agent::ProviderKind::McpBridge => "mcp_bridge",
        re_agent::ProviderKind::System => "system",
    }
}

/// Der Bericht der zentralen Einstellung: Namen und Herkunft — der
/// Name der Schluessel-Variable, niemals ihr Wert.
pub fn agent_bericht(cfg: &AgentCfg) -> serde_json::Value {
    match &cfg.konfig {
        None => serde_json::json!({ "gesetzt": false, "quelle": "keine" }),
        Some(k) => serde_json::json!({
            "gesetzt": true,
            "quelle": cfg.quelle.unwrap_or("unbekannt"),
            "kind": art_name(k.kind),
            "base_url": k.base_url,
            "model": k.model,
            "api_key_env": k.api_key_env,
        }),
    }
}

/// Der zentrale Boot aus der Umgebung: ein voelliges Trio
/// (RE_AGENT_KIND, RE_AGENT_BASE_URL, RE_AGENT_MODEL, optional
/// RE_AGENT_API_KEY_ENV) kommt an; halbe Sachen und https
/// verwerfen ehrlich — lieber keine als eine kaputte Einstellung.
/// Die Nachschlage-Funktion ist Parameter, damit Tests die echte
/// Umgebung nicht anfassen.
pub fn agent_cfg_aus_umgebung(
    mut nachschlagen: impl FnMut(&str) -> Option<String>,
) -> Option<(re_agent::ProviderConfig, &'static str)> {
    let art = nachschlagen("RE_AGENT_KIND")?;
    let basis = nachschlagen("RE_AGENT_BASE_URL")?;
    let modell = nachschlagen("RE_AGENT_MODEL")?;
    let art = match agentart_aus_text(&art) {
        Ok(a) => a,
        Err(fehler) => {
            tracing::warn!(problem = %fehler, "RE_AGENT_KIND verworfen");
            return None;
        }
    };
    if !basis.starts_with("http://") {
        tracing::warn!(problem = %basis, "RE_AGENT_BASE_URL muss http:// sein — verworfen");
        return None;
    }
    Some((
        re_agent::ProviderConfig {
            kind: art,
            base_url: basis,
            model: modell,
            api_key_env: nachschlagen("RE_AGENT_API_KEY_ENV"),
        },
        "umgebung",
    ))
}

/// Blockt jede Werkzeug-Ruefung ab (Standard von `agent.run`, wenn die
/// Tuer nicht ausdruecklich `approve: true` traegt — die Agentin darf
/// ohne Freigabe nur lesen, was der Provider schon weiss).
struct NichtsGenehmigt;

impl re_agent::PermissionHook for NichtsGenehmigt {
    fn approve(&mut self, _tool: &str, _args: &serde_json::Value) -> bool {
        false
    }
}

impl EditorContext {
    /// Kontext mit leerer Welt, Startkamera und den eingebauten
    /// inspizierbaren Components (`Transform`, `Name`, `Visible`).
    /// Bootet aus der Umgebung: Engine-Datei zuerst, RE_AGENT_* hat
    /// das letzte Wort.
    pub fn new(start: Vec3) -> Self {
        let boot = crate::settings::engine_laden(crate::settings::engine_datei_pfad().as_deref());
        let umgebung = agent_cfg_aus_umgebung(|k| std::env::var(k).ok());
        Self::new_gebootet(start, boot, umgebung)
    }

    /// Der Konstruktor mit offenem Boot: Tests bauen ihre Welt aus
    /// expliziten Teilen, statt die Prozessumgebung anzufassen —
    /// Parallelitaet ohne Wettlauf um die Umgebung.
    pub fn new_gebootet(
        start: Vec3,
        boot: crate::settings::EngineBoot,
        umgebung: Option<(re_agent::ProviderConfig, &'static str)>,
    ) -> Self {
        Self::new_gebootet_mit_workspace(
            start,
            boot,
            umgebung,
            Arc::new(Workspace::from_env_or_cwd()),
        )
    }

    /// Wie `new_gebootet`, aber mit gesetzter Workspace-Wurzel:
    /// Bibliotheks-Tests bauen ihre Sandkiste selbst, die
    /// Prozessumgebung (RE_WORKSPACE_ROOT) bleibt unberuehrt.
    pub fn new_gebootet_mit_workspace(
        start: Vec3,
        boot: crate::settings::EngineBoot,
        umgebung: Option<(re_agent::ProviderConfig, &'static str)>,
        workspace: Arc<Workspace>,
    ) -> Self {
        let state: SharedEditorState = Arc::new(Mutex::new(EditorState::new(start)));
        let undo: SharedCommandStack<EditorState> =
            Arc::new(Mutex::new(CommandStack::new(UNDO_LIMIT)));
        let project: SharedProjectDoc = Arc::new(Mutex::new(ProjectDoc::new_empty()));
        let world: SharedWorld = Arc::new(Mutex::new(World::new()));
        let vfx: SharedVfxDoc = Arc::new(Mutex::new(crate::vfx::VfxDoc::new()));
        let anim: SharedAnimDoc = Arc::new(Mutex::new(crate::anim::AnimDoc::new()));
        let seq_bibliothek: crate::seq::SharedSeqBibliothek =
            Arc::new(Mutex::new(crate::seq::SeqBibliothek::default()));
        let cutscene: crate::seq::SharedCutscenePlayer =
            Arc::new(Mutex::new(crate::seq::CutscenePlayer::default()));

        let mut reg = ComponentRegistry::new();
        reg.register_standard::<Transform>("Transform");
        reg.register::<Name>("Name");
        reg.register_standard::<Visible>("Visible");
        // PickBox (Box O): ueber ecs.entity.set konfigurierbar, von
        // level.pick/level.pick.rect ausgewertet; Vorgabe ueber ecs.component.add.
        reg.register_standard::<crate::level::PickBox>("PickBox");
        let registry: SharedRegistry = Arc::new(reg);

        let mut capabilities = CapabilityRegistry::new();
        // M16 1b: Gastgeber-Filter — zielt das offene Projekt auf eine
        // Plattform, die eine Tuer nicht traegt, antwortet diese ab, bevor
        // sie laeuft (Grund und Ziel im Text). Ohne geladenes Projekt gilt
        // die volle Auslage des Wirts. Der Filter haengt an der Tafel
        // selbst, damit Fenster, Agentin und Waite-Gast dieselbe Absage
        // hoeren — Paritaet: Tueren verschwinden nie, sie sagen ab.
        {
            let blatt = project.clone();
            capabilities.set_veto(move |name| {
                let ok = blatt.lock().ok()?;
                crate::vorlage::absage(ok.project.as_ref(), name)
            });
        }
        // Das Audit-Werkzeug meldet sich zuerst an — es rechnet live,
        // nicht als Boot-Snapshot: was später dynamisch angemeldet
        // wird (Stufe 2, Feature `dynamic`), bleibt darin sichtbar.
        // Der Panel-Katalog ist dieselbe Zelle, die `ctx.panels` trägt.
        let caps_fuer_audit = capabilities.clone();
        let panels: SharedPanelCatalog = Arc::new(Mutex::new(Vec::new()));
        {
            let zelle = Arc::clone(&panels);
            let vorlage = Arc::clone(&project);
            capabilities.register(
                ToolSpec::simple(
                    "editor.registry.audit",
                    "Audit der doppelten Adressierbarkeit: Panel-Türen, Preset-Bindungen (ADR-0007) und Vorlagen-Profile (M16)",
                ),
                move |_| {
                    let presets: Vec<LayoutManifest> = ["default", "ue5", "vfx", "anim"]
                        .iter()
                        .filter_map(|n| LayoutManifest::embedded_named(n).ok())
                        .collect();
                    let pan = zelle
                        .lock()
                        .map_err(|_| "Audit-Zelle defekt".to_string())?;
                    let mut bericht = registry_audit(&caps_fuer_audit, &pan, &presets).to_value();
                    drop(pan);
                    // M16: derselbe live-Charakter für die Ziel-Tafel — welche
                    // Türen ein Ziel trägt, und was das offene Projekt wählt.
                    let blatt = vorlage
                        .lock()
                        .map_err(|_| "Projekt-Sperre vergiftet".to_string())?;
                    bericht["profile"] =
                        crate::vorlage::profil_bericht(&caps_fuer_audit, blatt.project.as_ref());
                    drop(blatt);
                    Ok(bericht)
                },
            );
        }
        // Box AF: Generation-Telemetrie — dieselbe Zelle, die jede
        // Registry-Tuer anschlaegt, jetzt adressierbar fuer Bericht,
        // Reset und Deckel-Politik. Die telemetry.*-Tueren selbst
        // sind deckelfrei (sonst deckelt sich das Reset selbst).
        {
            let u = capabilities.usage();
            capabilities.register(
                ToolSpec::simple(
                    "telemetry.get",
                    "Bericht der Laufbuchhaltung: Deckel, Summen pro Art, letzte Zeilen",
                ),
                move |_| Ok(u.report()),
            );
        }
        {
            let u = capabilities.usage();
            capabilities.register(
                ToolSpec::simple(
                    "telemetry.reset",
                    "Buchhaltung nullen (neuer Lauf) — die Deckel-Politik bleibt stehen",
                ),
                move |_| {
                    u.reset();
                    Ok(u.report())
                },
            );
        }
        {
            let u = capabilities.usage();
            capabilities.register(
                ToolSpec::new(
                    "telemetry.policy",
                    "Deckel setzen (null oder fehlend = offen): 'max_tool_calls', \
                     'max_tool_ms', 'max_provider_calls', 'max_provider_ms'",
                    serde_json::json!({ "typ": "object", "felder": {
                        "max_tool_calls": { "typ": "integer" },
                        "max_tool_ms": { "typ": "number" },
                        "max_provider_calls": { "typ": "integer" },
                        "max_provider_ms": { "typ": "number" }
                    } }),
                ),
                move |args| {
                    let ganzzahlig = |f: &str| -> Result<Option<usize>, String> {
                        match args.get(f) {
                            None | Some(Value::Null) => Ok(None),
                            Some(v) => Ok(Some(
                                v.as_u64()
                                    .ok_or(format!("'{f}' muss eine Zahl oder null sein"))?
                                    as usize,
                            )),
                        }
                    };
                    let reel = |f: &str| -> Result<Option<f64>, String> {
                        match args.get(f) {
                            None | Some(Value::Null) => Ok(None),
                            Some(v) => {
                                let x = v
                                    .as_f64()
                                    .ok_or(format!("'{f}' muss eine Zahl oder null sein"))?;
                                if !x.is_finite() || x < 0.0 {
                                    return Err(format!("'{f}' muss >= 0 sein"));
                                }
                                Ok(Some(x))
                            }
                        }
                    };
                    let policy = re_agent::UsagePolicy {
                        max_tool_calls: ganzzahlig("max_tool_calls")?,
                        max_tool_ms: reel("max_tool_ms")?,
                        max_provider_calls: ganzzahlig("max_provider_calls")?,
                        max_provider_ms: reel("max_provider_ms")?,
                    };
                    u.set_policy(policy);
                    Ok(u.report())
                },
            );
        }
        // Box AG: die Agentin durch die Registry — Konfiguration
        // setzen und einen Lauf starten, durch dieselben Tueren fuer
        // Maus, Konsole, MCP und Agentin. Der Lauf ruftwerkzeuge
        // durch dieselbe Tafel (die Registry-Zelle ist Arc-teilbar),
        // und die Telemetrie-Deckel aus Box AF deckeln ihn mit.
        // Box AH: was die Engine-Datei mitbringt, bootet zuerst —
        // das Blatt und der Provider-Abschnitt in seine eine Zelle.
        let engine_cfg: crate::settings::SharedEngineDoc = Arc::new(Mutex::new(boot.doc));
        let engine_datei = boot.datei;
        let agent_cfg: SharedAgentCfg = Arc::new(Mutex::new(AgentCfg::default()));
        let fenster: crate::settings::SharedFenster =
            Arc::new(Mutex::new(crate::settings::FensterFlagge::default()));
        let tab_wunsch: SharedTabWunsch = Arc::new(Mutex::new(None));
        let dock: SharedDockZustand = Arc::new(Mutex::new(DockZustand::default()));
        if let Some(konfig) = boot.provider {
            let mut zelle = agent_cfg.lock().expect("Agent-Konfiguration-Sperre");
            zelle.konfig = Some(konfig);
            zelle.quelle = Some("datei");
        }
        // Der zentrale Boot: was die Umgebung mitbringt, steht ab
        // jetzt in genau dieser einen Zelle — Panels, Fenster und
        // Agentin lesen dasselbe, `agent.config` ueberschreibt.
        if let Some((konfig, quelle)) = umgebung {
            let mut zelle = agent_cfg.lock().expect("Agent-Konfiguration-Sperre");
            zelle.konfig = Some(konfig);
            zelle.quelle = Some(quelle);
        }
        // M11 Stimmen-Kasten: die RE_VOICE_*-Umgebung bootet in ihre
        // eigene Zelle — voice.config ueberschreibt in diesem Lauf.
        let stimm_konfig: crate::voice::SharedStimmKonfig =
            Arc::new(Mutex::new(crate::voice::StimmKonfig::aus_umgebung()));
        {
            let cfg = agent_cfg.clone();
            let engine_doc = engine_cfg.clone();
            let engine_pfad = engine_datei.clone();
            capabilities.register(
                ToolSpec::new(
                    "agent.config",
                    "Die EINE zentrale Provider-Einstellung setzen (gilt für Panels, Fenster und Agentin): kind 'ollama' | 'llama' | 'openai', base_url (nur http://), model, optional api_key_env",
                    serde_json::json!({ "typ": "object", "felder": {
                        "kind": { "typ": "string" },
                        "base_url": { "typ": "string" },
                        "model": { "typ": "string" },
                        "api_key_env": { "typ": "string" }
                    } }),
                ),
                move |args| {
                    let text = |f: &str| -> Result<String, String> {
                        args.get(f)
                            .and_then(|v| v.as_str())
                            .map(String::from)
                            .ok_or_else(|| format!("'{f}' fehlt"))
                    };
                    let art = agentart_aus_text(&text("kind")?)?;
                    let basis = text("base_url")?;
                    if !basis.starts_with("http://") {
                        return Err(
                            "nur http://-Endpunkte (TLS uebernimmt ein lokaler Proxy)".to_string()
                        );
                    }
                    let schluessel = args
                        .get("api_key_env")
                        .and_then(|v| v.as_str())
                        .map(String::from);
                    let konfig = re_agent::ProviderConfig {
                        kind: art,
                        base_url: basis,
                        model: text("model")?,
                        api_key_env: schluessel,
                    };
                    {
                        let mut zelle = cfg.lock().expect("Agent-Konfiguration-Sperre");
                        *zelle = AgentCfg {
                            konfig: Some(konfig.clone()),
                            quelle: Some("sitzung"),
                        };
                    }
                    // Box AH: die eine Zelle liegt auch in der
                    // Engine-Datei — nach dem naechsten Start zeigt
                    // das Engine-Fenster genau das, was hier gesetzt
                    // wurde. Ein Schreibfehler wird gemeldet, nicht
                    // versteckt.
                    let mut bericht = agent_bericht(&cfg.lock().expect("Agent-Konfiguration-Sperre"));
                    let dokument = engine_doc.lock().expect("Engine-Einstellungen-Sperre");
                    let persistent =
                        crate::settings::engine_speichern(engine_pfad.as_deref(), &dokument, Some(&konfig));
                    drop(dokument);
                    if let Err(fehler) = &persistent {
                        tracing::warn!(problem = %fehler, "Engine-Datei nicht geschrieben");
                    }
                    bericht["persistiert"] = serde_json::json!(persistent.is_ok());
                    Ok(bericht)
                },
            );
        }
        {
            let cfg = agent_cfg.clone();
            capabilities.register(
                ToolSpec::simple(
                    "agent.config.get",
                    "Die eine zentrale Provider-Einstellung melden: kind, base_url, model, api_key_env und woher sie kommt (datei/umgebung/sitzung) — niemals den Schlüsselwert",
                ),
                move |_| Ok(agent_bericht(&cfg.lock().expect("Agent-Konfiguration-Sperre"))),
            );
        }
        // Box AH: die zentralen Einstellungen — Engine-Blatt (mit
        // Datei) und Projekt-Blatt (wandert im .wbproj mit), plus die
        // Fenster-Flaggen. Fenster und Agentin gehen durch
        // genau dieselben Tueren (Paritaets-Doktrin).
        {
            let doc = engine_cfg.clone();
            let pfad = engine_datei.clone();
            capabilities.register(
                ToolSpec::simple(
                    "engine.cfg.list",
                    "Das Engine-Blatt melden: alle zentralen Engine-Einstellungen als sortierte Paare plus die Datei, in der sie liegen",
                ),
                move |_| {
                    let d = doc.lock().expect("Engine-Einstellungen-Sperre");
                    Ok(serde_json::json!({
                        "felder": d.bericht(),
                        "datei": pfad
                            .as_ref()
                            .map_or_else(|| "keine".to_string(), |p| p.display().to_string()),
                    }))
                },
            );
        }
        {
            let doc = engine_cfg.clone();
            capabilities.register(
                ToolSpec::new(
                    "engine.cfg.get",
                    "Ein Feld des Engine-Blatts abfragen (schluessel) — ehrlicher Fehler, wenn es das Feld nicht gibt",
                    serde_json::json!({ "typ": "object", "felder": {
                        "schluessel": { "typ": "string" }
                    } }),
                ),
                move |args| {
                    let schluessel = args
                        .get("schluessel")
                        .and_then(|v| v.as_str())
                        .ok_or("'schluessel' fehlt")?;
                    let d = doc.lock().expect("Engine-Einstellungen-Sperre");
                    d.get(schluessel)
                        .cloned()
                        .map(|wert| serde_json::json!({ "schluessel": schluessel, "wert": wert }))
                        .ok_or_else(|| format!("kein Engine-Feld '{schluessel}'"))
                },
            );
        }
        {
            let doc = engine_cfg.clone();
            let pfad = engine_datei.clone();
            let agent = agent_cfg.clone();
            capabilities.register(
                ToolSpec::new(
                    "engine.cfg.set",
                    "Ein zentrales Engine-Feld setzen (schluessel, wert als JSON) und in die Engine-Datei schreiben — der Provider laeuft dagegen durch agent.config",
                    serde_json::json!({ "typ": "object", "felder": {
                        "schluessel": { "typ": "string" },
                        "wert": {}
                    } }),
                ),
                move |args| {
                    let schluessel = args
                        .get("schluessel")
                        .and_then(|v| v.as_str())
                        .ok_or("'schluessel' fehlt")?
                        .to_string();
                    crate::settings::SettingsDoc::schlüssel_prüfen(&schluessel)?;
                    if schluessel == crate::settings::SCHLUESSEL_PROVIDER {
                        return Err(
                            "der Provider hat seine eigene Zelle — setze ihn mit agent.config"
                                .to_string(),
                        );
                    }
                    let wert = args.get("wert").cloned().ok_or("'wert' fehlt")?;
                    let mut d = doc.lock().expect("Engine-Einstellungen-Sperre");
                    d.set(&schluessel, wert);
                    let provider = agent.lock().expect("Agent-Konfiguration-Sperre").konfig.clone();
                    let persistent =
                        crate::settings::engine_speichern(pfad.as_deref(), &d, provider.as_ref());
                    if let Err(fehler) = &persistent {
                        tracing::warn!(problem = %fehler, "Engine-Datei nicht geschrieben");
                    }
                    Ok(serde_json::json!({
                        "gesetzt": schluessel,
                        "persistiert": persistent.is_ok(),
                    }))
                },
            );
        }
        {
            let doc = engine_cfg.clone();
            let pfad = engine_datei.clone();
            let agent = agent_cfg.clone();
            capabilities.register(
                ToolSpec::new(
                    "engine.cfg.unset",
                    "Ein Feld aus dem Engine-Blatt entfernen und die Datei nachziehen (schluessel)",
                    serde_json::json!({ "typ": "object", "felder": {
                        "schluessel": { "typ": "string" }
                    } }),
                ),
                move |args| {
                    let schluessel = args
                        .get("schluessel")
                        .and_then(|v| v.as_str())
                        .ok_or("'schluessel' fehlt")?
                        .to_string();
                    let mut d = doc.lock().expect("Engine-Einstellungen-Sperre");
                    let entfernt = d.unset(&schluessel);
                    let provider = agent
                        .lock()
                        .expect("Agent-Konfiguration-Sperre")
                        .konfig
                        .clone();
                    let persistent =
                        crate::settings::engine_speichern(pfad.as_deref(), &d, provider.as_ref());
                    if let Err(fehler) = &persistent {
                        tracing::warn!(problem = %fehler, "Engine-Datei nicht geschrieben");
                    }
                    Ok(serde_json::json!({
                        "entfernt": entfernt,
                        "persistiert": persistent.is_ok(),
                    }))
                },
            );
        }
        {
            let projekt = project.clone();
            capabilities.register(
                ToolSpec::simple(
                    "project.cfg.list",
                    "Das Projekt-Blatt melden: alle Einstellungen des offenen Projekts — sie wandern im .wbproj mit; ohne Projekt scheitert die Tür ehrlich",
                ),
                move |_| {
                    let doc = projekt.lock().expect("Projekt-Sperre");
                    let p = doc
                        .project
                        .as_ref()
                        .ok_or("kein Projekt geladen — erst project.new oder project.open")?;
                    let mut map = serde_json::Map::new();
                    for (k, v) in &p.einstellungen {
                        map.insert(k.clone(), v.clone());
                    }
                    Ok(serde_json::json!({ "felder": serde_json::Value::Object(map) }))
                },
            );
        }
        {
            let projekt = project.clone();
            capabilities.register(
                ToolSpec::new(
                    "project.cfg.get",
                    "Ein Feld des Projekt-Blatts abfragen (schluessel)",
                    serde_json::json!({ "typ": "object", "felder": {
                        "schluessel": { "typ": "string" }
                    } }),
                ),
                move |args| {
                    let schluessel = args
                        .get("schluessel")
                        .and_then(|v| v.as_str())
                        .ok_or("'schluessel' fehlt")?;
                    let doc = projekt.lock().expect("Projekt-Sperre");
                    let p = doc
                        .project
                        .as_ref()
                        .ok_or("kein Projekt geladen — erst project.new oder project.open")?;
                    p.einstellungen
                        .get(schluessel)
                        .cloned()
                        .map(|wert| serde_json::json!({ "schluessel": schluessel, "wert": wert }))
                        .ok_or_else(|| format!("kein Projekt-Feld '{schluessel}'"))
                },
            );
        }
        {
            let projekt = project.clone();
            capabilities.register(
                ToolSpec::new(
                    "project.cfg.set",
                    "Eine Projekteinstellung setzen (schluessel, wert als JSON) — das Projekt wird dirty, die Einstellung wandert beim Speichern mit",
                    serde_json::json!({ "typ": "object", "felder": {
                        "schluessel": { "typ": "string" },
                        "wert": {}
                    } }),
                ),
                move |args| {
                    let schluessel = args
                        .get("schluessel")
                        .and_then(|v| v.as_str())
                        .ok_or("'schluessel' fehlt")?
                        .to_string();
                    crate::settings::SettingsDoc::schlüssel_prüfen(&schluessel)?;
                    let wert = args.get("wert").cloned().ok_or("'wert' fehlt")?;
                    let mut doc = projekt.lock().expect("Projekt-Sperre");
                    let p = doc
                        .project
                        .as_mut()
                        .ok_or("kein Projekt geladen — erst project.new oder project.open")?;
                    p.einstellungen.insert(schluessel.clone(), wert);
                    doc.mark_dirty();
                    Ok(serde_json::json!({ "gesetzt": schluessel, "dirty": true }))
                },
            );
        }
        {
            let projekt = project.clone();
            capabilities.register(
                ToolSpec::new(
                    "project.cfg.unset",
                    "Eine Projekteinstellung entfernen (schluessel) — das Projekt wird dirty, wenn etwas entfernt wurde",
                    serde_json::json!({ "typ": "object", "felder": {
                        "schluessel": { "typ": "string" }
                    } }),
                ),
                move |args| {
                    let schluessel = args
                        .get("schluessel")
                        .and_then(|v| v.as_str())
                        .ok_or("'schluessel' fehlt")?;
                    let mut doc = projekt.lock().expect("Projekt-Sperre");
                    let p = doc
                        .project
                        .as_mut()
                        .ok_or("kein Projekt geladen — erst project.new oder project.open")?;
                    let entfernt = p.einstellungen.remove(schluessel).is_some();
                    if entfernt {
                        doc.mark_dirty();
                    }
                    Ok(serde_json::json!({ "entfernt": entfernt }))
                },
            );
        }
        {
            let flaggen = fenster.clone();
            capabilities.register(
                ToolSpec::new(
                    "settings.window",
                    "Eines der zwei zentralen Fenster oeffnen, schliessen oder umschalten: fenster 'engine' | 'projekt', zustand 'an' | 'aus' | 'umschalten' (Default)",
                    serde_json::json!({ "typ": "object", "felder": {
                        "fenster": { "typ": "string" },
                        "zustand": { "typ": "string" }
                    } }),
                ),
                move |args| {
                    let welche = args
                        .get("fenster")
                        .and_then(|v| v.as_str())
                        .ok_or("'fenster' fehlt — 'engine' oder 'projekt'")?;
                    let zustand = args
                        .get("zustand")
                        .and_then(|v| v.as_str())
                        .unwrap_or("umschalten");
                    let mut f = flaggen.lock().expect("Fenster-Flaggen-Sperre");
                    let schalter = match welche {
                        "engine" => &mut f.engine,
                        "projekt" => &mut f.projekt,
                        fremd => {
                            return Err(format!(
                                "Fenster '{fremd}' unbekannt — 'engine' oder 'projekt'"
                            ))
                        }
                    };
                    match zustand {
                        "an" => *schalter = true,
                        "aus" => *schalter = false,
                        "umschalten" => *schalter = !*schalter,
                        fremd => {
                            return Err(format!(
                                "Zustand '{fremd}' unbekannt — 'an', 'aus' oder 'umschalten'"
                            ))
                        }
                    }
                    Ok(serde_json::json!({ "engine": f.engine, "projekt": f.projekt }))
                },
            );
        }
        {
            let wunsch = tab_wunsch.clone();
            let katalog = panels.clone();
            capabilities.register(
                ToolSpec::new(
                    "editor.tab.aktivieren",
                    "Tab-Gruppe des Docks vorne holen: 'panel' (Id aus dem Panel-Katalog); der Rahmen setzt den Wunsch im naechsten Takt um",
                    serde_json::json!({ "typ": "object", "felder": {
                        "panel": { "typ": "string" }
                    } }),
                ),
                move |args| {
                    let panel = args
                        .get("panel")
                        .and_then(|v| v.as_str())
                        .ok_or("'panel' fehlt - eine Id aus dem Panel-Katalog")?;
                    let bekannt = katalog
                        .lock()
                        .map_err(|_| "Panel-Katalog-Sperre vergiftet".to_string())?
                        .iter()
                        .any(|p| p.id == panel);
                    if !bekannt {
                        return Err(format!("Panel '{panel}' ist nicht angemeldet"));
                    }
                    *wunsch.lock().map_err(|_| "Tab-Wunsch-Sperre vergiftet".to_string())? =
                        Some(panel.to_string());
                    Ok(serde_json::json!({ "angefordert": panel }))
                },
            );
        }
        {
            // Kiste UE6: der Dock-Kompass — zwei Türen, eine Zelle.
            // Die Lesetür meldet Katalog und Dock-Stand; die Schalttür
            // nimmt Wünsche an, der Rahmen wirkt sie im nächsten Takt.
            let zelle = dock.clone();
            let katalog = panels.clone();
            capabilities.register(
                ToolSpec::simple(
                    "editor.panels",
                    "Dock-Kompass: melden, welche Flaechen das Dock zeigt ('sichtbar') und welche der Katalog kennt ('alle') — reine Lektuere",
                ),
                move |_| {
                    let z = zelle.lock().map_err(|_| "Dock-Zellen-Sperre vergiftet".to_string())?;
                    let alle: Vec<String> = katalog
                        .lock()
                        .map_err(|_| "Panel-Katalog-Sperre vergiftet".to_string())?
                        .iter()
                        .map(|p| p.id.clone())
                        .collect();
                    Ok(serde_json::json!({ "sichtbar": z.sichtbar, "alle": alle }))
                },
            );
        }
        {
            let zelle = dock.clone();
            let katalog = panels.clone();
            capabilities.register(
                ToolSpec::new(
                    "editor.panels.sicht",
                    "Flaeche im Dock zeigen oder verbergen: 'panel' (Id aus dem Katalog), 'sichtbar' (fehlt: umschalten); der Rahmen setzt den Wunsch im naechsten Takt um",
                    serde_json::json!({ "typ": "object", "felder": {
                        "panel": { "typ": "string" },
                        "sichtbar": { "typ": "boolean" }
                    } }),
                ),
                move |args| {
                    let panel = args
                        .get("panel")
                        .and_then(|v| v.as_str())
                        .ok_or("'panel' fehlt - eine Id aus dem Panel-Katalog")?;
                    let bekannt = katalog
                        .lock()
                        .map_err(|_| "Panel-Katalog-Sperre vergiftet".to_string())?
                        .iter()
                        .any(|p| p.id == panel);
                    if !bekannt {
                        return Err(format!("Panel '{panel}' ist nicht angemeldet"));
                    }
                    let mut z =
                        zelle.lock().map_err(|_| "Dock-Zellen-Sperre vergiftet".to_string())?;
                    let soll = match args.get("sichtbar").and_then(|v| v.as_bool()) {
                        Some(b) => b,
                        None => !z.sichtbar.iter().any(|p| p == panel),
                    };
                    z.anfragen.push((panel.to_string(), soll));
                    Ok(serde_json::json!({ "angefordert": panel, "sichtbar": soll }))
                },
            );
        }
        {
            let cfg = agent_cfg.clone();
            // Die Registry-Klemme zeigt auf dieselbe Tafel — der
            // Agent-Loop ruft Werkzeuge durch dieselben Tueren.
            let tafel = capabilities.clone();
            capabilities.register(
                ToolSpec::new(
                    "agent.run",
                    "Agenten-Lauf starten: prompt, optional max_steps (Default 12) und approve=true, damit die Agentin Werkzeuge ausführen darf; ohne Freigabe blockt der Hook jeden Werkzeugruf",
                    serde_json::json!({ "typ": "object", "felder": {
                        "prompt": { "typ": "string" },
                        "max_steps": { "typ": "integer" },
                        "approve": { "typ": "boolean" }
                    } }),
                ),
                move |args| {
                    let prompt = args
                        .get("prompt")
                        .and_then(|v| v.as_str())
                        .ok_or("'prompt' fehlt")?;
                    let konfig = cfg
                        .lock()
                        .expect("Agent-Konfiguration-Sperre")
                        .konfig
                        .clone()
                        .ok_or(concat!(
                            "kein Provider konfiguriert — agent.config oder ",
                            "RE_AGENT_KIND/RE_AGENT_BASE_URL/RE_AGENT_MODEL"
                        ))?;
                    let schritte =
                        args.get("max_steps").and_then(|v| v.as_u64()).unwrap_or(12) as usize;
                    let freigabe = args
                        .get("approve")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);
                    let mut provider = re_agent::HttpProvider::new(konfig);
                    let mut req = re_agent::ChatRequest {
                        messages: vec![re_agent::ChatMessage::user(prompt)],
                        ..Default::default()
                    };
                    let text = if freigabe {
                        re_agent::run_agent(
                            &mut provider,
                            &tafel,
                            &mut req,
                            &mut re_agent::AllowAll,
                            schritte,
                        )
                    } else {
                        re_agent::run_agent(
                            &mut provider,
                            &tafel,
                            &mut req,
                            &mut NichtsGenehmigt,
                            schritte,
                        )
                    }
                    .map_err(|e| e.to_string())?;
                    let (aufrufe, ms, stoerungen) = tafel.usage().gesamt();
                    Ok(serde_json::json!({
                        "text": text,
                        "genehmigung": if freigabe { "auto" } else { "blockt" },
                        "buchhaltung": {
                            "schlaege": aufrufe,
                            "ms": (ms * 1000.0).round() / 1000.0,
                            "stoerungen": stoerungen,
                        },
                    }))
                },
            );
        }
        register_editor_tools(&mut capabilities, state.clone());
        register_undo_tools(&mut capabilities, state.clone(), undo.clone());
        register_project_tools(
            &mut capabilities,
            project.clone(),
            workspace.clone(),
            state.clone(),
        );
        crate::vorlage::register_vorlage_tools(&mut capabilities, project.clone());
        crate::szene::register_szene_tools(&mut capabilities, project.clone(), workspace.clone());
        // M27 Kiste 1: die Substanz-Tafel als eine Zelle — die beiden
        // Tueren `substanz.lesen` und `substanz.setzen` teilen sie mit
        // spaeterem Panel und Shader.
        let substanz: crate::substanz::SharedSubstanzTafel =
            Arc::new(Mutex::new(re_physics::SubstanzTafel::quelle()));
        crate::substanz::register_substanz_tools(&mut capabilities, substanz.clone());
        register_import_tools(&mut capabilities, project.clone(), workspace.clone());
        register_outliner_tools(&mut capabilities, world.clone(), registry.clone());
        // Stufen-1-Plugins (ADR-0007): VFX, Animation und der neue
        // Level-Editor erscheinen als Plugins über die Naht —
        // Deskriptor-Prüfung, Präfixregel und Panel-Anmeldung laufen
        // durch die Docks des Gastgebers.
        let level: crate::level::SharedLevelSettings =
            Arc::new(Mutex::new(crate::level::LevelSettings::default()));
        let seq: crate::seq::SharedSeqDoc = Arc::new(Mutex::new(crate::seq::SeqDoc::default()));
        // M15-Signal: die eine Kasse ueberquierter Signal-Keys.
        let signal_kasse: crate::seq::SharedSignalKasse = Arc::new(Mutex::new(Vec::new()));
        let audio_doc: crate::audio::SharedAudioDoc =
            Arc::new(Mutex::new(crate::audio::AudioDoc::default()));
        let audio_engine: crate::audio::SharedAudioEngine =
            Arc::new(Mutex::new(crate::audio::AudioEngine::new()));
        let behavior_doc: crate::behavior::SharedBehaviorDoc =
            Arc::new(Mutex::new(crate::behavior::BehaviorDoc::default()));
        let behavior_sim: crate::behavior::SharedBehaviorSim =
            Arc::new(Mutex::new(crate::behavior::BehaviorSim::default()));
        let nav_doc: crate::nav::SharedNavDoc = Arc::new(Mutex::new(crate::nav::NavDoc::default()));
        let nav_preview: crate::nav::SharedNavPreview =
            Arc::new(Mutex::new(crate::nav::NavPreview::default()));
        let terrain_doc: crate::terrain::SharedTerrainDoc =
            Arc::new(Mutex::new(crate::terrain::TerrainDoc::default()));
        let prof: crate::profile::SharedProfiler =
            Arc::new(Mutex::new(crate::profile::Profiler::default()));
        let spur: crate::absturz::SharedSpur =
            Arc::new(Mutex::new(crate::absturz::Spur::default()));
        let scheibe: crate::rts::SharedScheibe =
            Arc::new(Mutex::new(crate::rts::Scheibe::default()));
        // Gischt-Verbraucher (M14-Nacharbeit): dieselbe Sammlung, die die
        // `gischt.*`-Türen füllen, teilt sich der Editor als Klon — so holt
        // der Bildpfad (editor.rs) die Charge ab, ohne eine zweite Welt.
        let gischt: crate::gischt::SharedGischt =
            Arc::new(Mutex::new(crate::gischt::GischtSammlung::default()));
        let material_doc: crate::material::SharedMaterialDoc =
            Arc::new(Mutex::new(crate::material::MaterialDoc::default()));
        let mut panel_dock = EditorPanelDock::default();
        // Box-AG-Muster für die Scripting-Stufe: der Klon zeigt auf
        // dieselbe Tafel — Skripte rufen durch dieselben Türen wie
        // Panel und Agentin, und was später angemeldet wird, gilt auch.
        // Wasm-Sandkasten-Zelle (ADR-0007 Stufe 3): steht immer; ohne
        // Feature ein leeres Platzhalter-Schloss, mit ihm die Module.
        let wasm_zelle = crate::wasmplug::neue_zelle();
        let skript_tafel = capabilities.clone();
        {
            let mut caps_dock = EditorCapabilityDock {
                reg: &mut capabilities,
            };
            let mut host = PluginHost {
                capabilities: &mut caps_dock,
                panels: &mut panel_dock,
            };
            let angemeldet = PluginSet::new()
                .with_plugin(AnimPlugin::new(
                    anim.clone(),
                    workspace.clone(),
                    project.clone(),
                ))
                .with_plugin(crate::level::LevelPlugin::new(
                    world.clone(),
                    registry.clone(),
                    level.clone(),
                    state.clone(),
                    undo.clone(),
                ))
                .with_plugin(crate::seq::SeqPlugin::new(
                    seq.clone(),
                    world.clone(),
                    anim.clone(),
                    vfx.clone(),
                    audio_doc.clone(),
                    audio_engine.clone(),
                    state.clone(),
                    undo.clone(),
                    workspace.clone(),
                    seq_bibliothek.clone(),
                    cutscene.clone(),
                    agent_cfg.clone(),
                    signal_kasse.clone(),
                ))
                .with_plugin(crate::pcg::PcgPlugin::new())
                .with_plugin(crate::wasser::WasserPlugin::new(
                    terrain_doc.clone(),
                    state.clone(),
                    undo.clone(),
                ))
                .with_plugin(crate::meer::MeerPlugin::new())
                .with_plugin(crate::nebel::NebelPlugin::new())
                .with_plugin(crate::glanz::GlanzPlugin::new())
                .with_plugin(crate::cluster::ClusterPlugin::new())
                .with_plugin(crate::vsm::VsmPlugin::new())
                .with_plugin(crate::sonde::SondePlugin::new())
                .with_plugin(crate::film::FilmPlugin::new())
                .with_plugin(crate::belag::BelagPlugin::new())
                .with_plugin(crate::feld::FeldPlugin::new())
                .with_plugin(crate::packdb::PackDbPlugin::new())
                .with_plugin(crate::paket::PaketPlugin::new())
                .with_plugin(crate::hud::HudPlugin::new())
                .with_plugin(crate::weltuhr::WeltuhrPlugin::new())
                .with_plugin(crate::schwimmen::SchwimmPlugin::new())
                .with_plugin(crate::gischt::GischtPlugin::mit_sammlung(gischt.clone()))
                .with_plugin(crate::api::ApiPlugin::new())
                .with_plugin(crate::tour::TourPlugin::new(seq.clone(), project.clone()))
                .with_plugin(crate::partitur::PartiturPlugin::new(
                    audio_doc.clone(),
                    audio_engine.clone(),
                    project.clone(),
                ))
                .with_plugin(crate::script::ScriptPlugin::new(
                    skript_tafel,
                    workspace.clone(),
                ))
                .with_plugin(crate::audio::AudioPlugin::new(
                    audio_doc.clone(),
                    audio_engine.clone(),
                    workspace.clone(),
                    state.clone(),
                    undo.clone(),
                    agent_cfg.clone(),
                ))
                .with_plugin(crate::voice::VoicePlugin::new(
                    stimm_konfig.clone(),
                    audio_engine.clone(),
                    agent_cfg.clone(),
                    anim.clone(),
                    workspace.clone(),
                ))
                .with_plugin(crate::mikro::MikroPlugin::new(
                    workspace.clone(),
                    agent_cfg.clone(),
                ))
                // Raum-Akustik (Kiste F): die reinen Gesetze von `re-audio`
                // (Ort, Lage, Betten, Hall-Weiche) als zustandslose Lese-Türen
                // neben den Wiedergabe-Türen `audio.*`/`voice.*`/`mikro.*`.
                .with_plugin(crate::schall::SchallPlugin::new())
                // Netcode-Leitungsvertrag (Kiste G): die reinen Maschinen
                // von `re-net` (Kodex, Rahmen, Interest, Rueckspulung,
                // Wartezimmer, Nachspiele, Stimme) als zustandslose
                // Lese-Tueren -- keine oeffnet einen Socket.
                .with_plugin(crate::draht::DrahtPlugin::new())
                // Wasm-Sandkiste (ADR-0007 Stufe 3): die plugin.wasm.*-Türen
                // stehen immer — ohne Feature `wasm` sagen sie ehrlich ab,
                // mit ihm treiben sie den Sandkasten. Die Zelle lebt im
                // Editor-Kontext, damit geladene Module den Lebenslauf über-
                // dauern und Audit wie Konsole dieselbe Kiste sehen.
                .with_plugin(crate::wasmplug::WasmPlugin::new(
                    wasm_zelle.clone(),
                    workspace.clone(),
                ))
                .with_plugin(crate::behavior::BehaviorPlugin::new(
                    behavior_doc.clone(),
                    behavior_sim.clone(),
                    workspace.clone(),
                    world.clone(),
                    nav_doc.clone(),
                    state.clone(),
                    undo.clone(),
                ))
                .with_plugin(crate::nav::NavPlugin::new(
                    nav_doc.clone(),
                    nav_preview.clone(),
                    workspace.clone(),
                    world.clone(),
                    state.clone(),
                    undo.clone(),
                ))
                .with_plugin(crate::terrain::TerrainPlugin::new(
                    terrain_doc.clone(),
                    workspace.clone(),
                    state.clone(),
                    undo.clone(),
                ))
                .with_plugin(crate::profile::ProfilerPlugin::new(prof.clone()))
                .with_plugin(crate::absturz::AbsturzPlugin::new(spur.clone()))
                .with_plugin(crate::rts::RtsPlugin::new(scheibe.clone()))
                .with_plugin(crate::material::MaterialPlugin::new(
                    material_doc.clone(),
                    workspace.clone(),
                    state.clone(),
                    undo.clone(),
                ))
                .with_plugin(VfxPlugin::new(vfx.clone(), workspace.clone()))
                .install(&mut host)
                .expect("Stufe-1-Plugins müssen sich an der Naht anmelden");
            tracing::info!(plugins = ?angemeldet, "Naht-Plugins angemeldet");
        }
        // Kiste UE25: Die Agent-Streaming-Welt (M3) hängt damit an der
        // Tafel — zwölf `world.*`-Türen, angemeldet über die bestehende
        // Anmeldung `re_agent::register_world_tools`. Keine neue Tür wird
        // erfunden: die zwölf existieren längst, sie waren von hier nur
        // nie aufrufbar. Die Sitzung streamt denselben Grund wie der
        // Viewport (`re_world::relief`, aktueller Weltgleichklang).
        crate::welt_strom::anmelden(&mut capabilities);
        // Stufe-2-Türen (ADR-0007, Feature `dynamic`): plugin.load und
        // plugin.list. Ohne das Feature gibt es dieses Modul und diese
        // Türen nicht — der Editor bleibt dann rein statisch.
        #[cfg(feature = "dynamic")]
        let (plugin_halte, plugin_liste) = crate::dynplugin::neue_zellen();
        #[cfg(feature = "dynamic")]
        {
            let tafel_klon = capabilities.clone();
            let pan_klon = Arc::clone(&panels);
            let mut caps_dock = EditorCapabilityDock {
                reg: &mut capabilities,
            };
            let mut seam = re_plugin::Seam::new(
                &mut caps_dock,
                re_plugin::PluginDescriptor {
                    id: "re-dynplugin".into(),
                    major: 1,
                    min_api: re_plugin::PLUGIN_API_VERSION,
                    tool_prefix: "plugin.".into(),
                    summary: "Stufe-2-Lader: plugin.load und plugin.list (ADR-0007)".into(),
                },
            );
            crate::dynplugin::anmelden(
                &mut seam,
                workspace.clone(),
                tafel_klon,
                pan_klon,
                plugin_halte.clone(),
                plugin_liste.clone(),
            );
        }
        // Panel-Katalog: Kern-Panels plus Plugin-Panels — in die
        // gemeinsame Zelle, damit Audit, UI und Stufe-2-Lader aus
        // derselben Liste lesen. Dann das Boot-Protokoll: ein rotes
        // Audit beim Boot ist ein Kernfehler.
        let mut pan_katalog = builtin_panels();
        pan_katalog.extend(panel_dock.specs);
        if let Ok(mut z) = panels.lock() {
            *z = pan_katalog.clone();
        }
        let presets: Vec<LayoutManifest> = ["default", "ue5", "vfx", "anim"]
            .iter()
            .filter_map(|n| LayoutManifest::embedded_named(n).ok())
            .collect();
        let report = registry_audit(&capabilities, &pan_katalog, &presets);
        for p in &report.problems {
            tracing::error!(problem = %p, "Registry-Audit");
        }

        Self {
            state,
            undo,
            project,
            world,
            registry,
            vfx,
            anim,
            workspace,
            capabilities,
            panels,
            #[cfg(feature = "dynamic")]
            plugin_halte,
            wasm_zelle,
            #[cfg(feature = "dynamic")]
            plugin_liste,
            level,
            seq,
            seq_bibliothek,
            cutscene,
            audio: audio_doc,
            audio_engine,
            behavior: behavior_doc,
            behavior_sim,
            nav: nav_doc,
            nav_preview,
            terrain: terrain_doc,
            prof,
            spur,
            scheibe,
            gischt,
            material: material_doc,
            substanz,
            agent_cfg,
            stimm_konfig,
            engine_cfg,
            engine_datei,
            fenster,
            tab_wunsch,
            dock,
        }
    }

    /// Ist eine Fähigkeit registriert?
    pub fn has(&self, name: &str) -> bool {
        self.capabilities.has(name)
    }

    /// Eine Fähigkeit ausführen — derselbe Weg wie im Fenster und für die
    /// Agentin. Die Vorlagen-Absage (M16) hängt an der Tafel selbst
    /// (`set_veto` im Aufbau), damit auch die Agentin sie hoert.
    pub fn call(&self, name: &str, args: Value) -> Result<Value, String> {
        self.capabilities
            .call(name, args)
            .map_err(|e| e.to_string())
    }

    /// Bone-Tabelle für den Szenen-Viewport (M8 Editor-Häutung): bei
    /// gesetzter Häut-Bindung genau ein Eintrag aus dem `AnimDoc`-Kernweg
    /// (`skin_bones`), sonst leer — alles andere bleibt in der Bund-Pose.
    /// Die Sperre des Animations-Dokuments wird hier wieder frei, bevor
    /// der Rahmen die Projekt-Sperre nimmt (nie verschachtelt).
    pub fn scene_bone_table(&self) -> BoneTable {
        let mut table = BoneTable::new();
        if let Ok(doc) = self.anim.lock() {
            if let Some((id, bones)) = doc.skin_bones() {
                table.insert(id, bones);
            }
        }
        table
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Mini-Mock-Endpunkt (nur std): liefert die JSON-Leiber, einer
    /// pro Anfrage. Liest Kopf bis `\r\n\r\n` plus Content-Length.
    fn mock_endpunkt(leiber: Vec<String>) -> u16 {
        use std::io::Read;
        let lauscher = std::net::TcpListener::bind("127.0.0.1:0").expect("localhost-Hafen");
        let port = lauscher.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for leib in leiber {
                let (mut strom, _) = lauscher.accept().expect("Anfrage");
                let mut kopf: Vec<u8> = Vec::new();
                let mut byte = [0u8; 1];
                while !kopf.ends_with(b"\r\n\r\n") {
                    match strom.read(&mut byte) {
                        Ok(1) => kopf.push(byte[0]),
                        _ => break,
                    }
                }
                let laenge: usize = String::from_utf8_lossy(&kopf)
                    .lines()
                    .find_map(|z| {
                        z.to_lowercase()
                            .strip_prefix("content-length:")
                            .map(|r| r.trim().parse().unwrap_or(0))
                    })
                    .unwrap_or(0);
                let mut anfrage_leib = vec![0u8; laenge];
                std::io::Read::read_exact(&mut strom, &mut anfrage_leib).ok();
                let antwort = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{leib}",
                    leib.len()
                );
                let _ = std::io::Write::write_all(&mut strom, antwort.as_bytes());
            }
        });
        port
    }

    #[test]
    fn eine_zentrale_einstellung_gilt_fuer_alles_ohne_schluesselwert() {
        let ctx = EditorContext::new(Vec3::ZERO);
        // Ohne Boot und ohne Sitzung: ehrlich "keine".
        let leer = ctx.call("agent.config.get", serde_json::json!({})).unwrap();
        assert_eq!(leer["gesetzt"], serde_json::json!(false));
        assert_eq!(leer["quelle"], serde_json::json!("keine"));
        // Die Tuer setzt die eine Zelle — und berichtet sie.
        let gesetzt = ctx
            .call(
                "agent.config",
                serde_json::json!({
                    "kind": "llama",
                    "base_url": "http://127.0.0.1:9",
                    "model": "klein",
                    "api_key_env": "RE_AG_TEST_NUR_NAME",
                }),
            )
            .expect("Konfiguration");
        assert_eq!(gesetzt["quelle"], serde_json::json!("sitzung"));
        assert_eq!(gesetzt["kind"], serde_json::json!("llama"));
        // Panel-Sicht (direkt am Kontext) und Tuer-Sicht sind dieselbe
        // Zelle — keine zweite Einstellung irgendwo.
        let zelle = ctx.agent_cfg.lock().unwrap();
        assert_eq!(zelle.konfig.as_ref().unwrap().model, "klein");
        drop(zelle);
        let bericht = ctx.call("agent.config.get", serde_json::json!({})).unwrap();
        assert_eq!(
            bericht["api_key_env"],
            serde_json::json!("RE_AG_TEST_NUR_NAME"),
            "nur der Variablenname, nie ein Wert"
        );
        let text = bericht.to_string();
        assert!(!text.contains("RE_AG_TEST_NUR_NAME=") && !text.contains("geheim"));
    }

    #[test]
    fn umgebung_bootet_die_eine_zelle_nur_voellig() {
        let voellig = |k: &str| -> Option<String> {
            match k {
                "RE_AGENT_KIND" => Some("llama".into()),
                "RE_AGENT_BASE_URL" => Some("http://127.0.0.1:8080".into()),
                "RE_AGENT_MODEL" => Some("qdq".into()),
                _ => None,
            }
        };
        let (cfg, quelle) = agent_cfg_aus_umgebung(voellig).expect("voelliges Trio");
        assert_eq!(cfg.kind, re_agent::ProviderKind::LlamaCpp);
        assert_eq!(quelle, "umgebung");
        // Halbes Trio: nichts wird gesetzt, statt eine kaputte Zelle.
        assert!(
            agent_cfg_aus_umgebung(|k| (k == "RE_AGENT_KIND").then(|| "ollama".to_string()))
                .is_none()
        );
        // https durch die Umgebung: dieselbe Schranke wie durch die Tuer.
        let https = |k: &str| -> Option<String> {
            match k {
                "RE_AGENT_KIND" => Some("openai".into()),
                "RE_AGENT_BASE_URL" => Some("https://api.example.com".into()),
                "RE_AGENT_MODEL" => Some("m".into()),
                _ => None,
            }
        };
        assert!(agent_cfg_aus_umgebung(https).is_none());
        // Unbekannte Art durch die Umgebung: verwerfen, nicht raten.
        let fremd = |k: &str| -> Option<String> {
            match k {
                "RE_AGENT_KIND" => Some("anthropic".into()),
                "RE_AGENT_BASE_URL" => Some("http://127.0.0.1:9".into()),
                "RE_AGENT_MODEL" => Some("m".into()),
                _ => None,
            }
        };
        assert!(agent_cfg_aus_umgebung(fremd).is_none());
    }

    // ── Box AI: KI-Klang durch die Tur ──────────────────────────────

    /// Mock-Provider: ein Thread, eine Verbindung pro Anfrage,
    /// OpenAI-Antwort mit vorgegebenem Inhalt.
    fn ai_mock(inhalt: &'static str) -> u16 {
        use std::io::{Read, Write};
        let lauscher = std::net::TcpListener::bind("127.0.0.1:0").expect("Mock-Port");
        let port = lauscher.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for verbindung in lauscher.incoming() {
                let Ok(mut strom) = verbindung else { continue };
                let mut puffer: Vec<u8> = Vec::new();
                let mut byte = [0u8; 1];
                let mut kopf = String::new();
                loop {
                    match strom.read(&mut byte) {
                        Ok(0) => break,
                        Ok(_) => {
                            puffer.push(byte[0]);
                            if puffer.ends_with(b"\r\n\r\n") {
                                kopf = String::from_utf8_lossy(&puffer).to_lowercase();
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
                if kopf.is_empty() {
                    continue;
                }
                let laenge = kopf
                    .lines()
                    .find_map(|l| {
                        l.trim()
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                let mut leib = vec![0u8; laenge];
                if laenge > 0 && strom.read_exact(&mut leib).is_err() {
                    continue;
                }
                let antwort =
                    serde_json::json!({ "choices": [{ "message": { "content": inhalt } }] });
                let text = antwort.to_string();
                let senden = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    text.len(),
                    text
                );
                let _ = strom.write_all(senden.as_bytes());
                let _ = strom.flush();
            }
        });
        port
    }

    fn ai_kontext(port: u16) -> EditorContext {
        let ctx =
            EditorContext::new_gebootet(Vec3::ZERO, crate::settings::EngineBoot::default(), None);
        ctx.call(
            "agent.config",
            serde_json::json!({
                "kind": "openai",
                "base_url": format!("http://127.0.0.1:{port}"),
                "model": "ki-test",
            }),
        )
        .expect("Provider gesetzt");
        ctx
    }

    #[test]
    fn ki_klang_ohne_provider_scheitert_ehrlich() {
        let ctx =
            EditorContext::new_gebootet(Vec3::ZERO, crate::settings::EngineBoot::default(), None);
        let fehler = ctx
            .call(
                "audio.ai.generate",
                serde_json::json!({ "prompt": "ein horn" }),
            )
            .unwrap_err();
        assert!(fehler.contains("kein Provider"), "{fehler}");
    }

    #[test]
    fn ki_klang_patch_wird_ereignis_und_undo_holt_zurueck() {
        let port = ai_mock(concat!(
            "Klar:\n```json\n",
            "{\"art\":\"sweep\",\"freq\":220,\"freq_ziel\":660,\"dauer\":0.8,\"gain\":0.7,\"pan\":0.0,\"seed\":3}\n",
            "```"
        ));
        let ctx = ai_kontext(port);
        let bericht = ctx
            .call(
                "audio.ai.generate",
                serde_json::json!({ "prompt": "ein anschwellendes horn" }),
            )
            .expect("KI-Ereignis");
        assert_eq!(bericht["quelle"], serde_json::json!("ki"));
        assert_eq!(bericht["ereignis"], serde_json::json!("ki-1"));
        assert_eq!(bericht["art"], serde_json::json!("sweep"));
        let audio = ctx.call("audio.get", serde_json::json!({})).unwrap();
        let namen: Vec<&str> = audio["ereignisse"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert!(namen.contains(&"ki-1"), "{namen:?}");
        // Der Editor-Historienweg: editor.undo nimmt das Ereignis zurueck.
        ctx.call("editor.undo", serde_json::json!({}))
            .expect("undo");
        let audio = ctx.call("audio.get", serde_json::json!({})).unwrap();
        let noch: Vec<&str> = audio["ereignisse"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert!(!noch.contains(&"ki-1"), "{noch:?}");
    }

    #[test]
    fn ki_musik_buendelt_und_doppelnamen_wehrt_sich() {
        let port = ai_mock(concat!(
            "[{\"art\":\"sinus\",\"freq\":261.63,\"dauer\":0.5},",
            "{\"art\":\"sinus\",\"freq\":329.63,\"dauer\":0.5},",
            "{\"art\":\"rauschen\",\"freq\":100,\"dauer\":0.25}]"
        ));
        let ctx = ai_kontext(port);
        let bericht = ctx
            .call(
                "audio.ai.music",
                serde_json::json!({ "prompt": "dur-dreiklang", "name": "akkord" }),
            )
            .expect("Musik");
        assert_eq!(bericht["anzahl"], serde_json::json!(3));
        let namen: Vec<&str> = bericht["ereignisse"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert_eq!(namen, vec!["akkord-1", "akkord-2", "akkord-3"]);
        // Nochmals dieselben Namen: ehrliche Abweisung, kein halbes Buendel.
        let zweiter = ctx
            .call(
                "audio.ai.music",
                serde_json::json!({ "prompt": "nochmal", "name": "akkord" }),
            )
            .unwrap_err();
        assert!(zweiter.contains("existiert schon"), "{zweiter}");
        let audio = ctx.call("audio.get", serde_json::json!({})).unwrap();
        assert_eq!(audio["ereignisse"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn ki_unlesbare_antwort_ohne_seiteneffekt() {
        let port = ai_mock("Das kann ich nicht.");
        let ctx = ai_kontext(port);
        let fehler = ctx
            .call(
                "audio.ai.generate",
                serde_json::json!({ "prompt": "irgendwas" }),
            )
            .unwrap_err();
        assert!(fehler.contains("JSON"), "{fehler}");
        let audio = ctx.call("audio.get", serde_json::json!({})).unwrap();
        assert_eq!(audio["ereignisse"].as_array().unwrap().len(), 0);
    }

    // ── Box AH: die zentralen Einstellungen ──────────────────────────

    fn ah_datei(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("re-box-ah-{}-{}", name, std::process::id()))
    }

    fn ah_boot(pfad: std::path::PathBuf) -> crate::settings::EngineBoot {
        crate::settings::EngineBoot {
            doc: crate::settings::SettingsDoc::default(),
            provider: None,
            datei: Some(pfad),
        }
    }

    #[test]
    fn engine_blatt_roundtrip_und_zweiter_kontext_bootet_aus_der_datei() {
        let datei = ah_datei("roundtrip");
        let _ = std::fs::remove_file(&datei);
        let ctx = EditorContext::new_gebootet(Vec3::ZERO, ah_boot(datei.clone()), None);
        assert_eq!(ctx.engine_datei.as_deref(), Some(datei.as_path()));
        let gesetzt = ctx
            .call(
                "engine.cfg.set",
                serde_json::json!({ "schluessel": "audio.standard", "wert": 0.8 }),
            )
            .expect("setzen");
        assert_eq!(gesetzt["persistiert"], serde_json::json!(true));
        assert!(datei.exists(), "die Datei muss das Blatt tragen");
        let bericht = ctx.call("engine.cfg.list", serde_json::json!({})).unwrap();
        assert_eq!(bericht["felder"]["audio.standard"], serde_json::json!(0.8));
        assert_eq!(
            bericht["datei"],
            serde_json::json!(datei.display().to_string())
        );
        // Ein zweiter Kontext bootet aus genau dieser Datei.
        let zweiter = EditorContext::new_gebootet(
            Vec3::ZERO,
            crate::settings::engine_laden(Some(datei.as_path())),
            None,
        );
        assert_eq!(
            zweiter
                .call(
                    "engine.cfg.get",
                    serde_json::json!({ "schluessel": "audio.standard" })
                )
                .unwrap()["wert"],
            serde_json::json!(0.8)
        );
        let entfernt = ctx
            .call(
                "engine.cfg.unset",
                serde_json::json!({ "schluessel": "audio.standard" }),
            )
            .unwrap();
        assert_eq!(entfernt["entfernt"], serde_json::json!(true));
        assert!(ctx
            .call(
                "engine.cfg.get",
                serde_json::json!({ "schluessel": "audio.standard" })
            )
            .is_err());
        let _ = std::fs::remove_file(&datei);
    }

    #[test]
    fn provider_nur_durch_agent_config_und_die_datei_traegt_ihn() {
        let datei = ah_datei("provider");
        let _ = std::fs::remove_file(&datei);
        let ctx = EditorContext::new_gebootet(Vec3::ZERO, ah_boot(datei.clone()), None);
        // Ueber das Blatt ist der Provider nicht zu erreichen.
        let fremd = ctx.call(
            "engine.cfg.set",
            serde_json::json!({ "schluessel": "provider", "wert": { "kind": "ollama" } }),
        );
        assert!(fremd.is_err());
        assert!(fremd.unwrap_err().contains("agent.config"));
        let gesetzt = ctx
            .call(
                "agent.config",
                serde_json::json!({
                    "kind": "llama",
                    "base_url": "http://127.0.0.1:9",
                    "model": "klein",
                    "api_key_env": "AH_TEST_NUR_NAME",
                }),
            )
            .expect("Konfiguration");
        assert_eq!(gesetzt["persistiert"], serde_json::json!(true));
        assert_eq!(gesetzt["quelle"], serde_json::json!("sitzung"));
        let text = std::fs::read_to_string(&datei).expect("Datei");
        assert!(text.contains("\"provider\""), "{text}");
        // Nach dem "Neustart": dieselbe Einstellung, Herkunft Datei.
        let zweiter = EditorContext::new_gebootet(
            Vec3::ZERO,
            crate::settings::engine_laden(Some(datei.as_path())),
            None,
        );
        let bericht = zweiter
            .call("agent.config.get", serde_json::json!({}))
            .unwrap();
        assert_eq!(bericht["quelle"], serde_json::json!("datei"));
        assert_eq!(bericht["model"], serde_json::json!("klein"));
        let _ = std::fs::remove_file(&datei);
    }

    #[test]
    fn umgebung_ueberschreibt_die_datei_beim_boot() {
        let aus_datei = re_agent::ProviderConfig {
            kind: re_agent::ProviderKind::Ollama,
            base_url: "http://127.0.0.1:1".into(),
            model: "aus-datei".into(),
            api_key_env: None,
        };
        let aus_umgebung = re_agent::ProviderConfig {
            kind: re_agent::ProviderKind::LlamaCpp,
            base_url: "http://127.0.0.1:2".into(),
            model: "aus-umgebung".into(),
            api_key_env: None,
        };
        let boot = crate::settings::EngineBoot {
            doc: crate::settings::SettingsDoc::default(),
            provider: Some(aus_datei),
            datei: None,
        };
        let ctx =
            EditorContext::new_gebootet(Vec3::ZERO, boot.clone(), Some((aus_umgebung, "umgebung")));
        let bericht = ctx.call("agent.config.get", serde_json::json!({})).unwrap();
        assert_eq!(bericht["quelle"], serde_json::json!("umgebung"));
        assert_eq!(bericht["model"], serde_json::json!("aus-umgebung"));
        // Ohne Umgebung siegt die Datei.
        let zweiter = EditorContext::new_gebootet(Vec3::ZERO, boot, None);
        assert_eq!(
            zweiter
                .call("agent.config.get", serde_json::json!({}))
                .unwrap()["quelle"],
            serde_json::json!("datei")
        );
    }

    #[test]
    fn projekt_blatt_ohne_projekt_ehrlich_mit_projekt_dirty() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let leer = ctx.call("project.cfg.list", serde_json::json!({}));
        assert!(leer.is_err());
        assert!(leer.unwrap_err().contains("kein Projekt"));
        ctx.call("project.new", serde_json::json!({ "name": "box-ah" }))
            .expect("neues Projekt");
        let gesetzt = ctx
            .call(
                "project.cfg.set",
                serde_json::json!({ "schluessel": "build.ziel", "wert": "pc" }),
            )
            .unwrap();
        assert_eq!(gesetzt["dirty"], serde_json::json!(true));
        assert_eq!(
            ctx.call(
                "project.cfg.get",
                serde_json::json!({ "schluessel": "build.ziel" })
            )
            .unwrap()["wert"],
            serde_json::json!("pc")
        );
        let info = ctx.call("project.info", serde_json::json!({})).unwrap();
        assert_eq!(info["dirty"], serde_json::json!(true));
        let entfernt = ctx
            .call(
                "project.cfg.unset",
                serde_json::json!({ "schluessel": "build.ziel" }),
            )
            .unwrap();
        assert_eq!(entfernt["entfernt"], serde_json::json!(true));
        assert!(ctx
            .call(
                "project.cfg.get",
                serde_json::json!({ "schluessel": "build.ziel" })
            )
            .is_err());
    }

    #[test]
    fn fenster_flaggen_eine_zelle_fuer_maus_und_agentin() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let offen = ctx
            .call(
                "settings.window",
                serde_json::json!({ "fenster": "engine", "zustand": "an" }),
            )
            .unwrap();
        assert_eq!(offen["engine"], serde_json::json!(true));
        assert_eq!(offen["projekt"], serde_json::json!(false));
        // Das Fenster liest dieselbe Zelle — keine zweite Wahrheit.
        assert!(ctx.fenster.lock().unwrap().engine);
        let um = ctx
            .call(
                "settings.window",
                serde_json::json!({ "fenster": "engine" }),
            )
            .unwrap();
        assert_eq!(um["engine"], serde_json::json!(false));
        ctx.call(
            "settings.window",
            serde_json::json!({ "fenster": "projekt", "zustand": "an" }),
        )
        .unwrap();
        assert!(ctx.fenster.lock().unwrap().projekt);
        // Ehrliche Schranken.
        assert!(ctx
            .call(
                "settings.window",
                serde_json::json!({ "fenster": "editor" })
            )
            .is_err());
        assert!(ctx
            .call(
                "settings.window",
                serde_json::json!({ "fenster": "engine", "zustand": "vielleicht" })
            )
            .is_err());
    }

    #[test]
    fn agent_tueren_verweigern_ohne_provider_ehrlich() {
        let ctx = EditorContext::new(Vec3::ZERO);
        let ablehnung = ctx
            .call("agent.run", json!({ "prompt": "hi" }))
            .expect_err("ohne Konfiguration darf nichts laufen");
        assert!(ablehnung.contains("agent.config"), "{ablehnung}");
        // HTTPS: Schranke an der Tuer, nicht erst im Transport.
        let https = ctx
            .call(
                "agent.config",
                json!({ "kind": "openai", "base_url": "https://api.openai.com", "model": "m" }),
            )
            .expect_err("TLS ist ohne Proxy ehrlich abgelehnt");
        assert!(https.contains("http://"), "{https}");
        // Fremde Provider-Art: kein Transport, keine Heuchelei.
        let fremd = ctx
            .call(
                "agent.config",
                json!({ "kind": "anthropic", "base_url": "http://x", "model": "m" }),
            )
            .expect_err("Anthropic hat noch keinen http-Transport");
        assert!(fremd.contains("Transport"), "{fremd}");
    }

    #[test]
    fn agentin_ruft_werkzeuge_durch_dieselbe_tafel() {
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("telemetry.reset", json!({})).unwrap();
        // Der Mock erstattet einen Audit-Call und danach Text — die
        // Agentin muss durch dieselbe Registry-Tafel laufen koennen,
        // in der sie selbst als agent.run haengt (Reentranz ohne
        // Selbstverriegelung).
        let erste = json!({"choices": [{"message": {"content": "", "tool_calls": [
            {"id": "c1", "function": {"name": "editor.registry.audit", "arguments": "{}"}}
        ]}}]})
        .to_string();
        let zweite = json!({"choices": [{"message": {"content": "Audit gelaufen."}}]}).to_string();
        let port = mock_endpunkt(vec![erste, zweite]);
        ctx.call(
            "agent.config",
            json!({ "kind": "openai", "base_url": format!("http://127.0.0.1:{port}"), "model": "m" }),
        )
        .expect("Konfiguration");
        let lauf = ctx
            .call(
                "agent.run",
                json!({ "prompt": "pruefe die Tafel", "approve": true }),
            )
            .expect("Agenten-Lauf");
        assert_eq!(lauf["text"], json!("Audit gelaufen."));
        assert_eq!(lauf["genehmigung"], json!("auto"));
        // Buchhaltung: config + run + der innerer audit-Schlag (3 tool),
        // zwei Provider-Runden — ein Lauf, eine Zelle.
        let bericht = ctx.call("telemetry.get", json!({})).unwrap();
        assert_eq!(bericht["tool"]["aufrufe"], json!(3), "ein Lauf, eine Zelle");
        assert_eq!(bericht["provider"]["aufrufe"], json!(2));
    }

    #[test]
    fn ohne_freigabe_blockt_der_hook_jeden_werkzeugruf() {
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("telemetry.reset", json!({})).unwrap();
        let erste = json!({"choices": [{"message": {"content": "", "tool_calls": [
            {"id": "c1", "function": {"name": "editor.registry.audit", "arguments": "{}"}}
        ]}}]})
        .to_string();
        let zweite =
            json!({"choices": [{"message": {"content": "abgelehnt bekommen"}}]}).to_string();
        let port = mock_endpunkt(vec![erste, zweite]);
        ctx.call(
            "agent.config",
            json!({ "kind": "openai", "base_url": format!("http://127.0.0.1:{port}"), "model": "m" }),
        )
        .expect("Konfiguration");
        let lauf = ctx
            .call("agent.run", json!({ "prompt": "pruefe" }))
            .expect("Lauf ohne Freigabe endet trotzdem");
        assert_eq!(lauf["genehmigung"], json!("blockt"));
        let bericht = ctx.call("telemetry.get", json!({})).unwrap();
        assert!(
            bericht["abgelehnt"].as_u64().unwrap() >= 1,
            "blockierter Werkzeugruf ist gebucht"
        );
        assert_eq!(
            bericht["tool"]["aufrufe"],
            json!(2),
            "nur config + run zehren, audit nie"
        );
    }

    #[test]
    fn telemetrie_tueren_berichten_zaehlen_und_deckeln() {
        let ctx = EditorContext::new(Vec3::ZERO);
        // Frischer Lauf: Zaehler null, Deckel offen.
        let start = ctx.call("telemetry.reset", json!({})).unwrap();
        assert_eq!(
            start["tool"]["aufrufe"],
            json!(0),
            "Reset nullt die Zaehler"
        );
        // Ein einziger nicht-telemetrischer Schlag ist erlaubt ...
        ctx.call("telemetry.policy", json!({ "max_tool_calls": 1 }))
            .expect("policy gesetzt");
        ctx.call("editor.registry.audit", json!({}))
            .expect("erster schlag frei");
        // ... der zweite wird ehrlich abgelehnt, die Tuer laeuft nie.
        let zweiter = ctx.call("editor.registry.audit", json!({}));
        let text = match zweiter {
            Err(e) => e,
            Ok(v) => panic!("muesste gedeckelt sein: {v}"),
        };
        assert!(text.contains("gedeckelt"), "{text}");
        // telemetry.* bleibt deckelfrei — sonst kaeme kein Bericht mehr durch.
        let bericht = ctx.call("telemetry.get", json!({})).unwrap();
        assert_eq!(bericht["abgelehnt"], json!(1));
        assert_eq!(
            bericht["policy"]["max_tool_calls"],
            json!(1),
            "Deckel steht"
        );
        assert_eq!(
            bericht["tool"]["aufrufe"],
            json!(1),
            "nur der audit-schlag zehrt am budget"
        );
        // Reset laesst die Politik stehen, nullt die Buchhaltung.
        let nach = ctx.call("telemetry.reset", json!({})).unwrap();
        assert_eq!(nach["tool"]["aufrufe"], json!(0));
        assert_eq!(nach["abgelehnt"], json!(0));
        let danach = ctx.call("telemetry.get", json!({})).unwrap();
        assert_eq!(danach["policy"]["max_tool_calls"], json!(1));
    }

    #[test]
    fn kontext_adressiert_alle_werkzeugfamilien() {
        let ctx = EditorContext::new(Vec3::ZERO);
        for name in [
            "editor.camera.get",
            "editor.camera.set",
            "editor.selection.set",
            "editor.undo",
            "editor.redo",
            "editor.history",
            "project.new",
            "project.load",
            "project.save",
            "project.info",
            "project.vorlage.set",
            "import.gltf",
            "import.obj",
            "import.preview",
            "ecs.entities",
            "ecs.entity.components",
            "ecs.entity.get",
            "ecs.entity.set",
            "vfx.get",
            "vfx.node.add",
            "vfx.validate",
            "vfx.play",
            "vfx.save",
            "anim.get",
            "anim.demo",
            "anim.seek",
            "anim.tick",
            "anim.scene",
            "anim.scene.import",
            "anim.key.set",
            "anim.curve",
            "anim.save",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
    }

    #[test]
    fn tab_wunsch_tuer_prueft_katalog_und_pflanzt_wunsch() {
        // Kiste UE1: das Fenster-Menü und die Agentin teilen sich eine
        // Tuer — der Wunsch liegt in einer Zelle, die der Rahmen abholt.
        let ctx = EditorContext::new(Vec3::ZERO);
        let ok = ctx
            .call("editor.tab.aktivieren", json!({ "panel": "console" }))
            .unwrap();
        assert_eq!(ok["angefordert"], json!("console"));
        assert_eq!(
            *ctx.tab_wunsch.lock().unwrap(),
            Some("console".to_string()),
            "Wunsch liegt in der Zelle"
        );
        let fremd = ctx
            .call("editor.tab.aktivieren", json!({ "panel": "win95" }))
            .unwrap_err();
        assert!(fremd.contains("nicht angemeldet"), "{fremd}");
        let leer = ctx.call("editor.tab.aktivieren", json!({})).unwrap_err();
        assert!(leer.contains("'panel' fehlt"), "{leer}");
    }

    /// Kiste UE6: Der Dock-Kompass ist eine Zelle für zwei Hände —
    /// die Lesetür meldet Katalog und Dock-Stand, die Schalttür legt
    /// Wünsche ab; der Rahmen (hier der Test) nimmt sie an und meldet
    /// den neuen Stand zurück.
    #[test]
    fn dock_kompass_eine_zelle_fuer_maus_und_agentin() {
        let ctx = EditorContext::new(Vec3::ZERO);
        // Lesehand: Katalog vorhanden, Dock meldet noch nichts.
        let report = ctx.call("editor.panels", json!({})).unwrap();
        assert!(report["alle"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "outliner"));
        assert!(report["sichtbar"].as_array().unwrap().is_empty());
        // Schalttür ohne 'sichtbar' schaltet um: unsichtbar -> zeigen.
        let an = ctx
            .call("editor.panels.sicht", json!({ "panel": "outliner" }))
            .unwrap();
        assert_eq!(an["sichtbar"], json!(true));
        // Der Rahmen (hier der Test) nimmt den Wunsch an und meldet.
        {
            let mut z = ctx.dock.lock().unwrap();
            assert_eq!(z.anfragen, vec![("outliner".to_string(), true)]);
            z.anfragen.clear();
            z.sichtbar = vec!["outliner".into()];
        }
        // Und wieder um: sichtbar -> verbergen, per Wunsch gemeldet.
        let aus = ctx
            .call("editor.panels.sicht", json!({ "panel": "outliner" }))
            .unwrap();
        assert_eq!(aus["sichtbar"], json!(false));
        assert!(!ctx.dock.lock().unwrap().anfragen[0].1);
        // Ehrliche Schranken: unbekanntes Panel, fehlende Id.
        let fremd = ctx
            .call("editor.panels.sicht", json!({ "panel": "win95" }))
            .unwrap_err();
        assert!(fremd.contains("nicht angemeldet"), "{fremd}");
        let leer = ctx.call("editor.panels.sicht", json!({})).unwrap_err();
        assert!(leer.contains("'panel' fehlt"), "{leer}");
    }

    #[test]
    fn kamera_ueber_registry() {
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("editor.camera.set", json!({ "x": 3.0, "yaw": 0.4 }))
            .unwrap();
        let got = ctx.call("editor.camera.get", json!({})).unwrap();
        assert_eq!(got["position"]["x"], json!(3.0));
        // Die Fly-Kamera ist per Design nicht undo-bar — der Historien-
        // Stack bleibt leer, bis Szenen-Aktionen ihn füllen.
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(0));
    }

    #[test]
    fn projekt_und_ecs_teilen_den_kontext() {
        let ctx = EditorContext::new(Vec3::ZERO);
        ctx.call("project.new", json!({ "name": "Kontext" }))
            .unwrap();
        let info = ctx.call("project.info", json!({})).unwrap();
        assert_eq!(info["name"], json!("Kontext"));

        // Entity direkt in die geteilte Welt setzen und über die Registry
        // zurücklesen — dasselbe Objekt, das das Fenster später zeigt.
        {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(e, Transform::default());
            w.insert(e, Name::new("Einheit"));
        }
        let ents = ctx.call("ecs.entities", json!({})).unwrap();
        assert_eq!(ents["anzahl"], json!(1));
        let comps = ctx
            .call("ecs.entity.components", json!({ "entity": 0 }))
            .unwrap();
        assert!(comps["components"]
            .as_array()
            .unwrap()
            .contains(&json!("Name")));
    }

    #[test]
    fn boot_haelt_das_registry_audit_gruen() {
        // ADR-0007, Entscheidung 4: der Boot meldet sich nur, wenn jedes
        // gelebte Panel eine Tür hat und jedes Preset nur existente
        // Capabilities bindet. Ein rotes Audit beim Boot ist ein Kernfehler.
        let ctx = EditorContext::new(Vec3::ZERO);
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "probleme: {report}");
        let panels = report["panels"].as_array().unwrap();
        for p in ["vfx", "timeline", "outliner", "inspector", "console", "api"] {
            assert!(panels.contains(&json!(p)), "Panel fehlt im Katalog: {p}");
        }
        // Die Plugin-Panels melden sich über die Naht an, nicht über den
        // Kern-Katalog: ihre Türen stammen aus vfx.*/anim.*.
        assert!(report["werkzeuge"].as_u64().unwrap() >= 40);
        // Der Panel-Katalog im Kontext ist dieselbe Liste, die das Audit prüft.
        assert_eq!(
            ctx.panels.lock().unwrap().len() as u64,
            panels.len() as u64,
            "Katalog und Audit berichten verschiedene Panel-Zahlen"
        );
    }
}
