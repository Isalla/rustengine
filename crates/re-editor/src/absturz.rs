//! Absturz-Spur (Werkbank): ein Sturz, der Spuren hinterlässt.
//!
//! Die Idee ist uralt und ehrlich: Was der Prozess im letzten Augenblick
//! tat, weiß nur der Prozess selbst. Dieses Modul hält darum eine
//! rollende Krümel-Spur (wie der Profiler einen rollenden Frame-Ring
//! hält) und setzt auf Wunsch einen Panic-Haken, der im Absturzfall
//! einen lesbaren Bericht schreibt: Meldung, Ort, Rückverfolgung und
//! die letzten Spuren — älteste zuerst.
//!
//! Doppelte Adressierbarkeit (ADR-0007): Spur und Bericht leben hinter
//! den `absturz.`-Türen wie alles andere; Panel, Konsole und
//! Hauptschleife rufen dieselben Türen.
//!
//! Alles ist opt-in: Ohne `absturz.haken` passiert nichts — kein
//! Haken, keine Datei. Die Simulation `absturz.fall` übt denselben Weg
//! ohne echten Sturz, damit die Spur auch grün bewiesen werden kann,
//! wo kein Sturz fallen darf.
//!
//! Der Kern ist CPU-Referenz (Paritäts-Doktrin): feste Ringordnung,
//! Zähler ohne Uhr — die Spur selbst ist bytegleich auf ARM und x86.
//! Nur der Berichtskopf trägt eine Zeit, und die Rückverfolgung ist
//! von Maschine zu Maschine verschieden.
//!
//! Was fehlt, steht ehrlich in docs/crash.md: Minidumps (fremde
//! Crate-Schuld, wartet auf Freigabe) und echte Signal-Abfänge
//! (SIGSEGV abzufangen wäre `unsafe`-Land).

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_plugin::{EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION};
use serde_json::{json, Value};

/// Kapazitaet der Spuren-Ringe (~eine Sekunde bei 60 fps; laenger wird
/// ein Bericht ohnehin unleslich).
pub const SPUR_KAP: usize = 64;

/// Eine einzelne Spur: Nummer (fortlaufend) und Notiz.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Brocken {
    pub nr: u64,
    pub notiz: String,
}

/// Die rollende Spur plus Haken-Zustand.
#[derive(Default)]
pub struct Spur {
    rutsch: VecDeque<Brocken>,
    naechste_nr: u64,
    /// Der Ordner, in den der Haken seinen Bericht schreibt
    /// (`None` = Haken nicht gesetzt).
    haken_ordner: Option<PathBuf>,
}

impl Spur {
    /// Einen Brocken anhaengen; der Ring verdraengt den aeltesten.
    pub fn notiere(&mut self, notiz: &str) -> u64 {
        if self.rutsch.len() == SPUR_KAP {
            self.rutsch.pop_front();
        }
        self.naechste_nr += 1;
        self.rutsch.push_back(Brocken {
            nr: self.naechste_nr,
            notiz: notiz.to_string(),
        });
        self.naechste_nr
    }

    /// Die Brocken in Zeitfolge (aeltestes zuerst).
    pub fn brocken(&self) -> &VecDeque<Brocken> {
        &self.rutsch
    }

    /// Zahl der Brocken im Ring.
    pub fn anzahl(&self) -> usize {
        self.rutsch.len()
    }

    /// Alles vergessen (kein Undo — reine Laufzeit-Telemetrie).
    pub fn vergess(&mut self) {
        self.rutsch.clear();
        self.naechste_nr = 0;
    }

    /// Ob der Panic-Haken gesetzt ist.
    pub fn haken_sitzt(&self) -> bool {
        self.haken_ordner.is_some()
    }

