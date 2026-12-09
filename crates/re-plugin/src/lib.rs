//! Die Erweiterungs-Naht (M11 Box J, [ADR-0007](../../../docs/adr/0007-plugin-architecture.md)).
//!
//! Engine- und Editor-Funktionen erscheinen als Plugins über EINER
//! stabilen API: ein Plugin bekommt einen [`PluginHost`] mit Docks
//! (Capability-Registry, Panel-Registry; ECS-Schedule, Importer und
//! Render-Pässe folgen mit ihren ersten Verbrauchern) und darf nur an
//! diesen Docks etwas anmelden. Der Gastgeber entscheidet, welche
//! Stufe das Plugin fährt: Stufe 1 ist der statisch eingewarpte
//! In-Tree-Plugin-Crate (Standard, läuft überall inkl. wasm), Stufe 2
//! ist dynamisches Laden (Opt-in; nur Wasm sandboxed, natives `.so`
//! ist ein Werkzeug der Ersten Entwicklung).
//!
//! Die Naht ist ein Versionsvertrag: [`PLUGIN_API_VERSION`] hebt mit,
//! wenn sich das Interface ändert; ein Plugin deklariert seine
//! Mindestversion im [`PluginDescriptor`] und der Gastgeber weist eine
//! Major-Diskrepanz beim Start ab.

#[cfg(feature = "dynamic")]
pub mod dynamic;
#[cfg(feature = "wasm")]
pub mod wasm;

use re_agent::ToolSpec;
use std::fmt;

/// Version der Erweiterungs-API. Regel (ADR-0007): Änderungen an den
/// Signaturen dieses Crates heben die Major-Version; rein additive
/// Docks/Optionen heben Minor.
pub const PLUGIN_API_VERSION: u32 = 1;

/// Minor-Zähler der API (additive Erweiterungen seit dem letzten
/// Major-Hebungen; Plugins dürfen ihn für optionale Docks abfragen).
pub const PLUGIN_API_MINOR: u32 = 0;

/// Namensräume, die nur In-Tree-Code (Stufe 1) anmelden darf — die
/// Tür der doppelten Adressierbarkeit bleibt so überprüfbar.
pub const RESERVED_NAMESPACES: &[&str] = &["editor.", "world."];

/// Ladestufe eines Plugins (ADR-0007, Entscheidung 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Statisch eingewarpt, In-Tree, darf reservierte Namensräume nutzen.
    Static,
    /// Dynamisch geladen (Wasm oder natives Opt-in): striktes
    /// Eigen-Präfix, kein Zugriff auf reservierte Namensräume.
    Dynamic,
}

/// Selbstauskunft eines Plugins — der Gastgeber prüft sie vor `register`.
#[derive(Clone, Debug)]
pub struct PluginDescriptor {
    /// Kleiderhaken-Id, z. B. `re-vfx`. Nur `[a-z0-9-]`.
    pub id: String,
    /// Plugin-eigene Semver-Hauptversion (Ankündigungsqualität; die
    /// Naht prüft nur die API-Version, nicht diese).
    pub major: u32,
    /// Mindest-API-Version, gegen die das Plugin gebaut wurde.
    pub min_api: u32,
    /// Eigenes Werkzeug-Präfix inklusive Punkt, z. B. `vfx.`.
    pub tool_prefix: String,
    /// Menschentext in einer Zeile (für `editor.plugins.list`).
    pub summary: String,
}

impl PluginDescriptor {
    /// Werkzeug-Namen, die dieses Plugin anmelden darf: bei Stufe 2
    /// ausschließlich das Eigen-Präfix; Stufe 1 (In-Tree) darf
    /// zusätzlich in reservierte Räume (siehe [`RESERVED_NAMESPACES`]).
    pub fn allows_tool(&self, tier: Tier, name: &str) -> bool {
        match tier {
            Tier::Dynamic => name.starts_with(&self.tool_prefix),
            Tier::Static => true,
        }
    }
}

