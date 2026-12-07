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
use re_plugin::{PanelSpec, PluginHost, PluginSet};
use serde_json::Value;

use crate::anim::{AnimPlugin, SharedAnimDoc};
use crate::layout::LayoutManifest;
use crate::outliner::SharedWorld;
use crate::plugin::{
    builtin_panels, registry_audit, AuditReport, EditorCapabilityDock, EditorPanelDock,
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
    /// Panel-Katalog: Kern-Panels plus die der Stufen-1-Plugins.
    /// Jedes Eintrag nennt mindestens eine Capability-Tür (ADR-0007).
    pub panels: Vec<PanelSpec>,
    /// Raster-Einstellungen des Level-Editors (Panel und Werkzeuge
    /// teilen denselben Stand).
    pub level: crate::level::SharedLevelSettings,
    /// Sequenzer-Dokument (Spuren fuer Kamera, Eigenschaft, Anim, FX).
    pub seq: crate::seq::SharedSeqDoc,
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
    /// Materialgraph-Dokument (Knoten und Kanalausgaenge).
    pub material: crate::material::SharedMaterialDoc,
    /// Die zentrale Provider-Einstellung (Box AG): eine Zelle fuer
    /// alles — Panel, Fenster, Agentin; `agent.run` verweigert ohne
    /// sie ehrlich.
    pub agent_cfg: SharedAgentCfg,
}

