//! Die Gastgeber-Seite der Erweiterungs-Naht (M11 Box J, ADR-0007).
//!
//! Der Editor implementiert die beiden Docks der Naht auf seiner
//! `CapabilityRegistry` und seiner Panel-Katalog-Liste und prüft beim
//! Audit die Regel der doppelten Adressierbarkeit: jedes gelebte Panel
//! hat mindestens eine aufrufbare Tür, jedes Preset bindet nur
//! existente Capabilities. Das Audit läuft beim Boot und meldet als
//! Werkzeug `editor.registry.audit` — für Mensch, RPC und Agentin
//! durch dieselbe Tür.

use re_agent::CapabilityRegistry;
use re_plugin::{PanelSpec, PluginDescriptor, PluginError, Tier};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

use crate::layout::LayoutManifest;

/// Der Panel-Katalog als gemeinsame Zelle: Boot füllt ihn, die
/// Audit-Tür liest ihn, und mit Feature `dynamic` melden sich später
/// geladene Plugins in derselben Liste an (keine zweite Wahrheit).
pub type SharedPanelCatalog = Arc<Mutex<Vec<PanelSpec>>>;

/// Capability-Dock des Editors: Präfixregeln der Naht hart geprüft,
/// Duplikate abgewiesen (ein zweites `vfx.get` ist ein Unfall, kein
/// Override).
pub struct EditorCapabilityDock<'a> {
    pub reg: &'a mut CapabilityRegistry,
}

impl re_plugin::CapabilityDock for EditorCapabilityDock<'_> {
    fn register(
        &mut self,
        desc: &PluginDescriptor,
        tier: Tier,
        spec: re_agent::ToolSpec,
        runner: re_agent::BoxedRunner,
    ) -> Result<(), PluginError> {
        if !desc.allows_tool(tier, &spec.name) {
            return Err(PluginError::ForeignTool(desc.id.clone(), spec.name));
        }
        if self.reg.has(&spec.name) {
            return Err(PluginError::Dock(format!(
                "Werkzeug '{}' ist schon angemeldet",
                spec.name
            )));
        }
        self.reg.register_boxed(spec, runner);
        Ok(())
    }
}

/// Panel-Dock des Editors: nimmt die Panel-Kataloge der Plugins auf.
/// Die leere-Tür-Regel steckt schon im Typen `PanelSpec`; wir prüfen
/// trotzdem erneut (manuell konstruierte Specs) und verbieten
/// Doppel-Ids.
#[derive(Default)]
pub struct EditorPanelDock {
    pub specs: Vec<PanelSpec>,
}

/// Die Regeln der doppelten Adressierbarkeit für Panel-Anmeldungen
/// (ADR-0007): mindestens eine Capability-Tür, keine Doppel-Ids.
/// Beide Docks — der Boot-Katalog und die gemeinsame Zelle — prüfen
/// durch dieses Helperchen, damit es keine zweite Wahrheit gibt.
fn pruefe_panel_anmeldung(
    specs: &[PanelSpec],
    desc: &PluginDescriptor,
    spec: &PanelSpec,
) -> Result<(), PluginError> {
    if spec.capabilities.is_empty() {
        return Err(PluginError::Dock(format!(
            "Panel '{}' aus Plugin '{}' ohne Capability-Tür",
            spec.id, desc.id
        )));
    }
    if specs.iter().any(|p| p.id == spec.id) {
        return Err(PluginError::Dock(format!(
            "Panel '{}' wurde doppelt angemeldet",
            spec.id
        )));
    }
    Ok(())
}

impl re_plugin::PanelDock for EditorPanelDock {
    fn add_panel(&mut self, desc: &PluginDescriptor, spec: PanelSpec) -> Result<(), PluginError> {
        pruefe_panel_anmeldung(&self.specs, desc, &spec)?;
        self.specs.push(spec);
        Ok(())
    }
}

/// Panel-Dock über der gemeinsamen Katalogzelle: zur Laufzeit geladene
/// Plugins (Stufe 2, Feature `dynamic`) melden sich in dieselbe Liste
/// wie die Boot-Panels — Audit und UI sehen eine Wahrheit. Dieselben
/// Regeln wie beim Boot-Dock: mindestens eine Tür, keine Doppel-Ids.
pub struct SharedPanelDock(pub SharedPanelCatalog);

impl re_plugin::PanelDock for SharedPanelDock {
    fn add_panel(&mut self, desc: &PluginDescriptor, spec: PanelSpec) -> Result<(), PluginError> {
        let mut g = self
            .0
            .lock()
            .map_err(|_| PluginError::Dock("Panel-Zelle defekt".into()))?;
        pruefe_panel_anmeldung(&g, desc, &spec)?;
        g.push(spec);
        Ok(())
    }
}