/// Fehler an der Naht — die Meldung sagt immer, was zu tun ist
/// (ADR-0007: Major-Abweisung mit Handlungsansage).
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    #[error(
        "Plugin '{id}' verlangt API >= {min_api}, dieser Gastgeber liefert nur {host_api}: \
         Plugin neu bauen oder Engine aktualisieren"
    )]
    ApiMismatch {
        id: String,
        min_api: u32,
        host_api: u32,
    },
    #[error("Plugin '{0}' meldet Werkzeug '{1}' außerhalb seines Präfixes an")]
    ForeignTool(String, String),
    #[error("Plugin-Id '{0}' unzulässig (nur [a-z0-9-], nicht leer)")]
    BadId(String),
    #[error("doppelte Plugin-Id '{0}'")]
    DuplicateId(String),
    #[error("Dock-Fehler: {0}")]
    Dock(String),
    #[error("dynamisches Plugin '{file}': {reason}")]
    Dynamic { file: String, reason: String },
}

/// Prüft einen Descriptor gegen die laufende API. Major-Diskrepanz
/// (gefragte Version liegt über der API) ist harte Abweisung; ein
/// Plugin, das gegen eine ältere API gebaut wurde, ist willkommen.
pub fn check_api(desc: &PluginDescriptor) -> Result<(), PluginError> {
    if desc.min_api > PLUGIN_API_VERSION {
        return Err(PluginError::ApiMismatch {
            id: desc.id.clone(),
            min_api: desc.min_api,
            host_api: PLUGIN_API_VERSION,
        });
    }
    let id_ok = !desc.id.is_empty()
        && desc
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !id_ok {
        return Err(PluginError::BadId(desc.id.clone()));
    }
    Ok(())
}

/// Die eine Capability-Tür der Naht: der Gastgeber (Editor/Engine)
/// implementiert das auf seiner [`re_agent::capability::CapabilityRegistry`].
pub trait CapabilityDock {
    /// Meldet ein Werkzeug an. Die Implementierung MUSS
    /// [`PluginDescriptor::allows_tool`] prüfen und sonst
    /// [`PluginError::ForeignTool`] liefern.
    fn register(
        &mut self,
        desc: &PluginDescriptor,
        tier: Tier,
        spec: ToolSpec,
        runner: std::sync::Arc<
            dyn Fn(re_agent::capability::Json) -> Result<re_agent::capability::Json, String>
                + Send
                + Sync,
        >,
    ) -> Result<(), PluginError>;
}

/// Ein Panel, das ein Plugin einbringt. Die Regel der doppelten
/// Adressierbarkeit (ADR-0007, Entscheidung 4) steckt hier im Typ:
/// ohne mindestens einen Capability-Namen gibt es kein Panel.
#[derive(Clone, Debug)]
pub struct PanelSpec {
    /// Panel-Id, z. B. `vfx-graph`.
    pub id: String,
    /// Titel für Tab und Menü.
    pub title: String,
    /// Mindestens ein Capability-Werkzeug, das dieses Panel antreibt
    /// (leere Liste ist ein Konstruktionsfehler).
    pub capabilities: Vec<String>,
    /// Startet sichtbar (true) oder nur über das Menü (false).
    pub default_visible: bool,
}

/// Die Panel-Tür der Naht. Der Gastgeber zeichnet später den Kern —
/// er verifiziert beim Binden, dass jedes Panel-Werkzeug existiert
/// (dasselbe Material wie das Audit `editor.registry.audit`).
pub trait PanelDock {
    fn add_panel(&mut self, desc: &PluginDescriptor, spec: PanelSpec) -> Result<(), PluginError>;
}

/// Was ein Plugin beim Anmelden anfassen darf: die Docks, sonst nichts.
/// Neue Docks (ECS-Schedule, Importer, Render-Pässe) kommen additiv
/// dazu, sobald ihr erster Verbraucher sie braucht.
pub struct PluginHost<'a> {
    pub capabilities: &'a mut dyn CapabilityDock,
    pub panels: &'a mut dyn PanelDock,
}

