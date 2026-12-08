//! M11 Scripting-Ebene (ADR-0008): Lua sitzt auf der Capability-Naht,
//! nicht darunter. Das Kernel-Crate `re-script` stellt die VM; dieses
//! Modul verdrahtet sie mit dem Editor — als Stufe-1-Plugin über
//! dieselbe Naht wie jedes andere Werkzeug (Paritäts-Doktrin: was ein
//! Skript tut, tut die Agentin durch dieselben Türen).
//!
//! Genau zwei Türen, kein mehr (ADR-0008, Punkt 5):
//!
//! * `script.run` — Inline-Code, sofortiger Bericht. Console und
//!   Agentin tippen keine Romane; das Kernel kappt bei 64 KB.
//! * `script.run_file` — Pfad **relativ zum Projekt-Workspace**
//!   (Skripte sind Projektdateien, versioniert vom Benutzer). Der
//!   Workspace-Güter `resolve` wehrt `..` und Ausflüge ab, ehe die
//!   erste Byte gelesen wird.
//!
//! Die VM kennt den Editor nicht — sie sieht nur den [`re_script::Wirt`].
//! Der Wirt hier reicht Anfragen durch die **selbe Tafel** (Box-AG-
//! Muster: Registry-Klon zeigt auf dieselbe Arc-Zelle, die Sperre hält
//! nur beim Griff, nie während des Laufens — Reentranz ohne Tod). Ein
//! Skript ist ein Blatt, keine Kette: Rückwärtsaufrufe auf `script.*`
//! und `agent.run` weist der Wirt ab, sonst zöge jedes Skript beliebig
//! viele VMs oder Agenten-Läufe nach sich — die Endscharfe wäre
//! geborgt statt gebaut.

use std::sync::Arc;

use serde_json::{json, Value};

use re_agent::capability::{CapabilityRegistry, ToolSpec};
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_script::{Wirt, DEFAULT_BUDGET};

use crate::workspace::Workspace;

/// Der Deskriptor der Scripting-Stufe: alle Türen unter `script.`.
pub fn script_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-script-stufe".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "script.".into(),
        summary: "Lua-Skriptebene ueber die Capability-Naht: script.run \
                  und script.run_file (ADR-0008)"
            .into(),
    }
}

/// Der Editor-Wirt: die eine Tür durch die Tafel, Protokoll ins
/// Trace, Werkzeugliste als read-only Metadaten.
struct EditorWirt {
    /// Dieselbe Tafel wie Panel, Konsole und Agentin (Arc-Klon).
    tafel: CapabilityRegistry,
}

impl Wirt for EditorWirt {
    fn anfrage(&self, werkzeug: &str, argumente: Value) -> Result<Value, String> {
        // Ein Skript ist ein Blatt: keine zweiten VMs, keine Agenten-
        // Läufe aus dem Lauf heraus — die Endscharfe gehört dem Editor.
        if werkzeug.starts_with("script.") || werkzeug == "agent.run" {
            return Err(format!(
                "Tuer '{werkzeug}' ist im Skript verboten — Skripte rufen \
                 keine Skript-Tueren und nicht die Agentin"
            ));
        }
        self.tafel
            .call(werkzeug, argumente)
            .map_err(|e| e.to_string())
    }

    fn protokolliere(&self, text: &str) {
        tracing::info!(target: "script", "{text}");
    }

    fn werkzeuge(&self) -> Vec<String> {
        self.tafel.names()
    }
}

/// Stufe-1-Plugin (ADR-0007): die beiden Scripting-Türen über die
/// Naht. Der Wirt braucht die Tafel als Klon (Box-AG) und den
/// Workspace für `script.run_file`.
pub struct ScriptPlugin {
    desc: PluginDescriptor,
    tafel: CapabilityRegistry,
    workspace: Arc<Workspace>,
}

impl ScriptPlugin {
    pub fn new(tafel: CapabilityRegistry, workspace: Arc<Workspace>) -> Self {
        Self {
            desc: script_descriptor(),
            tafel,
            workspace,
        }
    }
}

