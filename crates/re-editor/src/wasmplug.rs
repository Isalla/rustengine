//! Die Türen der Wasm-Sandkiste (M11 Kasten „Wasm", ADR-0007 Stufe 3):
//! `plugin.wasm.*`. Sie stehen IMMER — auch ohne Feature `wasm`
//! (Paritäts-Doktrin: dieselben Türen für Menschen und Agentinnen,
//! ehrliche Absage statt unsichtbarer Tür). Ohne das Feature enthält
//! der Editor keine Wasm-Laufzeit; mit ihm treibt die Tür den
//! Sandkasten aus `re_plugin::wasm`.
//!
//! Was die Sandkiste ist und was nicht: ein geladenes Wasm-Modul ist
//! ein Rechner, keine Stimme. Es meldet **keine** eigenen Registry-Türen
//! an (dafür hätte es ein Dock, und Docks sind genau das, was die
//! Sandkiste nicht haben darf) — die Türen hier sind die einzige
//! Stimme, und die gehört dem Gastgeber. Der Gast sieht kein Dateisystem,
//! kein Netz, keine Uhr; seine einzige Brücke nach außen ist das
//! Protokoll, das der Gastgeber mitliest.
//!
//! Der Pfad wandert durch das Workspace-Gatter [`Workspace::resolve`]
//! — dasselbe gehärtete Tor wie `plugin.load` und `script.run_file`.

use std::sync::{Arc, Mutex};

use re_agent::capability::ToolSpec;
use re_plugin::{PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION};
use serde_json::json;

use crate::workspace::Workspace;

/// Der Deskriptor der Sandkisten-Türen (In-Tree, Stufe 1).
pub fn wasm_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-wasm-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "plugin.wasm.".into(),
        summary: "Wasm-Sandkiste für Dritte: plugin.wasm.* (ADR-0007 Stufe 3)".into(),
    }
}

/// Absagetext aller featurepflichtigen Türen.
pub const NICHT_GEBAUT: &str = "Wasm-Sandkiste ist nicht gebaut: Feature 'wasm' fehlt \
                                (Editor mit --features wasm starten)";

// ── Zelle ────────────────────────────────────────────────────────────────

#[cfg(feature = "wasm")]
#[derive(Default)]
pub struct Kiste {
    kern: Option<re_plugin::wasm::WasmKern>,
    module: std::collections::BTreeMap<String, re_plugin::wasm::GeladenesWasm>,
}

/// Die Sandkasten-Zelle: mit Feature die geladenen Module (nach
/// Selbstauskunfts-Name sortiert), ohne Feature ein leeres Platzhalter-
/// Schloss — die Türen kompilieren und sagen in beiden Fällen ehrlich.
#[cfg(feature = "wasm")]
pub type WasmZelle = Arc<Mutex<Kiste>>;

#[cfg(not(feature = "wasm"))]
pub type WasmZelle = Arc<Mutex<()>>;

/// Die Zelle für einen Editor-Lebenslauf.
pub fn neue_zelle() -> WasmZelle {
    #[cfg(feature = "wasm")]
    {
        Arc::new(Mutex::new(Kiste::default()))
    }
    #[cfg(not(feature = "wasm"))]
    {
        Arc::new(Mutex::new(()))
    }
}

/// Kern holen (die Maschine setzt sich beim ersten Bedarf fest).
#[cfg(feature = "wasm")]
fn kern(kiste: &mut Kiste) -> Result<re_plugin::wasm::WasmKern, String> {
    if let Some(k) = &kiste.kern {
        return Ok(k.clone());
    }
    let neu = re_plugin::wasm::WasmKern::neu()?;
    kiste.kern = Some(neu.clone());
    Ok(neu)
}

// ── Türen ────────────────────────────────────────────────────────────────

