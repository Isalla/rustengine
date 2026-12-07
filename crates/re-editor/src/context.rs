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
