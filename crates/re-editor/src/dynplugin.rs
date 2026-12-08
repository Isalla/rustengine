//! Die Stufe-2-Türen (ADR-0007, Entscheidung 3, Feature `dynamic`):
//! `plugin.load` und `plugin.list` für natives dynamisches Laden.
//! Ohne das Feature kompiliert dieses Modul nicht — der Editor bleibt
//! dann rein statisch und die Türen existieren nicht.
//!
//! Zwei Wege in denselben Lader:
//!
//! * die Tür `plugin.load` für Panel, Konsole und Agentin — der Pfad
//!   wird durch das Workspace-Gatter [`Workspace::resolve`] geschickt
//!   (kein `..`, kein Ausfall aus dem Workspace), dasselbe Tor, das
//!   auch `script.run_file` nimmt;
//! * der Operators Weg `--plugin <pfad>` beim Audit-Start
//!   (`--plugin X --registry-audit`), der absolute Pfade erlauben
//!   muss: wer den Editor startet, bestimmt.
//!
//! Beide rufen [`lade_datei`] — die Stufe stempelt der Loader in
//! `re_plugin::dynamic` um (kein Plugin darf sich selbst auf Stufe 1
//! heben), und eine halb angemeldete Bibliothek bleibt resident,
//! damit keine Werkzeug-Zelle je ins Nichts zeigt.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use re_agent::capability::{CapabilityRegistry, ToolSpec};
use re_plugin::{dynamic::GeladenesPlugin, PluginHost, Seam};
use serde_json::json;

use crate::plugin::{EditorCapabilityDock, SharedPanelCatalog, SharedPanelDock};
use crate::workspace::Workspace;

/// Die Bibliothekshalter: eine geladene `.so` lebt, solange ihre
/// Werkzeuge leben. Solange dieses Vektor-Hemd sie trägt, bleibt die
/// Bibliothek im Adressraum — ein `dlclose` wäre der hängende Zeiger.
pub type HalteZelle = Arc<Mutex<Vec<GeladenesPlugin>>>;
/// Die Meldeliste für `plugin.list` (Dateinamen in Ladeordnung).
pub type ListeZelle = Arc<Mutex<Vec<String>>>;

/// Die beiden Zellen für einen Editor-Lebenslauf.
pub fn neue_zellen() -> (HalteZelle, ListeZelle) {
    (
        Arc::new(Mutex::new(Vec::new())),
        Arc::new(Mutex::new(Vec::new())),
    )
}

/// Eine dynamische Bibliothek laden und am Gastgeber anmelden.
/// **Sicherheit:** wie bei jedem dlopen — nur Bibliotheken laden,
/// deren Herkunft man kennt (ADR-0007: natives Stufe-2-Laden ist ein
/// Erst-Einbieter-Werkzeug und ausdrücklich opt-in). Der Handshake
/// und die Stufen-Wache stecken in `re_plugin::dynamic::laden`.
///
/// Gelingt die Anmeldung nicht, bleibt die Bibliothek resident
/// (halbe Anmeldungen zeigen in sie) — das ist Absicht, kein Leak.
///
/// # Safety
///
/// Aufrufer müssen die Herkunft der Datei prüfen: die Tür
/// `plugin.load` schickt den Pfad durch das Workspace-Gatter,
/// `--plugin` ist die bewusste Entscheidung des Operators.
pub unsafe fn lade_datei(
    pfad: &Path,
    tafel: &CapabilityRegistry,
    panels: &SharedPanelCatalog,
    halte: &HalteZelle,
    liste: &ListeZelle,
) -> Result<String, String> {
    // Box-AG-Muster: der Klon zeigt auf dieselbe Tafel — Angemeldetes
    // gilt für Panel, Konsole und Agentin im selben Moment.
    let mut tafel = tafel.clone();
    let mut caps_dock = EditorCapabilityDock { reg: &mut tafel };
    let mut pan_dock = SharedPanelDock(panels.clone());
    let mut host = PluginHost {
        capabilities: &mut caps_dock,
        panels: &mut pan_dock,
    };
    let geld = re_plugin::dynamic::laden(pfad, &mut host).map_err(|e| e.to_string())?;
    // Halten, was lebt: bei einem kaputten Schloss die Bibliothek
    // lieber leakieren als entladen — ihre Werkzeuge wären dann
    // hängende Zeiger.
    match halte.lock() {
        Ok(mut h) => h.push(geld),
        Err(_) => std::mem::forget(geld),
    }
    let name = pfad
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("?")
        .to_string();
    if let Ok(mut l) = liste.lock() {
        l.push(name.clone());
    }
    Ok(name)
}