/// Die fünf Sandkisten-Türen. Immer angemeldet; ohne Feature sagen die
/// drei Tat-Türen ehrlich ab, die zwei Sicht-Türen antworten stets.
pub fn register_wasm_tools(seam: &mut Seam, zelle: WasmZelle, workspace: Arc<Workspace>) {
    // ── Status: steht die Kiste, ist sie gebaut? ─────────────────────
    let z = Arc::clone(&zelle);
    seam.register(
        ToolSpec::simple(
            "plugin.wasm.status",
            "Sandkiste melden: gebaut (Feature wasm), Anzahl geladener Module",
        ),
        move |_| {
            let mut meldung = json!({ "gebaut": cfg!(feature = "wasm") });
            #[cfg(feature = "wasm")]
            {
                let kiste = z
                    .lock()
                    .map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
                meldung["module"] = json!(kiste.module.len());
            }
            #[cfg(not(feature = "wasm"))]
            {
                let _ = &z;
                meldung["module"] = json!(0);
            }
            Ok(meldung)
        },
    );

    // ── Meldeliste ────────────────────────────────────────────────────
    let z = Arc::clone(&zelle);
    seam.register(
        ToolSpec::simple(
            "plugin.wasm.list",
            "Die geladenen Wasm-Module mit Selbstauskunft (name, version, funktionen, quelle) melden",
        ),
        move |_| {
            #[cfg(feature = "wasm")]
            {
                let kiste = z.lock().map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
                let liste: Vec<serde_json::Value> = kiste
                    .module
                    .values()
                    .map(|m| re_plugin::wasm::info_meldung(m.info()))
                    .collect();
                Ok(json!({ "module": liste }))
            }
            #[cfg(not(feature = "wasm"))]
            {
                let _ = &z;
                Ok(json!({ "module": [], "gebaut": false }))
            }
        },
    );

    // ── Laden ─────────────────────────────────────────────────────────
    let z = Arc::clone(&zelle);
    let ws = Arc::clone(&workspace);
    seam.register(
        ToolSpec::simple(
            "plugin.wasm.load",
            "Wasm-Modul (.wasm/.wat) aus dem Workspace in die Sandkiste laden: \
             kein Dateisystem, kein Netz, Treibstoff-Budget; Selbstauskunft über __info__ \
             muss einen sauberen Namen melden (plugin.wasm.status zeigt, ob gebaut)",
        ),
        move |args| {
            let raw = args
                .get("pfad")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'pfad' fehlt")?;
            #[cfg(feature = "wasm")]
            {
                // Dasselbe gehärtete Tor wie plugin.load: kein '..', kein
                // Ausfall aus dem Workspace, ehe ein Byte gelesen wird.
                let pfad = ws.resolve(raw)?;
                let kern = {
                    let mut kiste = z.lock().map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
                    kern(&mut kiste)?
                };
                let modul = kern.laden_datei(&pfad)?;
                let meldung = re_plugin::wasm::info_meldung(modul.info());
                let name = modul.info().name.clone();
                let mut kiste = z.lock().map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
                if kiste.module.contains_key(&name) {
                    return Err(format!(
                        "Wasm-Modul '{name}' ist schon geladen — erst plugin.wasm.unload, dann neu laden"
                    ));
                }
                kiste.module.insert(name.clone(), modul);
                Ok(json!({ "geladen": name, "selbstauskunft": meldung }))
            }
            #[cfg(not(feature = "wasm"))]
            {
                let _ = (&z, raw, &ws);
                Err(NICHT_GEBAUT.to_string())
            }
        },
    );

    // ── Rufen ─────────────────────────────────────────────────────────
    let z = Arc::clone(&zelle);
    seam.register(
        ToolSpec::simple(
            "plugin.wasm.call",
            "Eine Funktion eines geladenen Wasm-Moduls anrufen: {modul, funktion, argument} \
             — Argument und Ergebnis sind JSON-Werte; das mitgelesene Protokoll des Gastes \
             kommt zurück (Treibstoff-Budget je Anruf)",
        ),
        move |args| {
            let modul = args
                .get("modul")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'modul' fehlt")?;
            let funktion = args
                .get("funktion")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'funktion' fehlt")?;
            #[cfg(feature = "wasm")]
            {
                let argument = args
                    .get("argument")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                let text = serde_json::to_string(&argument)
                    .map_err(|e| format!("Argument-JSON nicht lesbar: {e}"))?;
                let auskunft = {
                    let kiste = z.lock().map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
                    let g = kiste.module.get(modul).ok_or_else(|| {
                        format!(
                            "Wasm-Modul '{modul}' ist nicht geladen — plugin.wasm.list zeigt, was lebt"
                        )
                    })?;
                    g.ruf(funktion, text.as_bytes())?
                };
                let ergebnis: serde_json::Value = serde_json::from_str(&auskunft.ergebnis)
                    .unwrap_or_else(|_| json!({ "text": auskunft.ergebnis }));
                Ok(json!({
                    "ergebnis": ergebnis,
                    "protokoll": auskunft.protokoll,
                    "protokoll_abgeschnitten": auskunft.protokoll_abgeschnitten,
                    "verbrauch": auskunft.verbraucht,
                }))
            }
            #[cfg(not(feature = "wasm"))]
            {
                let _ = (&z, modul, funktion);
                Err(NICHT_GEBAUT.to_string())
            }
        },
    );

    // ── Entladen ──────────────────────────────────────────────────────
    let z = Arc::clone(&zelle);
    seam.register(
        ToolSpec::simple(
            "plugin.wasm.unload",
            "Ein geladenes Wasm-Modul aus der Sandkiste werfen (alles, was es war, ist dann fort)",
        ),
        move |args| {
            let modul = args
                .get("modul")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'modul' fehlt")?;
            #[cfg(feature = "wasm")]
            {
                let mut kiste = z
                    .lock()
                    .map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
                if kiste.module.remove(modul).is_none() {
                    return Err(format!(
                        "Wasm-Modul '{modul}' ist nicht geladen — plugin.wasm.list zeigt, was lebt"
                    ));
                }
                Ok(json!({ "entladen": modul }))
            }
            #[cfg(not(feature = "wasm"))]
            {
                let _ = (&z, modul);
                Err(NICHT_GEBAUT.to_string())
            }
        },
    );
}