/// Die Panels des Editor-Kerns — jede Funktion mit ihrer Tür. Die
/// Bindung nennt die Capability, die dem Agenten denselben Zugriff
/// gibt, den das Panel dem Menschen zeigt (Regel der doppelten
/// Adressierbarkeit; ADR-0001: UI ist Kunde der Registry).
pub fn builtin_panels() -> Vec<PanelSpec> {
    let spec = |id: &str, title: &str, caps: &[&str]| PanelSpec {
        id: id.into(),
        title: title.into(),
        capabilities: caps.iter().map(|c| (*c).into()).collect(),
        default_visible: true,
    };
    vec![
        spec(
            "outliner",
            "Outliner",
            &[
                "ecs.entities",
                "ecs.entity.get",
                "ecs.entity.set",
                "ecs.component.add",
                "editor.selection.set",
            ],
        ),
        spec(
            "inspector",
            "Inspektor",
            &["ecs.entity.get", "ecs.entity.set", "ecs.component.default"],
        ),
        spec("place", "Place Actors", &["scene.grundform"]),
        spec(
            "content",
            "Content Browser",
            &["asset.liste", "scene.spawn"],
        ),
        spec("console", "Konsole", &["editor.registry.audit"]),
        spec("assistant", "KI-Assistent", &["editor.stats"]),
        spec(
            "viewport",
            "Viewport",
            &["editor.camera.get", "editor.camera.set"],
        ),
        // Kiste UE17: das System-Panel — die System-Türen des Editors und
        // die always-existing Sandkisten-Türen bekommen ein Gesicht. Es ist
        // nie vorgegeben sichtbar (kein Preset, kein Boot-Rahmen) und holt
        // sich seinen Platz über `editor.panels.sicht`; so bleiben die
        // Bild-Pins bitgleich. Die zwei Türen des nativen Laders
        // (`plugin.list`, `plugin.load`) kommen erst mit dem Feature
        // `dynamic` ins Register — sie stehen darum nicht im Katalog.
        PanelSpec {
            id: "sys".into(),
            title: "System".into(),
            capabilities: crate::panels::SYS_DOK_TUEREN
                .iter()
                .map(|c| (*c).into())
                .collect(),
            default_visible: false,
        },
    ]
}

/// Ergebnis des Registry-Audits: Katalog, Werkzeugzahl, Probleme.
#[derive(Clone, Debug, Default)]
pub struct AuditReport {
    pub panels: Vec<String>,
    pub tools: usize,
    pub problems: Vec<String>,
}

impl AuditReport {
    /// Alles in Ordnung?
    pub fn ok(&self) -> bool {
        self.problems.is_empty()
    }

    /// JSON für das Werkzeug `editor.registry.audit`.
    pub fn to_value(&self) -> Value {
        json!({
            "panels": self.panels,
            "werkzeuge": self.tools,
            "probleme": self.problems,
            "ok": self.ok(),
        })
    }
}