/// Die zentrale Provider-Einstellung (Box AG): genau ein Ort gilt
/// fuer alle — Panels und Fenster lesen dieselbe Zelle, `agent.run`
/// und spaetere KI-Ketten (Sprachsteuerung, KI-Sound) zapfen genau
/// hier, und `agent.config` ist die einzige Schraube. Beim Start
/// bootet die Umgebung (RE_AGENT_*) in dieselbe Zelle.
#[derive(Clone, Debug, Default)]
pub struct AgentCfg {
    pub konfig: Option<re_agent::ProviderConfig>,
    /// Woher sie kommt: None = keine, "umgebung" = RE_AGENT_*,
    /// "sitzung" = von `agent.config` in diesem Lauf gesetzt.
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
    pub fn new(start: Vec3) -> Self {
        let state: SharedEditorState = Arc::new(Mutex::new(EditorState::new(start)));
        let undo: SharedCommandStack<EditorState> =
            Arc::new(Mutex::new(CommandStack::new(UNDO_LIMIT)));
        let project: SharedProjectDoc = Arc::new(Mutex::new(ProjectDoc::new_empty()));
        let world: SharedWorld = Arc::new(Mutex::new(World::new()));
        let vfx: SharedVfxDoc = Arc::new(Mutex::new(crate::vfx::VfxDoc::new()));
        let anim: SharedAnimDoc = Arc::new(Mutex::new(crate::anim::AnimDoc::new()));

        let mut reg = ComponentRegistry::new();
        reg.register::<Transform>("Transform");
        reg.register::<Name>("Name");
        reg.register::<Visible>("Visible");
        // PickBox (Box O): ueber ecs.entity.set konfigurierbar, von
        // level.pick/level.pick.rect ausgewertet.
        reg.register::<crate::level::PickBox>("PickBox");
        let registry: SharedRegistry = Arc::new(reg);

        let mut capabilities = CapabilityRegistry::new();
        let workspace = Arc::new(Workspace::from_env_or_cwd());
        // Das Audit-Werkzeug meldet sich zuerst an — sein Lesezeichen
        // füllt sich am Boot-Ende. So kennt das Audit (und das
        // Konsole-Panel) seine eigene Tür.
        let audit: Arc<Mutex<AuditReport>> = Arc::new(Mutex::new(AuditReport::default()));
        {
            let a = Arc::clone(&audit);
            capabilities.register(
                ToolSpec::simple(
                    "editor.registry.audit",
                    "Audit der doppelten Adressierbarkeit: Panel-Türen und Preset-Bindungen (ADR-0007)",
                ),
                move |_| {
                    Ok(a.lock()
                        .map(|r| r.to_value())
                        .unwrap_or_else(|_| serde_json::json!({ "probleme": ["Audit-Schloss defekt"] })))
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
        let agent_cfg: SharedAgentCfg = Arc::new(Mutex::new(AgentCfg::default()));
        // Der zentrale Boot: was die Umgebung mitbringt, steht ab
        // jetzt in genau dieser einen Zelle — Panels, Fenster und
        // Agentin lesen dasselbe, `agent.config` ueberschreibt.
        if let Some((konfig, quelle)) = agent_cfg_aus_umgebung(|k| std::env::var(k).ok()) {
            let mut zelle = agent_cfg.lock().expect("Agent-Konfiguration-Sperre");
            zelle.konfig = Some(konfig);
            zelle.quelle = Some(quelle);
        }
        {
            let cfg = agent_cfg.clone();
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
                    let mut zelle = cfg.lock().expect("Agent-Konfiguration-Sperre");
                    *zelle = AgentCfg {
                        konfig: Some(re_agent::ProviderConfig {
                            kind: art,
                            base_url: basis,
                            model: text("model")?,
                            api_key_env: schluessel,
                        }),
                        quelle: Some("sitzung"),
                    };
                    Ok(agent_bericht(&zelle))
                },
            );
        }
        {
            let cfg = agent_cfg.clone();
            capabilities.register(
                ToolSpec::simple(
                    "agent.config.get",
                    "Die eine zentrale Provider-Einstellung melden: kind, base_url, model, api_key_env und woher sie kommt (umgebung/sitzung) — niemals den Schlüsselwert",
                ),
                move |_| Ok(agent_bericht(&cfg.lock().expect("Agent-Konfiguration-Sperre"))),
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
        register_project_tools(&mut capabilities, project.clone(), workspace.clone());
        register_import_tools(&mut capabilities, project.clone(), workspace.clone());
        register_outliner_tools(&mut capabilities, world.clone(), registry.clone());
        // Stufen-1-Plugins (ADR-0007): VFX, Animation und der neue
        // Level-Editor erscheinen als Plugins über die Naht —
        // Deskriptor-Prüfung, Präfixregel und Panel-Anmeldung laufen
        // durch die Docks des Gastgebers.
        let level: crate::level::SharedLevelSettings =
            Arc::new(Mutex::new(crate::level::LevelSettings::default()));
        let seq: crate::seq::SharedSeqDoc = Arc::new(Mutex::new(crate::seq::SeqDoc::default()));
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
        let material_doc: crate::material::SharedMaterialDoc =
            Arc::new(Mutex::new(crate::material::MaterialDoc::default()));
        let mut panel_dock = EditorPanelDock::default();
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
                ))
                .with_plugin(crate::audio::AudioPlugin::new(
                    audio_doc.clone(),
                    audio_engine.clone(),
                    workspace.clone(),
                    state.clone(),
                    undo.clone(),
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
        // Panel-Katalog: Kern-Panels plus Plugin-Panels; dann das Audit
        // über alles, was die Registry und die Presets jetzt wissen.
        let mut panels = builtin_panels();
        panels.extend(panel_dock.specs);
        let presets: Vec<LayoutManifest> = ["default", "ue5", "vfx", "anim"]
            .iter()
            .filter_map(|n| LayoutManifest::embedded_named(n).ok())
            .collect();
        let report = registry_audit(&capabilities, &panels, &presets);
        for p in &report.problems {
            tracing::error!(problem = %p, "Registry-Audit");
        }
        if let Ok(mut a) = audit.lock() {
            *a = report;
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
            level,
            seq,
            audio: audio_doc,
            audio_engine,
            behavior: behavior_doc,
            behavior_sim,
            nav: nav_doc,
            nav_preview,
            terrain: terrain_doc,
            prof,
            material: material_doc,
            agent_cfg,
        }
    }

    /// Ist eine Fähigkeit registriert?
    pub fn has(&self, name: &str) -> bool {
        self.capabilities.has(name)
    }

    /// Eine Fähigkeit ausführen — derselbe Weg wie im Fenster und für die
    /// Agentin.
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
        for p in ["vfx", "timeline", "outliner", "inspector", "console"] {
            assert!(panels.contains(&json!(p)), "Panel fehlt im Katalog: {p}");
        }
        // Die Plugin-Panels melden sich über die Naht an, nicht über den
        // Kern-Katalog: ihre Türen stammen aus vfx.*/anim.*.
        assert!(report["werkzeuge"].as_u64().unwrap() >= 40);
        // Der Panel-Katalog im Kontext ist dieselbe Liste, die das Audit prüft.
        assert_eq!(
            ctx.panels.len() as u64,
            panels.len() as u64,
            "Katalog und Audit berichten verschiedene Panel-Zahlen"
        );
    }
}