    /// Der Bericht: Kopf, Meldung, Ort, Spuren, Rueckverfolgung.
    /// Bis auf Rueckverfolgung und Stempel ist der Text deterministisch.
    pub fn bericht(
        &self,
        meldung: &str,
        ort: &str,
        rueckverfolgung: &str,
        stempel: Option<&str>,
    ) -> String {
        let mut text = String::from("RE1 Absturz-Bericht\n");
        if let Some(stempel) = stempel {
            text.push_str(&format!("Zeit: {stempel}\n"));
        }
        text.push_str(&format!("Meldung: {meldung}\nOrt: {ort}\n"));
        text.push_str("Letzte Spuren (aelteste zuerst):\n");
        if self.rutsch.is_empty() {
            text.push_str("  (leer)\n");
        } else {
            for b in &self.rutsch {
                text.push_str(&format!("  #{} {}\n", b.nr, b.notiz));
            }
        }
        text.push_str("Rueckverfolgung:\n");
        if rueckverfolgung.trim().is_empty() {
            text.push_str("  (keine)\n");
        } else {
            for zeile in rueckverfolgung.trim_end().lines() {
                text.push_str(&format!("  {zeile}\n"));
            }
        }
        text
    }
}

/// Shared-Handle fuer Hauptschleife, Tueren und Haken.
pub type SharedSpur = Arc<Mutex<Spur>>;

fn lock_spur(s: &SharedSpur) -> Result<MutexGuard<'_, Spur>, String> {
    s.lock().map_err(|_| "Spur-Sperre vergiftet".to_string())
}

/// Der Bericht als Datei in den Haken-Ordner (Crash-Pfad: eigener
/// Zeitstempel). Gibt den Pfad zurueck, den er schrieb.
fn bericht_schreiben(spur: &SharedSpur, meldung: &str, ort: &str) -> Result<PathBuf, String> {
    let rueckverfolgung = std::backtrace::Backtrace::force_capture().to_string();
    let stempel = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (text, ordner) = {
        let sp = lock_spur(spur)?;
        let ordner = sp
            .haken_ordner
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        (
            sp.bericht(meldung, ort, &rueckverfolgung, Some(&stempel.to_string())),
            ordner,
        )
    };
    std::fs::create_dir_all(&ordner).map_err(|e| format!("Ordner: {e}"))?;
    let pfad = ordner.join(format!("absturz-{stempel}-{}.txt", std::process::id()));
    std::fs::write(&pfad, &text).map_err(|e| format!("Schreiben: {e}"))?;
    Ok(pfad)
}

/// Der Panic-Haken schreibt bei einem echten Sturz den Bericht und
/// ruft danach den bisherigen Haken.
fn haken_setzen(spur: &SharedSpur, ordner: PathBuf) -> Result<(), String> {
    {
        let mut sp = lock_spur(spur)?;
        sp.haken_ordner = Some(ordner);
    }
    let s = spur.clone();
    let vorher = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let meldung = panic_meldung(info.payload());
        let ort = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "(unbekannt)".to_string());
        match bericht_schreiben(&s, &meldung, &ort) {
            Ok(pfad) => eprintln!("Absturz-Bericht: {}", pfad.display()),
            Err(grund) => eprintln!("Absturz-Bericht nicht geschrieben: {grund}"),
        }
        vorher(info);
    }));
    Ok(())
}

/// Den Panic-Haken wieder abnehmen: Der zuvor geltende Haken lag bei
/// der Haken-Kette nicht vorratig — zurueck bleibt die Standardausgabe
/// (take-hook-Reset). Fuer die Engine gilt: Der Haken ist fuer den
/// Abschied gesetzt, nicht fuer den Wechsel.
fn haken_loesen(spur: &SharedSpur) -> Result<(), String> {
    let sitzt = lock_spur(spur)?.haken_sitzt();
    {
        let mut sp = lock_spur(spur)?;
        sp.haken_ordner = None;
    }
    if sitzt {
        let _alt = std::panic::take_hook();
    }
    Ok(())
}