/// `budget`-Argument: wenn vorhanden, eine positive Ganzzahl. Die
/// Kernel klammert zusätzlich gegen Unter- und Obergrenze.
fn budget_aus(args: &Value) -> Result<u64, String> {
    match args.get("budget") {
        None => Ok(DEFAULT_BUDGET),
        Some(v) => {
            let b = v
                .as_i64()
                .ok_or_else(|| "'budget' muss eine Ganzzahl sein".to_string())?;
            if b <= 0 {
                return Err("'budget' muss positiv sein".to_string());
            }
            Ok(b as u64)
        }
    }
}

impl EnginePlugin for ScriptPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        let wirt: Arc<dyn Wirt + Send + Sync> = Arc::new(EditorWirt {
            tafel: self.tafel.clone(),
        });

        let w = wirt.clone();
        seam.register(
            ToolSpec::new(
                "script.run",
                "Lua-Inline-Skript ausfuehren (ADR-0008): editor.call ist die einzige \
                 Tuer; Bericht mit rueckgabe, protokoll und schritten; optional budget",
                json!({ "typ": "object", "felder": {
                    "code": { "typ": "string" },
                    "budget": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let code = args
                    .get("code")
                    .and_then(|v| v.as_str())
                    .ok_or("'code' fehlt")?;
                let budget = budget_aus(&args)?;
                re_script::ausfuehren(w.clone(), code, budget)
            },
        );

        let ws = self.workspace.clone();
        let w = wirt.clone();
        seam.register(
            ToolSpec::new(
                "script.run_file",
                "Lua-Skript aus dem Projekt-Workspace ausfuehren: Pfad relativ, \
                 '..' und Ausfluege abgewehrt; Bericht wie bei script.run",
                json!({ "typ": "object", "felder": {
                    "pfad": { "typ": "string" },
                    "budget": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let raw = args
                    .get("pfad")
                    .and_then(|v| v.as_str())
                    .ok_or("'pfad' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let code = std::fs::read_to_string(&pfad)
                    .map_err(|e| format!("{}: {e}", pfad.display()))?;
                let budget = budget_aus(&args)?;
                re_script::ausfuehren(w.clone(), &code, budget)
            },
        );

        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "script".into(),
                title: "Skript".into(),
                capabilities: vec!["script.run".into(), "script.run_file".into()],
                default_visible: false,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use re_plugin::{DirectDock, PluginHost};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Einziges Temp-Verzeichnis je Anruf (Pi-TMPDIR zeigt ins Projekt).
    fn temp_workspace(markierung: &str) -> (Arc<Workspace>, std::path::PathBuf) {
        static ZAHL: AtomicU32 = AtomicU32::new(0);
        let n = ZAHL.fetch_add(1, Ordering::Relaxed);
        let ordner =
            std::env::temp_dir().join(format!("re-script-{markierung}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&ordner).expect("Temp-Ordner");
        (Arc::new(Workspace::new(&ordner)), ordner)
    }

    /// Kopflose Installation: Tafel mit einem Echo-Werkzeug, darauf
    /// das Scripting-Plugin über die echte Naht.
    fn installation(markierung: &str) -> (CapabilityRegistry, Arc<Workspace>, std::path::PathBuf) {
        let (ws, ordner) = temp_workspace(markierung);
        let mut reg = CapabilityRegistry::new();
        reg.register(
            ToolSpec::simple("echo", "gibt das Eingabe-Feld zurueck"),
            |args| Ok(json!({ "eingang": args })),
        );
        let plugin = ScriptPlugin::new(reg.clone(), ws.clone());
        let mut caps = DirectDock(&mut reg);
        let mut panels = crate::plugin::EditorPanelDock::default();
        let mut host = PluginHost {
            capabilities: &mut caps,
            panels: &mut panels,
        };
        plugin
            .register(&mut host)
            .expect("Scripting-Plugin meldet sich an der Naht an");
        assert!(
            panels.specs.iter().any(|p| p.id == "script"),
            "das Skript-Panel ist angemeldet"
        );
        (reg, ws, ordner)
    }

    fn laufe(reg: &CapabilityRegistry, code: &str, budget: Option<i64>) -> Result<Value, String> {
        let mut args = json!({ "code": code });
        if let Some(b) = budget {
            args["budget"] = json!(b);
        }
        reg.call("script.run", args).map_err(|e| e.to_string())
    }

    #[test]
    fn tueren_sind_da_und_der_wirt_ruft_dieselbe_tafel() {
        let (reg, _ws, ordner) = installation("tafel");
        assert!(reg.has("script.run") && reg.has("script.run_file"));
        let bericht = laufe(
            &reg,
            "local r = editor.call('echo', { zahl = 5 })\nreturn { weiter = r.eingang.zahl }",
            None,
        )
        .unwrap();
        assert_eq!(bericht["rueckgabe"]["weiter"], json!(5));
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn rueckwaerts_auf_skript_und_agentin_ist_verboten() {
        let (reg, _ws, ordner) = installation("rueckwaerts");
        let fehler = laufe(
            &reg,
            "return editor.call('script.run', { code = 'return 1' })",
            None,
        )
        .unwrap_err();
        assert!(fehler.contains("verboten"), "{fehler}");
        let fehler = laufe(&reg, "editor.call('agent.run', { prompt = 'x' })", None).unwrap_err();
        assert!(fehler.contains("verboten"), "{fehler}");
        // Die Agentin selbst darf script.run weiterreichen (Tafel der
        // Agentin ist nicht die VM) — nur der Weg VM→script.* klemmt.
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn budget_tod_ist_ehrlich_und_schnell() {
        let (reg, _ws, ordner) = installation("budget");
        let start = std::time::Instant::now();
        let fehler = laufe(&reg, "while true do end", Some(200_000)).unwrap_err();
        assert!(fehler.contains("Schrittbudget"), "{fehler}");
        assert!(start.elapsed().as_secs() < 30, "der Haken tötet zügig");
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn datei_laeuft_relativ_und_ausfluege_wehrt_der_gueter() {
        let (reg, _ws, ordner) = installation("datei");
        std::fs::write(
            ordner.join("beguessung.lua"),
            "print('hallo')\nreturn { punkt = 42 }",
        )
        .expect("Skript geschrieben");
        let bericht = reg
            .call("script.run_file", json!({ "pfad": "beguessung.lua" }))
            .map_err(|e| e.to_string())
            .unwrap();
        assert_eq!(bericht["rueckgabe"]["punkt"], json!(42));
        assert!(bericht["protokoll"]
            .as_array()
            .unwrap()
            .contains(&json!("hallo")));
        let fehler = reg
            .call("script.run_file", json!({ "pfad": "../andres.lua" }))
            .unwrap_err()
            .to_string();
        assert!(fehler.contains("nicht erlaubt"), "{fehler}");
        let fehler = reg
            .call("script.run_file", json!({ "pfad": "/etc/passwd" }))
            .unwrap_err()
            .to_string();
        assert!(
            fehler.contains("nicht erlaubt") || fehler.contains("außerhalb"),
            "{fehler}"
        );
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn tuer_und_kernel_liefern_denselben_bericht() {
        // Paritäts-Doktrin: die Tür ist ein reicher Durchreicher, kein
        // zweiter Kern — Rückgabe und Protokoll müssen zeichengleich
        // sein, egal von welcher Seite man klopft.
        let (reg, _ws, ordner) = installation("parity");
        let code = "editor.log('spur')\nreturn { a = 1 + 1, t = 'text' }";
        let per_tuer = laufe(&reg, code, None).unwrap();

        struct NullWirt;
        impl Wirt for NullWirt {
            fn anfrage(&self, _w: &str, _a: Value) -> Result<Value, String> {
                Err("hier wird nicht gerufen".to_string())
            }
            fn protokolliere(&self, _t: &str) {}
            fn werkzeuge(&self) -> Vec<String> {
                Vec::new()
            }
        }
        let direkt = re_script::ausfuehren(Arc::new(NullWirt), code, DEFAULT_BUDGET).unwrap();
        assert_eq!(per_tuer["rueckgabe"], direkt["rueckgabe"]);
        assert_eq!(per_tuer["protokoll"], direkt["protokoll"]);
        std::fs::remove_dir_all(&ordner).ok();
    }

    #[test]
    fn kappen_der_tuer_sagen_ehrlich_ab() {
        let (reg, _ws, ordner) = installation("kappen");
        let fehler = laufe(&reg, "return 1", Some(0)).unwrap_err();
        assert!(fehler.contains("positiv"), "{fehler}");
        let fehler = reg
            .call("script.run", json!({ "budget": 10 }))
            .unwrap_err()
            .to_string();
        assert!(fehler.contains("'code' fehlt"), "{fehler}");
        std::fs::remove_dir_all(&ordner).ok();
    }
}