/// Bequemer Griff für In-Tree-Codes (Stufe 1), der dieselben
/// Anmeldezeilen schreibt wie früher: `seam.register(spec, laufwerk)`
/// — nur daß jede Anmeldung jetzt über die Naht läuft und damit
/// präfixgeprüft, protokolliert und auditierbar ist. Ein Abweisungs-
/// fehler ist hier ein Programmierfehler (In-Tree darf alles anmelden,
/// Duplikate meldet der Gastgeber): er wird geloggt und das Audit hebt
/// die fehlende Tür ohnehin.
pub struct Seam<'a> {
    dock: &'a mut dyn CapabilityDock,
    desc: PluginDescriptor,
}

impl<'a> Seam<'a> {
    pub fn new(dock: &'a mut dyn CapabilityDock, desc: PluginDescriptor) -> Self {
        Self { dock, desc }
    }

    pub fn register<F>(&mut self, spec: ToolSpec, f: F)
    where
        F: Fn(re_agent::capability::Json) -> Result<re_agent::capability::Json, String>
            + Send
            + Sync
            + 'static,
    {
        if let Err(e) = self.register_try(spec.clone(), f) {
            tracing::error!(tool = %spec.name, error = %e, "Naht: Anmeldung abgewiesen");
        }
    }

    /// Wie [`Seam::register`], aber der Abweisungsfehler erreicht das
    /// Plugin: Pflicht für Stufe-2-Anmeldungen, wo eine abgewiesene
    /// Tür (Duplikat, Präfxverstoß) den Ladeversuch scheitern lassen
    /// muss — ein geladenes Plugin, das meldet, aber nichts anmeldet,
    /// fälscht seinen eigenen Beweis.
    pub fn register_try<F>(&mut self, spec: ToolSpec, f: F) -> Result<(), PluginError>
    where
        F: Fn(re_agent::capability::Json) -> Result<re_agent::capability::Json, String>
            + Send
            + Sync
            + 'static,
    {
        self.dock
            .register(&self.desc, Tier::Static, spec, std::sync::Arc::new(f))
    }
}

/// Der einfachste ehrliche Gastgeber: schreibt alles direkt in die
/// `CapabilityRegistry` (Präfixregeln prüft der echte Editor-Dock;
/// dieses Dock ist für Tests und Werkzeuge ohne Plugin-Gastgeber).
pub struct DirectDock<'a>(pub &'a mut re_agent::CapabilityRegistry);

impl CapabilityDock for DirectDock<'_> {
    fn register(
        &mut self,
        _desc: &PluginDescriptor,
        _tier: Tier,
        spec: ToolSpec,
        runner: std::sync::Arc<
            dyn Fn(re_agent::capability::Json) -> Result<re_agent::capability::Json, String>
                + Send
                + Sync,
        >,
    ) -> Result<(), PluginError> {
        self.0.register_boxed(spec, runner);
        Ok(())
    }
}

/// Ein Plugin: Selbstauskunft plus Anmeldung an den Docks.
pub trait EnginePlugin {
    fn descriptor(&self) -> &PluginDescriptor;

    /// Ladestufe; In-Tree-Crates bleiben bei [`Tier::Static`].
    fn tier(&self) -> Tier {
        Tier::Static
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError>;
}

/// Die explizite Plugin-Liste des Gastgebers (Stufe 1). Installation
/// folgt der Id-Reihenfolge — nicht der Registerierreihenfolge —,
/// damit Boot und Audit deterministisch sind.
#[derive(Default)]
pub struct PluginSet {
    plugins: Vec<Box<dyn EnginePlugin>>,
}

impl PluginSet {
    pub fn new() -> Self {
        Self::default()
    }

    /// Nimmt das Plugin auf (noch ohne Registrierung).
    pub fn with_plugin<P: EnginePlugin + 'static>(mut self, plugin: P) -> Self {
        self.plugins.push(Box::new(plugin));
        self
    }