/// Die doppelte Adressierbarkeit, maschinengeprüft (ADR-0007,
/// Entscheidung 4):
///
/// 1. jedes angemeldete Panel nennt mindestens eine existierende
///    Capability und hat damit eine aufrufbare Tür;
/// 2. jedes eingebaute Preset lebt nur Panels, deren Id im Katalog
///    ist, und bindet nur Capabilities, die die Registry kennt.
///
/// Probleme werden gesammelt, nicht paniert — das Tor entscheidet,
/// der Kern soll berichten können.
pub fn registry_audit(
    caps: &CapabilityRegistry,
    panels: &[PanelSpec],
    presets: &[LayoutManifest],
) -> AuditReport {
    let mut report = AuditReport {
        panels: panels.iter().map(|p| p.id.clone()).collect(),
        tools: caps.len(),
        problems: Vec::new(),
    };
    report.panels.sort();
    for p in panels {
        if p.capabilities.is_empty() {
            report
                .problems
                .push(format!("panel '{}' hat keine Tür", p.id));
            continue;
        }
        for c in &p.capabilities {
            if !caps.has(c) {
                report.problems.push(format!(
                    "panel '{}' nennt unbekannte Capability '{c}'",
                    p.id
                ));
            }
        }
    }
    for m in presets {
        for id in m.panel_ids() {
            if !panels.iter().any(|p| p.id == id) {
                report.problems.push(format!(
                    "preset '{}' lebt panel '{id}' ohne angemeldeten Katalogeintrag",
                    m.name
                ));
            }
        }
        if let Err(e) = m.validate_against(|c| caps.has(c)) {
            report.problems.push(format!("preset '{}': {e}", m.name));
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::capability::ToolSpec;
    use re_plugin::{CapabilityDock, PanelDock, PLUGIN_API_VERSION};

    fn desc(id: &str, prefix: &str) -> PluginDescriptor {
        PluginDescriptor {
            id: id.into(),
            major: 1,
            min_api: PLUGIN_API_VERSION,
            tool_prefix: prefix.into(),
            summary: "Test-Plugin".into(),
        }
    }

    fn nop() -> re_agent::BoxedRunner {
        std::sync::Arc::new(|_| Ok(serde_json::json!({ "ok": true })))
    }

    #[test]
    fn capa_dock_weist_fremdewaerke_ab() {
        // Ein dynamisches Plugin darf nur sein Eigen-Präfix anmelden —
        // ein Griff nach editor.* ist ein Fremdwerkzeug (ADR-0007).
        let mut reg = CapabilityRegistry::new();
        let mut dock = EditorCapabilityDock { reg: &mut reg };
        let d = desc("fremd", "fremd.");
        let e = dock
            .register(
                &d,
                Tier::Dynamic,
                ToolSpec::simple("editor.stats", "x"),
                nop(),
            )
            .expect_err("editor.* gehört keinem Fremd-Plugin");
        assert!(matches!(e, PluginError::ForeignTool(_, _)), "{e:?}");
        // Die eigene Tür geht durch.
        dock.register(
            &d,
            Tier::Dynamic,
            ToolSpec::simple("fremd.tool", "x"),
            nop(),
        )
        .unwrap();
        assert!(reg.has("fremd.tool"));
    }

    #[test]
    fn capa_dock_weist_duplikate_ab() {
        // Ein zweites vfx.get ist ein Unfall, kein Override.
        let mut reg = CapabilityRegistry::new();
        let mut dock = EditorCapabilityDock { reg: &mut reg };
        let d = desc("re-vfx", "vfx.");
        dock.register(&d, Tier::Static, ToolSpec::simple("vfx.get", "x"), nop())
            .unwrap();
        let e = dock
            .register(&d, Tier::Static, ToolSpec::simple("vfx.get", "y"), nop())
            .expect_err("Duplikat muss abgewiesen werden");
        assert!(matches!(e, PluginError::Dock(_)), "{e:?}");
    }

    #[test]
    fn panel_dock_verlangt_tuer_und_eindeutigkeit() {
        let mut dock = EditorPanelDock::default();
        let d = desc("re-vfx", "vfx.");
        // Panel ohne Tür — per Typ verboten, muss aber auch bei
        // manueller Konstruktion scheitern.
        let ohne = PanelSpec {
            id: "geister".into(),
            title: "Geist".into(),
            capabilities: Vec::new(),
            default_visible: true,
        };
        assert!(matches!(
            dock.add_panel(&d, ohne),
            Err(PluginError::Dock(_))
        ));
        let echt = PanelSpec {
            id: "vfx".into(),
            title: "VFX".into(),
            capabilities: vec!["vfx.get".into()],
            default_visible: true,
        };
        dock.add_panel(&d, echt.clone()).unwrap();
        assert!(matches!(
            dock.add_panel(&d, echt),
            Err(PluginError::Dock(_))
        ));
    }

    #[test]
    fn audit_entoernt_panel_ohne_tuer_und_fremdpanel() {
        let mut reg = CapabilityRegistry::new();
        reg.register(ToolSpec::simple("vfx.get", "x"), |_| {
            Ok(serde_json::json!({}))
        });
        // Panel nennt eine Capability, die niemand stellt.
        let panels = vec![PanelSpec {
            id: "vfx".into(),
            title: "VFX".into(),
            capabilities: vec!["vfx.verkauft".into()],
            default_visible: true,
        }];
        let report = registry_audit(&reg, &panels, &[]);
        assert!(!report.ok());
        assert!(report
            .problems
            .iter()
            .any(|p| p.contains("unbekannte Capability 'vfx.verkauft'")));
        // Preset lebt ein Panel, das niemand angemeldet hat.
        let gut = vec![PanelSpec {
            id: "vfx".into(),
            title: "VFX".into(),
            capabilities: vec!["vfx.get".into()],
            default_visible: true,
        }];
        let report = registry_audit(&reg, &gut, &[LayoutManifest::embedded()]);
        assert!(!report.ok());
        assert!(report
            .problems
            .iter()
            .any(|p| p.contains("ohne angemeldeten Katalogeintrag")));
    }
}