/// Die beiden Türen am Saum anmelden (Tier 1, In-Tree-Deskriptor).
/// Die Zellen gehören dem [`crate::EditorContext`]; so melden CLI und
/// Tür in dieselben Listen.
pub fn anmelden(
    seam: &mut Seam<'_>,
    workspace: Arc<Workspace>,
    tafel: CapabilityRegistry,
    panels: SharedPanelCatalog,
    halte: HalteZelle,
    liste: ListeZelle,
) {
    let ws = workspace;
    let liste_fuer_ladung = Arc::clone(&liste);
    seam.register(
        ToolSpec::simple(
            "plugin.load",
            "Dynamisches Erst-Einbieter-Plugin (.so/.dll) aus dem Workspace laden \
             und anmelden (ADR-0007 Stufe 2)",
        ),
        move |args| {
            let raw = args
                .get("pfad")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'pfad' fehlt")?;
            // Dasselbe gehärtete Tor wie script.run_file: kein '..',
            // kein Ausfall aus dem Workspace, ehe ein Byte gelesen wird.
            let pfad = ws.resolve(raw)?;
            // # Sicherheit: der Pfad kam durch das Workspace-Gatter;
            // die Stufe stempelt der Loader, reservierte Räume sind zu.
            let name = unsafe { lade_datei(&pfad, &tafel, &panels, &halte, &liste_fuer_ladung) }?;
            Ok(json!({ "geladen": name }))
        },
    );
    seam.register(
        ToolSpec::simple(
            "plugin.list",
            "Die dynamisch geladenen Plugins melden (Stufe 2)",
        ),
        move |_| {
            let l = liste.lock().map_err(|_| "Melde-Zelle defekt".to_string())?;
            Ok(json!({ "plugins": *l }))
        },
    );
}