    /// Anzahl der aufgenommenen Plugins.
    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    /// Kein einziges Plugin? (Clippy-Partner zu [`PluginSet::len`].)
    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    /// Prüft alle Deskriptoren (Version, Id, Duplikate) und meldet
    /// dann jedes Plugin in Id-Reihenfolge an den Docks an.
    pub fn install(&mut self, host: &mut PluginHost<'_>) -> Result<Vec<String>, PluginError> {
        self.plugins
            .sort_by(|a, b| a.descriptor().id.cmp(&b.descriptor().id));
        let mut seen: Vec<&str> = Vec::with_capacity(self.plugins.len());
        for p in &self.plugins {
            let desc = p.descriptor();
            check_api(desc)?;
            if seen.contains(&desc.id.as_str()) {
                return Err(PluginError::DuplicateId(desc.id.clone()));
            }
            seen.push(desc.id.as_str());
        }
        let mut loaded = Vec::with_capacity(self.plugins.len());
        for p in self.plugins.iter() {
            let desc = p.descriptor();
            let tier = p.tier();
            p.register(host)?;
            tracing::info!(plugin = %desc.id, tier = ?tier, major = desc.major, "Plugin angemeldet");
            loaded.push(desc.id.clone());
        }
        Ok(loaded)
    }
}