/// Der Operators-Weg: `--wasm-plugin <pfad>` beim Start (darf absolut
/// sein — wer den Editor startet, bestimmt; dieselbe Regel wie `--plugin`).
/// Lädt durch denselben Kafig wie die Tür `plugin.wasm.load`.
#[cfg(feature = "wasm")]
pub fn lade_operator(pfad_raw: &str, zelle: &WasmZelle) -> Result<serde_json::Value, String> {
    let pfad = std::path::Path::new(pfad_raw);
    let kern = {
        let mut kiste = zelle
            .lock()
            .map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
        kern(&mut kiste)?
    };
    let modul = kern.laden_datei(pfad)?;
    let meldung = re_plugin::wasm::info_meldung(modul.info());
    let name = modul.info().name.clone();
    let mut kiste = zelle
        .lock()
        .map_err(|_| "Sandkasten-Zelle defekt".to_string())?;
    if kiste.module.contains_key(&name) {
        return Err(format!(
            "Wasm-Modul '{name}' ist schon geladen — doppeltes --wasm-plugin?"
        ));
    }
    kiste.module.insert(name, modul);
    Ok(meldung)
}

// ── Plugin ───────────────────────────────────────────────────────────────

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `plugin.wasm.*`-Türen über
/// der Sandkiste. Kein eigenes Panel — die Capability-Konsole ist die
/// Menschen-Tür zu jeder dieser Fähigkeiten.
pub struct WasmPlugin {
    desc: PluginDescriptor,
    zelle: WasmZelle,
    workspace: Arc<Workspace>,
}

impl WasmPlugin {
    pub fn new(zelle: WasmZelle, workspace: Arc<Workspace>) -> Self {
        Self {
            desc: wasm_descriptor(),
            zelle,
            workspace,
        }
    }
}

impl re_plugin::EnginePlugin for WasmPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost { capabilities, .. } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_wasm_tools(&mut seam, self.zelle.clone(), self.workspace.clone());
        Ok(())
    }
}

// ── Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::capability::CapabilityRegistry;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use crate::plugin::EditorCapabilityDock;

    /// Muster-Gast in WAT: kleinster erfüllter Vertrag mit `echo`.
    /// (Dasselbe Prüffeld wie in `re_plugin::wasm` — hier durch die
    /// echte Editor-Tür geschoben.)
    const WAT_ECHO: &str = r#"