/// Der Operators-Pfad (`--plugin`): Pfad ohne Workspace-Gatter, weil
/// die Startzeile des Editors die bewusste Entscheidung ist.
///
/// # Safety
///
/// Siehe [`lade_datei`] — nur Bibliotheken bekannter Herkunft laden.
pub unsafe fn lade_operator(pfad: &Path, ctx: &crate::EditorContext) -> Result<PathBuf, String> {
    let name = lade_datei(
        pfad,
        &ctx.capabilities,
        &ctx.panels,
        &ctx.plugin_halte,
        &ctx.plugin_liste,
    )?;
    tracing::info!(plugin = %name, "dynamisches Plugin geladen (--plugin)");
    Ok(pfad.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use re_plugin::{PluginDescriptor, Seam, PLUGIN_API_VERSION};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use crate::plugin::SharedPanelCatalog;

    /// Einziges Temp-Verzeichnis je Anruf (Pi-TMPDIR zeigt ins Projekt).
    fn temp_workspace(markierung: &str) -> (Arc<Workspace>, PathBuf) {
        static ZAHL: AtomicU32 = AtomicU32::new(0);
        let n = ZAHL.fetch_add(1, Ordering::Relaxed);
        let ordner =
            std::env::temp_dir().join(format!("re-dyn-{markierung}-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&ordner).expect("Temp-Ordner");
        (Arc::new(Workspace::new(&ordner)), ordner)
    }

    /// Die Beispiel-`.so` des Workspace: gebaut mit
    /// `cargo build -p re-plugin-hello`. Wenn sie fehlt, überspringen
    /// die Tests, die sie brauchen — der Lader selbst ist ohne sie
    /// prüfbar.
    fn hello_so() -> Option<PathBuf> {
        if let Ok(p) = std::env::var("RE_HELLO_SO") {
            let p = PathBuf::from(p);
            if p.exists() {
                return Some(p);
            }
        }
        let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        p.push("../../target/debug/libre_plugin_hello.so");
        p.exists().then_some(p.canonicalize().ok()?)
    }

    /// Kopflose Installation: Tafel, Workspace, Zellen — die Türen
    /// über die echte Naht angemeldet (Tier-1-Deskriptor, In-Tree).
    fn installation(markierung: &str) -> (CapabilityRegistry, Arc<Workspace>, PathBuf) {
        let (ws, ordner) = temp_workspace(markierung);
        let mut reg = CapabilityRegistry::new();
        let tafel = reg.clone();
        let panels: SharedPanelCatalog = Arc::new(Mutex::new(Vec::new()));
        let (halte, liste) = neue_zellen();
        {
            let mut dock = EditorCapabilityDock { reg: &mut reg };
            let desc = PluginDescriptor {
                id: "re-dynplugin".into(),
                major: 1,
                min_api: PLUGIN_API_VERSION,
                tool_prefix: "plugin.".into(),
                summary: "test".into(),
            };
            let mut seam = Seam::new(&mut dock, desc);
            anmelden(&mut seam, ws.clone(), tafel, panels, halte, liste);
        }
        (reg, ws, ordner)
    }

    #[test]
    fn die_stufe2_tueren_sind_angemeldet() {
        let (reg, _ws, _ordner) = installation("anmeldung");
        assert!(reg.has("plugin.load"), "plugin.load fehlt");
        assert!(reg.has("plugin.list"), "plugin.list fehlt");
        let meldung = reg.call("plugin.list", json!({})).expect("Liste");
        assert_eq!(meldung["plugins"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn das_workspace_gatter_wehrt_ab() {
        let (reg, _ws, _ordner) = installation("gatter");
        let flucht = reg
            .call("plugin.load", json!({ "pfad": "../schluessel.so" }))
            .expect_err("'..' muss abgewiesen werden")
            .to_string();
        assert!(flucht.contains("nicht erlaubt"), "{flucht}");
        let ausflug = reg
            .call("plugin.load", json!({ "pfad": "/etc/shadow" }))
            .expect_err("Ausflug muss abgewiesen werden")
            .to_string();
        assert!(ausflug.contains("außerhalb"), "{ausflug}");
        let blind = reg
            .call("plugin.load", json!({}))
            .expect_err("ohne Pfad keine Tat")
            .to_string();
        assert!(blind.contains("'pfad' fehlt"), "{blind}");
    }

    #[test]
    fn eine_fremde_bibliothek_wird_ehrlich_abgewiesen() {
        // Der Test kopiert keine echte Bibliothek — er nimmt eine
        // artfremde Datei IM Workspace, die Anmeldung muss am dlopen
        // oder am Handshake-Symbol scheitern, nie still.
        let (reg, _ws, ordner) = installation("fremd");
        std::fs::write(ordner.join("atmung.dat"), b"keine Bibliothek").expect("schreiben");
        let fehler = reg
            .call("plugin.load", json!({ "pfad": "atmung.dat" }))
            .expect_err("Daten-Datei ist kein Plugin")
            .to_string();
        // Either dlopen says so, or the handshake symbol is missing.
        let text = fehler.to_lowercase();
        assert!(
            text.contains("re_plugin_api_version") || text.contains("atmung.dat"),
            "unehrliche Meldung: {fehler}"
        );
    }

    #[test]
    fn hello_laeuft_durch_dieselbe_tuer_wie_die_maus() {
        let Some(so) = hello_so() else {
            eprintln!("SKIP: erst `cargo build -p re-plugin-hello` laufen lassen");
            return;
        };
        let (reg, _ws, ordner) = installation("hello");
        std::fs::copy(&so, ordner.join("libhello_dyn.so")).expect("Beispiel-Plugin kopieren");
        let meldung = reg
            .call("plugin.load", json!({ "pfad": "libhello_dyn.so" }))
            .expect("Stufe-2-Plugin muss sich laden lassen");
        assert_eq!(meldung["geladen"], json!("libhello_dyn.so"));
        // Das Werkzeug des Plugins lebt auf derselben Tafel.
        assert!(reg.has("hello.punch"), "hello.punch fehlt");
        let faust = reg
            .call("hello.punch", json!({ "grund": "Parität" }))
            .expect("Punch durch dieselbe Tür");
        assert_eq!(faust["faust"], json!("gepuncht"));
        assert_eq!(faust["grund"], json!("Parität"));
        // plugin.list meldet ehrlich.
        let liste = reg.call("plugin.list", json!({})).expect("Liste");
        assert_eq!(liste["plugins"].as_array().unwrap().len(), 1);
        // Doppeltes Laden: die Duplikat-Wache der Naht beißt.
        let zweit = reg
            .call("plugin.load", json!({ "pfad": "libhello_dyn.so" }))
            .expect_err("zweites hello darf nicht durchgehen")
            .to_string();
        assert!(zweit.contains("schon angemeldet"), "{zweit}");
    }
}