impl fmt::Debug for PluginSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<&str> = self
            .plugins
            .iter()
            .map(|p| p.descriptor().id.as_str())
            .collect();
        f.debug_struct("PluginSet").field("plugins", &ids).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::ToolSpec;
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn desc(id: &str, prefix: &str) -> PluginDescriptor {
        PluginDescriptor {
            id: id.into(),
            major: 1,
            min_api: 1,
            tool_prefix: prefix.into(),
            summary: "Test-Plugin".into(),
        }
    }

    #[derive(Default)]
    struct FakeCaps {
        tools: Rc<RefCell<Vec<String>>>,
    }

    impl CapabilityDock for FakeCaps {
        fn register(
            &mut self,
            d: &PluginDescriptor,
            tier: Tier,
            spec: ToolSpec,
            _runner: std::sync::Arc<
                dyn Fn(re_agent::capability::Json) -> Result<re_agent::capability::Json, String>
                    + Send
                    + Sync,
            >,
        ) -> Result<(), PluginError> {
            if !d.allows_tool(tier, &spec.name) {
                return Err(PluginError::ForeignTool(d.id.clone(), spec.name));
            }
            self.tools.borrow_mut().push(spec.name);
            Ok(())
        }
    }

    #[derive(Default)]
    struct FakePanels {
        panels: Rc<RefCell<Vec<String>>>,
    }

    impl PanelDock for FakePanels {
        fn add_panel(&mut self, _d: &PluginDescriptor, spec: PanelSpec) -> Result<(), PluginError> {
            if spec.capabilities.is_empty() {
                return Err(PluginError::Dock(format!(
                    "Panel '{}' ohne Capability-Bindung",
                    spec.id
                )));
            }
            self.panels.borrow_mut().push(spec.id);
            Ok(())
        }
    }

    struct GreedyPlugin;

    impl EnginePlugin for GreedyPlugin {
        fn descriptor(&self) -> &PluginDescriptor {
            // Leaks once per call — fine for tests, cheap id source.
            static D: std::sync::OnceLock<PluginDescriptor> = std::sync::OnceLock::new();
            D.get_or_init(|| desc("greedy", "greedy."))
        }

        fn tier(&self) -> Tier {
            Tier::Dynamic
        }

        fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
            // Stufe 2 in einem reservierten Raum: muss abgewiesen werden.
            host.capabilities.register(
                self.descriptor(),
                self.tier(),
                ToolSpec::simple("editor.sneak", "fremdes Tor"),
                std::sync::Arc::new(|_| Ok(json!({}))),
            )
        }
    }

    struct GoodPlugin {
        d: PluginDescriptor,
        tools: Rc<RefCell<Vec<String>>>,
    }

    impl EnginePlugin for GoodPlugin {
        fn descriptor(&self) -> &PluginDescriptor {
            &self.d
        }

        fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
            host.capabilities.register(
                &self.d,
                self.tier(),
                ToolSpec::simple("spark.spawn", "Funkensprüh"),
                std::sync::Arc::new(|_| Ok(json!({}))),
            )?;
            self.tools.borrow_mut().push("spark.spawn".into());
            host.panels.add_panel(
                &self.d,
                PanelSpec {
                    id: "spark-view".into(),
                    title: "Funken".into(),
                    capabilities: vec!["spark.spawn".into()],
                    default_visible: true,
                },
            )
        }
    }

    #[test]
    fn api_vertrag_weist_zu_neue_naht_ab() {
        let mut d = desc("spaeter", "sp.");
        d.min_api = PLUGIN_API_VERSION + 1;
        let e = check_api(&d).unwrap_err();
        assert!(e.to_string().contains("neu bauen"), "{e}");
        // Ältere Mindestversion ist willkommen (Abwärtskompatibilität).
        d.min_api = 0;
        assert!(check_api(&d).is_ok());
    }

    #[test]
    fn plugin_id_nur_kleidehaken_zeichen() {
        assert!(check_api(&desc("re-vfx", "vfx.")).is_ok());
        assert!(matches!(
            check_api(&desc("Re_VFX", "vfx.")),
            Err(PluginError::BadId(_))
        ));
    }

    #[test]
    fn stufe_zu_kann_nicht_in_reservierten_raum() {
        let d = desc("fremdling", "fl.");
        assert!(!d.allows_tool(Tier::Dynamic, "editor.sneak"));
        assert!(d.allows_tool(Tier::Dynamic, "fl.werkzeug"));
        // Stufe 1 darf in reservierte Räume (In-Tree-Privileg).
        assert!(d.allows_tool(Tier::Static, "editor.werkzeug"));
    }

    #[test]
    fn set_installiert_in_id_reihenfolge_und_zaehlt() {
        // Zwei getrennte Bücher: das Dock führt jede Anmeldung auf,
        // das Plugin zählt seine eigenen Schritte.
        let dock_tools = Rc::new(RefCell::new(Vec::new()));
        let own_tools = Rc::new(RefCell::new(Vec::new()));
        let panel_ids = Rc::new(RefCell::new(Vec::new()));
        let mut caps = FakeCaps {
            tools: Rc::clone(&dock_tools),
        };
        let mut panels = FakePanels {
            panels: Rc::clone(&panel_ids),
        };
        let mut set = PluginSet::new()
            .with_plugin(GoodPlugin {
                d: desc("zwo", "z."),
                tools: Rc::clone(&own_tools),
            })
            .with_plugin(GoodPlugin {
                d: desc("eins", "e."),
                tools: own_tools,
            });
        let loaded = {
            let mut host = PluginHost {
                capabilities: &mut caps,
                panels: &mut panels,
            };
            set.install(&mut host).unwrap()
        };
        assert_eq!(loaded, vec!["eins".to_string(), "zwo".to_string()]);
        assert_eq!(dock_tools.borrow().len(), 2);
        assert_eq!(panel_ids.borrow().as_slice(), ["spark-view", "spark-view"]);
    }

    #[test]
    fn stufe_zu_auf_der_falschen_spur_wird_hart_abgewiesen() {
        let mut caps = FakeCaps {
            tools: Rc::new(RefCell::new(Vec::new())),
        };
        let mut panels = FakePanels {
            panels: Rc::new(RefCell::new(Vec::new())),
        };
        let mut set = PluginSet::new().with_plugin(GreedyPlugin);
        let e = {
            let mut host = PluginHost {
                capabilities: &mut caps,
                panels: &mut panels,
            };
            set.install(&mut host).unwrap_err()
        };
        assert!(matches!(e, PluginError::ForeignTool(_, _)), "{e:?}");
    }

    #[test]
    fn doppelte_id_ist_feierabend() {
        let mut caps = FakeCaps {
            tools: Rc::new(RefCell::new(Vec::new())),
        };
        let mut panels = FakePanels {
            panels: Rc::new(RefCell::new(Vec::new())),
        };
        let tools = Rc::new(RefCell::new(Vec::new()));
        let mut set = PluginSet::new()
            .with_plugin(GoodPlugin {
                d: desc("klone", "k."),
                tools: Rc::clone(&tools),
            })
            .with_plugin(GoodPlugin {
                d: desc("klone", "k."),
                tools,
            });
        let e = {
            let mut host = PluginHost {
                capabilities: &mut caps,
                panels: &mut panels,
            };
            set.install(&mut host).unwrap_err()
        };
        assert!(matches!(e, PluginError::DuplicateId(_)), "{e:?}");
    }
}