(module
  (memory (export "memory") 1)
  (global $frei (mut i32) (i32.const 4096))
  (data (i32.const 1024) "{\"name\":\"echo-wasm\",\"version\":\"0.1\",\"funktionen\":[\"echo\"]}")
  (func (export "re_alloc") (param $n i32) (result i32)
    (local $p i32)
    (local.set $p (global.get $frei))
    (global.set $frei (i32.add (global.get $frei)
                     (i32.and (i32.add (local.get $n) (i32.const 16)) (i32.const -8))))
    (local.get $p))
  (func $packe (param $p i32) (param $l i32) (result i64)
    (i64.or (i64.shl (i64.extend_i32_u (local.get $p)) (i64.const 32))
            (i64.extend_i32_u (local.get $l))))
  (func (export "re_run") (param $np i32) (param $nl i32) (param $ap i32) (param $al i32) (result i64)
    (if (result i64)
      (i32.and (i32.eq (local.get $nl) (i32.const 8))
               (i64.eq (i64.load (local.get $np)) (i64.const 0x5f5f6f666e695f5f)))
      (then (call $packe (i32.const 1024) (i32.const 58)))
      (else
        (if (result i64)
          (i32.and (i32.eq (local.get $nl) (i32.const 4))
                   (i32.eq (i32.load (local.get $np)) (i32.const 0x6f686365)))
          (then (call $packe (local.get $ap) (local.get $al)))
          (else (i64.const 0)))))))