/// Die Panic-Meldung als Text (Payload-Faelle wie im Standard-Haken).
fn panic_meldung(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "(ohne Meldung)".to_string()
    }
}

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn absturz_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-absturz-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "absturz.".into(),
        summary: "Absturz-Spur: rollende Letzte-Rahmen-Spur und ein \
                  Panic-Haken, der einen lesbaren Bericht schreibt"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `absturz.`-Werkzeuge.
pub struct AbsturzPlugin {
    desc: PluginDescriptor,
    spur: SharedSpur,
}

impl AbsturzPlugin {
    pub fn new(spur: SharedSpur) -> Self {
        Self {
            desc: absturz_descriptor(),
            spur,
        }
    }
}

impl EnginePlugin for AbsturzPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_absturz_tools(&mut seam, self.spur.clone());
        Ok(())
    }
}

/// Haengt die Absturz-Werkzeuge an die Naht.
pub fn register_absturz_tools(seam: &mut Seam, spur: SharedSpur) {
    {
        let s = spur.clone();
        seam.register(
            ToolSpec::new(
                "absturz.notiz",
                "Eine Spur anhaengen: 'notiz' (1..=120 Zeichen) — der Ring haelt 64",
                json!({ "typ": "object", "felder": { "notiz": { "typ": "string" } } }),
            ),
            move |args| {
                let notiz = args
                    .get("notiz")
                    .and_then(|v| v.as_str())
                    .filter(|t| !t.is_empty() && t.chars().count() <= 120)
                    .ok_or_else(|| "Parameter 'notiz' fehlt (1..=120 Zeichen)".to_string())?;
                let mut sp = lock_spur(&s)?;
                let nr = sp.notiere(notiz);
                Ok(json!({ "nr": nr, "spuren": sp.anzahl() }))
            },
        );
    }
    {
        let s = spur.clone();
        seam.register(
            ToolSpec::simple("absturz.spur", "Die letzten Spuren (aeltestes zuerst)"),
            move |_| {
                let sp = lock_spur(&s)?;
                let brocken: Vec<Value> = sp
                    .brocken()
                    .iter()
                    .map(|b| json!({ "nr": b.nr, "notiz": b.notiz }))
                    .collect();
                Ok(json!({
                    "kapazitaet": SPUR_KAP,
                    "spuren": brocken,
                    "haken": sp.haken_sitzt(),
                }))
            },
        );
    }
    {
        let s = spur.clone();
        seam.register(
            ToolSpec::simple("absturz.vergess", "Spur leeren (Laufzeit — kein Undo)"),
            move |_| {
                lock_spur(&s)?.vergess();
                Ok(json!({ "vergessen": true }))
            },
        );
    }
    {
        let s = spur.clone();
        seam.register(
            ToolSpec::new(
                "absturz.haken",
                "Panic-Haken setzen ('ordner') oder abnehmen ('aus': true) — im Sturz \
                 schreibt er absturz-<zeit>-<pid>.txt in den Ordner",
                json!({ "typ": "object", "felder": {
                    "ordner": { "typ": "string" },
                    "aus": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                if args.get("aus").and_then(|v| v.as_bool()).unwrap_or(false) {
                    haken_loesen(&s)?;
                    return Ok(json!({ "installiert": false }));
                }
                let ordner = args
                    .get("ordner")
                    .and_then(|v| v.as_str())
                    .filter(|t| !t.is_empty())
                    .map(PathBuf::from)
                    .ok_or_else(|| "Parameter 'ordner' fehlt (oder 'aus': true)".to_string())?;
                haken_setzen(&s, ordner.clone())?;
                Ok(json!({ "installiert": true, "ordner": ordner.display().to_string() }))
            },
        );
    }
    {
        let s = spur.clone();
        seam.register(
            ToolSpec::new(
                "absturz.fall",
                "Einen Sturz ueben: Bericht aus Meldung und Spur bauen — eine Datei \
                 schreibt er nur, wenn der Haken sitzt",
                json!({ "typ": "object", "felder": { "meldung": { "typ": "string" } } }),
            ),
            move |args| {
                let meldung = args
                    .get("meldung")
                    .and_then(|v| v.as_str())
                    .filter(|t| !t.is_empty() && t.chars().count() <= 200)
                    .ok_or_else(|| "Parameter 'meldung' fehlt (1..=200 Zeichen)".to_string())?;
                let rueckverfolgung = std::backtrace::Backtrace::force_capture().to_string();
                let (text, pfad) = {
                    let sp = lock_spur(&s)?;
                    let text = sp.bericht(
                        meldung,
                        "geuebt (absturz.fall)",
                        &rueckverfolgung,
                        Some("geuebt"),
                    );
                    let pfad = match &sp.haken_ordner {
                        Some(ordner) => {
                            let stempel = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            std::fs::create_dir_all(ordner)
                                .map_err(|e| format!("Ordner: {e}"))?;
                            let pfad = ordner
                                .join(format!("geuebt-{stempel}-{}.txt", std::process::id()));
                            std::fs::write(&pfad, &text)
                                .map_err(|e| format!("Schreiben: {e}"))?;
                            Some(pfad)
                        }
                        None => None,
                    };
                    (text, pfad)
                };
                Ok(match pfad {
                    Some(p) => json!({ "bericht": text, "pfad": p.display().to_string() }),
                    None => json!({ "bericht": text }),
                })
            },
        );
    }
}

// ── Tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    fn ordner(fuer: &str) -> PathBuf {
        let o = std::env::temp_dir().join(format!("re-absturz-{fuer}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&o);
        std::fs::create_dir_all(&o).unwrap();
        o
    }

    #[test]
    fn abstuertz_werkzeuge_sind_da_und_das_audit_gruen_bleibt() {
        let ctx = ctx();
        for name in [
            "absturz.notiz",
            "absturz.spur",
            "absturz.vergess",
            "absturz.haken",
            "absturz.fall",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    #[test]
    fn spur_notiert_in_folge_und_verdraengt_den_aeltesten() {
        let ctx = ctx();
        ctx.call("absturz.vergess", json!({})).unwrap();
        for i in 0..(SPUR_KAP + 10) {
            let r = ctx
                .call("absturz.notiz", json!({ "notiz": format!("spur-{i}") }))
                .unwrap();
            assert_eq!(r["nr"], json!((i + 1) as u64));
        }
        let g = ctx.call("absturz.spur", json!({})).unwrap();
        let spuren = g["spuren"].as_array().unwrap();
        assert_eq!(spuren.len(), SPUR_KAP, "Ring voll");
        assert_eq!(g["kapazitaet"], json!(SPUR_KAP as u64));
        // Aeltestes zuerst: die zehn aeltesten sind verdraengt.
        assert_eq!(spuren[0]["notiz"], json!("spur-10"));
        assert_eq!(spuren[SPUR_KAP - 1]["notiz"], json!("spur-73"));
        ctx.call("absturz.vergess", json!({})).unwrap();
        assert!(ctx.call("absturz.spur", json!({})).unwrap()["spuren"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn der_geuebte_fall_traegt_meldung_spuren_und_rueckverfolgung() {
        let ctx = ctx();
        ctx.call("absturz.vergess", json!({})).unwrap();
        ctx.call("absturz.notiz", json!({ "notiz": "ebnet die duene" }))
            .unwrap();
        ctx.call("absturz.notiz", json!({ "notiz": "setzt den turm" }))
            .unwrap();
        let f = ctx
            .call("absturz.fall", json!({ "meldung": "turm zu hoch" }))
            .unwrap();
        let text = f["bericht"].as_str().unwrap();
        assert!(text.contains("RE1 Absturz-Bericht"), "{text}");
        assert!(text.contains("Meldung: turm zu hoch"), "{text}");
        assert!(text.contains("#1 ebnet die duene"), "{text}");
        assert!(text.contains("#2 setzt den turm"), "{text}");
        assert!(text.contains("Rueckverfolgung:"), "{text}");
        assert!(text.contains("geuebt (absturz.fall)"), "{text}");
        // Ohne gesetzten Haken wird keine Datei geschrieben.
        assert!(f.get("pfad").is_none(), "{f}");
    }

    #[test]
    fn validierung_meckt_ehrlich_und_der_haken_schweigt_default() {
        let ctx = ctx();
        assert!(ctx.call("absturz.notiz", json!({})).is_err());
        assert!(ctx.call("absturz.notiz", json!({ "notiz": "" })).is_err());
        let langer = "x".repeat(121);
        assert!(ctx
            .call("absturz.notiz", json!({ "notiz": &langer }))
            .is_err());
        assert!(ctx.call("absturz.fall", json!({})).is_err());
        assert!(ctx.call("absturz.haken", json!({})).is_err());
        // Ein frischer Kontext sitzt ohne Haken: keine Datei ohne Ruf.
        let g = ctx.call("absturz.spur", json!({})).unwrap();
        assert_eq!(g["haken"], json!(false));
    }

    #[test]
    fn absturz_schreibt_niemals_historie() {
        let ctx = ctx();
        let vor = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        ctx.call("absturz.notiz", json!({ "notiz": "t" })).unwrap();
        ctx.call("absturz.fall", json!({ "meldung": "m" })).unwrap();
        ctx.call("absturz.vergess", json!({})).unwrap();
        let nach = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(vor, nach, "Laufzeit-Spur ist kein Dokument");
    }

    // Der Haken ist processweit — darum setzt nur dieser eine Test ihn.
    #[test]
    fn der_haken_faengt_wirkliche_panics_und_schreibt_den_bericht() {
        let ctx = ctx();
        let o = ordner("haken");
        ctx.call("absturz.vergess", json!({})).unwrap();
        ctx.call("absturz.notiz", json!({ "notiz": "baut die kanzel" }))
            .unwrap();
        ctx.call("absturz.haken", json!({ "ordner": o.display().to_string() }))
            .unwrap();

        // Ein echter Sturz im eigenen Thread. Mehrere Versuche, weil
        // ein anderer Test den globalen Haken im selben Fenster
        // tauschen koennte — einer muss durchkommen.
        let mut gefunden = None;
        for versuch in 0..5 {
            let markierung = format!("falscher-vogel-{versuch}");
            let faden = std::thread::spawn(move || {
                panic!("{markierung}");
            });
            let _ = faden.join();
            for eintrag in std::fs::read_dir(&o).unwrap() {
                let pfad = eintrag.unwrap().path();
                let text = std::fs::read_to_string(&pfad).unwrap_or_default();
                if text.contains("falscher-vogel") {
                    gefunden = Some((pfad, text));
                    break;
                }
            }
            if gefunden.is_some() {
                break;
            }
        }
        let (pfad, text) = gefunden.expect("der Haken musste einen Bericht schreiben");
        assert!(pfad
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("absturz-"));
        assert!(text.contains("Meldung: falscher-vogel"), "{text}");
        assert!(text.contains("#1 baut die kanzel"), "{text}");
        assert!(text.contains("Rueckverfolgung:"), "{text}");

        // Der geuebte Fall schreibt jetzt ebenfalls in den Ordner.
        let f = ctx
            .call("absturz.fall", json!({ "meldung": "uebung mit haken" }))
            .unwrap();
        assert!(f.get("pfad").is_some(), "{f}");

        // Abnehmen: danach bleibt die Spur, aber die Uebung schreibt
        // nicht mehr.
        ctx.call("absturz.haken", json!({ "aus": true })).unwrap();
        let f = ctx
            .call("absturz.fall", json!({ "meldung": "nach dem loesen" }))
            .unwrap();
        assert!(f.get("pfad").is_none(), "{f}");
        let _ = std::fs::remove_dir_all(&o);
    }
}