"#;

    /// Einziges Temp-Verzeichnis je Anruf (TMPDIR zeigt ins Projekt).
    fn temp_workspace(markierung: &str) -> (Arc<Workspace>, PathBuf) {
        static ZAHL: AtomicU32 = AtomicU32::new(0);
        let n = ZAHL.fetch_add(1, Ordering::Relaxed);
        let ordner =
            std::env::temp_dir().join(format!("re-wasm-{markierung}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&ordner).expect("Temp-Ordner");
        (Arc::new(Workspace::new(&ordner)), ordner)
    }

    /// Kopflose Installation: die fünf Türen über die echte Naht
    /// angemeldet (Tier-1-Deskriptor, In-Tree).
    fn installation(markierung: &str) -> (CapabilityRegistry, Arc<Workspace>, PathBuf) {
        let (ws, ordner) = temp_workspace(markierung);
        let mut reg = CapabilityRegistry::new();
        {
            let mut dock = EditorCapabilityDock { reg: &mut reg };
            let mut seam = Seam::new(&mut dock, wasm_descriptor());
            register_wasm_tools(&mut seam, neue_zelle(), ws.clone());
        }
        (reg, ws, ordner)
    }

    #[test]
    fn die_funf_sandkisten_tueren_stehen_immer() {
        let (reg, _ws, _ordner) = installation("anmeldung");
        for t in [
            "plugin.wasm.status",
            "plugin.wasm.list",
            "plugin.wasm.load",
            "plugin.wasm.call",
            "plugin.wasm.unload",
        ] {
            assert!(reg.has(t), "{t} fehlt");
        }
    }

    #[test]
    fn status_antwortet_in_jedem_bau() {
        let (reg, _ws, _ordner) = installation("status");
        let meldung = reg.call("plugin.wasm.status", json!({})).expect("status");
        assert_eq!(meldung["gebaut"], json!(cfg!(feature = "wasm")));
        assert_eq!(meldung["module"], json!(0));
    }

    #[cfg(not(feature = "wasm"))]
    #[test]
    fn ohne_bau_sagen_die_tat_tueren_ehrlich_ab() {
        let (reg, _ws, ordner) = installation("absage");
        std::fs::write(ordner.join("gast.wat"), WAT_ECHO).expect("schreiben");
        for (tuer, args) in [
            ("plugin.wasm.load", json!({ "pfad": "gast.wat" })),
            ("plugin.wasm.call", json!({ "modul": "x", "funktion": "y" })),
            ("plugin.wasm.unload", json!({ "modul": "x" })),
        ] {
            let fehler = reg
                .call(tuer, args)
                .expect_err("ohne Feature darf keine Tat durchgehen")
                .to_string();
            assert!(fehler.contains("Feature 'wasm' fehlt"), "{tuer}: {fehler}");
        }
        // Die Sicht-Türen lügen nicht: leere Liste, gebaut=false.
        let liste = reg.call("plugin.wasm.list", json!({})).expect("list");
        assert_eq!(liste["module"].as_array().unwrap().len(), 0);
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn das_workspace_gatter_wehrt_auch_hier_ab() {
        let (reg, _ws, _ordner) = installation("gatter");
        let flucht = reg
            .call("plugin.wasm.load", json!({ "pfad": "../gast.wasm" }))
            .expect_err("'..' muss abgewiesen werden")
            .to_string();
        assert!(flucht.contains("nicht erlaubt"), "{flucht}");
        let ausflug = reg
            .call("plugin.wasm.load", json!({ "pfad": "/etc/shadow" }))
            .expect_err("Ausflug muss abgewiesen werden")
            .to_string();
        assert!(ausflug.contains("außerhalb"), "{ausflug}");
        let blind = reg
            .call("plugin.wasm.load", json!({}))
            .expect_err("ohne Pfad keine Tat")
            .to_string();
        assert!(blind.contains("'pfad' fehlt"), "{blind}");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn gast_laeuft_durch_dieselbe_tuer_wie_die_maus() {
        let (reg, _ws, ordner) = installation("rundlauf");
        std::fs::write(ordner.join("gast.wat"), WAT_ECHO).expect("schreiben");
        let meldung = reg
            .call("plugin.wasm.load", json!({ "pfad": "gast.wat" }))
            .expect("gast muss sich laden lassen");
        assert_eq!(meldung["geladen"], json!("echo-wasm"));
        // plugin.wasm.list meldet ihn ehrlich.
        let liste = reg.call("plugin.wasm.list", json!({})).expect("list");
        assert_eq!(liste["module"].as_array().unwrap().len(), 1);
        // Anruf durch dieselbe Tür wie die Maus: echo bringt das Argument zurück.
        let ant = reg
            .call(
                "plugin.wasm.call",
                json!({ "modul": "echo-wasm", "funktion": "echo", "argument": { "zutat": "Parität" } }),
            )
            .expect("echo-Anruf");
        assert_eq!(ant["ergebnis"]["zutat"], json!("Parität"));
        assert!(ant["verbrauch"].as_u64().unwrap_or(0) > 0);
        // Doppeltes Laden beißt an der Melde-Wache.
        let zweit = reg
            .call("plugin.wasm.load", json!({ "pfad": "gast.wat" }))
            .expect_err("zweiter echo darf nicht durchgehen")
            .to_string();
        assert!(zweit.contains("schon geladen"), "{zweit}");
        // Unbekannte Funktion: ehrlicher Hinweis mit Namen.
        let fremd = reg
            .call(
                "plugin.wasm.call",
                json!({ "modul": "echo-wasm", "funktion": "nirgendwo" }),
            )
            .expect_err("unbekannte Funktion muss fehlschlagen")
            .to_string();
        assert!(fremd.contains("meldet keine Funktion"), "{fremd}");
        // Entladen — danach ist die Stille ehrlich.
        let fort = reg
            .call("plugin.wasm.unload", json!({ "modul": "echo-wasm" }))
            .expect("entladen");
        assert_eq!(fort["entladen"], json!("echo-wasm"));
        let ins_leere = reg
            .call(
                "plugin.wasm.call",
                json!({ "modul": "echo-wasm", "funktion": "echo" }),
            )
            .expect_err("nach dem Entladen ist nichts mehr")
            .to_string();
        assert!(ins_leere.contains("nicht geladen"), "{ins_leere}");
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn daten_datei_ist_kein_gast() {
        let (reg, _ws, ordner) = installation("fremd");
        std::fs::write(ordner.join("atmung.dat"), b"kein Wasm").expect("schreiben");
        let fehler = reg
            .call("plugin.wasm.load", json!({ "pfad": "atmung.dat" }))
            .expect_err("Daten-Datei ist kein Modul")
            .to_string();
        assert!(
            fehler.contains("ungültig") || fehler.contains("atmung.dat"),
            "{fehler}"
        );
    }
}
