//! M28 Kiste 7 — der Beweis: was die Maus zeigt, baut die Agentin
//! Tür für Tür nach.
//!
//! Die Demo-Tour wohnt seit Kiste 2 als *bewiesene* Welt im Kern
//! ([`crate::hafen`]) — aber ein Kern, den die Registry nicht kennt,
//! ist für eine Agentin nicht da. Diese Stufe hängt drei Türen an die
//! Naht, die zusammen die ganze Tour über die Registry adressierbar
//! machen — ohne Maus, ohne direkten Feldgriff:
//!
//! * `tour.bauen` — der Hafen aus einem Samen: Grund, Bemalung und
//!   stille Beckentiefe, gemalt vom Kiste-2-Kern; der Bericht trägt
//!   die drei Stempel, damit jeder Nachbau gegen ihn prüfen kann;
//! * `tour.blatt` — die Tour exportiert sich selbst: der gebaute
//!   Hafen (Samen, Maße, Stempel) und die aktive Folge wandern als
//!   `tour.hafen` und `tour.folge` ins Projekt-Blatt, das Projekt
//!   wird dirty — ein `project.save` legt alles als `.wbproj` in den
//!   Workspace;
//! * `tour.reise` — der Beweis rückwärts: aus dem Blatt allein baut
//!   die Tür die Welt nach (gleicher Kern, gleiche Stempel oder
//!   ehrliche Absage) und legt die Folge ins aktive Dokument.
//!
//! Determinismus-Doktrin: jede Tür ist reine Kernel-Arithmetik aus
//! ihren Argumenten und dem Blatt — gleicher Same, gleiches Blatt,
//! bitgleicher Nachbau auf jeder Maschine.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::hafen::{self, Hafen};
use crate::project::SharedProjectDoc;
use crate::seq::SharedSeqDoc;

/// Blatt-Schlüssel des Hafens (`project.cfg.*`).
pub const SCHLUESSEL_HAFEN: &str = "tour.hafen";
/// Blatt-Schlüssel der Tour-Folge.
pub const SCHLUESSEL_FOLGE: &str = "tour.folge";

/// Der gemerkte Hafen des letzten `tour.bauen` — das Blatt weiß
/// sonst nicht, was die Agentin gerade gebaut hat.
type SharedTour = Arc<Mutex<Option<Value>>>;

/// Der Hafen als Blatt-Wert: Maße und die drei Stempel des Kiste-2-
/// Kerns (Grund, Bemalung, stille Beckentiefe).
fn hafen_wert(hafen: &Hafen) -> Result<Value, String> {
    let grund = hafen.grund_feld();
    let belag = hafen::bemalung(hafen, &grund);
    let karte = hafen::wasser(hafen, &grund, 0, None)?;
    Ok(json!({
        "samen": hafen.samen,
        "kanten": hafen.kanten,
        "masche": hafen.masche,
        "stempel_grund": hafen::stempel_feld(&grund),
        "stempel_belag": hafen::stempel_belag(&belag),
        "stempel_tiefe": hafen::stempel_feld(&karte.tiefe),
    }))
}

fn lock_opt<'a, T>(zelle: &'a Mutex<T>, name: &str) -> Result<MutexGuard<'a, T>, String> {
    zelle.lock().map_err(|_| format!("{name}-Sperre vergiftet"))
}

/// `tour.bauen`: Same (Pflicht), `kanten` (Zweierpotenz 8..=64,
/// Vorgabe 32), `masche` (1..=50 m, Vorgabe 2).
fn bauen(zustand: &SharedTour, args: &Value) -> Result<Value, String> {
    let samen = args
        .get("samen")
        .and_then(|v| v.as_u64())
        .ok_or("'samen' fehlt — ohne Same kein Hafen")?;
    let hafen = Hafen {
        samen,
        kanten: match args.get("kanten") {
            Some(v) => v
                .as_u64()
                .map(|z| z as usize)
                .ok_or("'kanten' erwartet eine ganze Zahl")?,
            None => 32,
        },
        masche: match args.get("masche") {
            Some(v) => v.as_f64().ok_or("'masche' erwartet eine Zahl")?,
            None => 2.0,
        },
    };
    hafen.pruefe()?;
    let wert = hafen_wert(&hafen)?;
    *lock_opt(zustand, "tour")? = Some(wert.clone());
    let mut bericht = wert;
    if let Some(obj) = bericht.as_object_mut() {
        obj.insert("zellen".to_string(), json!(hafen.kanten * hafen.kanten));
    }
    Ok(bericht)
}

/// `tour.blatt`: der gemerkte Hafen und die aktive Folge ins
/// Projekt-Blatt — der Export der Tour in das `.wbproj`.
fn blatt(
    zustand: &SharedTour,
    seq: &SharedSeqDoc,
    projekt: &SharedProjectDoc,
) -> Result<Value, String> {
    let wert = lock_opt(zustand, "tour")?
        .clone()
        .ok_or("kein Hafen gebaut — erst tour.bauen")?;
    let folge = {
        let doc = lock_opt(seq, "seq")?;
        serde_json::to_value(&*doc).map_err(|e| e.to_string())?
    };
    let spuren = {
        let doc = lock_opt(seq, "seq")?;
        doc.tracks.len()
    };
    {
        let mut d = lock_opt(projekt, "projekt")?;
        let p = d
            .project
            .as_mut()
            .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
        p.einstellungen.insert(SCHLUESSEL_HAFEN.to_string(), wert);
        p.einstellungen.insert(SCHLUESSEL_FOLGE.to_string(), folge);
        d.dirty = true;
    }
    Ok(json!({
        "felder": [SCHLUESSEL_HAFEN, SCHLUESSEL_FOLGE],
        "spuren": spuren,
    }))
}

/// `tour.reise`: das Blatt allein genügt — Hafen nachbauen, Stempel
/// gegen das Blatt prüfen, die Folge ins aktive Dokument legen.
fn reise(seq: &SharedSeqDoc, projekt: &SharedProjectDoc) -> Result<Value, String> {
    let (blatt_hafen, folge) = {
        let d = lock_opt(projekt, "projekt")?;
        let p = d
            .project
            .as_ref()
            .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
        let h = p
            .einstellungen
            .get(SCHLUESSEL_HAFEN)
            .cloned()
            .ok_or_else(|| {
                format!("kein Blatt-Feld '{SCHLUESSEL_HAFEN}' — kein Hafen exportiert")
            })?;
        let f = p
            .einstellungen
            .get(SCHLUESSEL_FOLGE)
            .cloned()
            .ok_or_else(|| {
                format!("kein Blatt-Feld '{SCHLUESSEL_FOLGE}' — keine Folge exportiert")
            })?;
        (h, f)
    };
    let hafen = Hafen {
        samen: blatt_hafen
            .get("samen")
            .and_then(|v| v.as_u64())
            .ok_or("Blatt-Hafen ohne 'samen'")?,
        kanten: blatt_hafen
            .get("kanten")
            .and_then(|v| v.as_u64())
            .map(|z| z as usize)
            .ok_or("Blatt-Hafen ohne 'kanten'")?,
        masche: blatt_hafen
            .get("masche")
            .and_then(|v| v.as_f64())
            .ok_or("Blatt-Hafen ohne 'masche'")?,
    };
    let nachbau = hafen_wert(&hafen)?;
    let stempel = |f: &str| -> Result<(u64, u64), String> {
        let alt = blatt_hafen
            .get(f)
            .and_then(|v| v.as_u64())
            .ok_or_else(|| format!("Blatt-Hafen ohne '{f}'"))?;
        let neu = nachbau
            .get(f)
            .and_then(|v| v.as_u64())
            .ok_or("Nachbau ohne Stempel (interner Fehler)")?;
        Ok((alt, neu))
    };
    let (alt_g, neu_g) = stempel("stempel_grund")?;
    let (alt_b, neu_b) = stempel("stempel_belag")?;
    let (alt_t, neu_t) = stempel("stempel_tiefe")?;
    let treffer = alt_g == neu_g && alt_b == neu_b && alt_t == neu_t;
    if !treffer {
        return Err(format!(
            "Nachbau untreu: Grund {alt_g} != {neu_g}, Belag {alt_b} != {neu_b}, Tiefe {alt_t} != {neu_t}"
        ));
    }
    let doc: crate::seq::SeqDoc =
        serde_json::from_value(folge).map_err(|e| format!("Blatt-Folge unlesbar: {e}"))?;
    let spuren = doc.tracks.len();
    *lock_opt(seq, "seq")? = doc;
    Ok(json!({
        "treffer": true,
        "samen": hafen.samen,
        "stempel_grund": neu_g,
        "spuren": spuren,
    }))
}

/// Der Deskriptor der Tour-Stufe: alle Türen unter `tour.`.
pub fn tour_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-tour".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "tour.".into(),
        summary: "Die Demo-Tour über die Registry: tour.bauen stellt den Hafen \
                  aus einem Samen (Kiste-2-Kern), tour.blatt exportiert Hafen und \
                  Folge ins Projekt-Blatt, tour.reise baut die ganze Tour allein \
                  aus dem Blatt nach — ohne Maus, bitgleich auf jeder Maschine"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `tour.*`-Türen.
pub struct TourPlugin {
    desc: PluginDescriptor,
    seq: SharedSeqDoc,
    projekt: SharedProjectDoc,
    zustand: SharedTour,
}

impl TourPlugin {
    pub fn new(seq: SharedSeqDoc, projekt: SharedProjectDoc) -> Self {
        Self {
            desc: tour_descriptor(),
            seq,
            projekt,
            zustand: Arc::new(Mutex::new(None)),
        }
    }
}

impl EnginePlugin for TourPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());

        {
            let z = self.zustand.clone();
            seam.register(
                ToolSpec::new(
                    "tour.bauen",
                    "Den Hafen der Demo-Tour aus einem Samen bauen (M28 Kiste 7): 'samen' (Pflicht), 'kanten' (Zweierpotenz 8..=64, Vorgabe 32), 'masche' (1..=50 m, Vorgabe 2) — Grund, Bemalung und stille Beckentiefe vom Kiste-2-Kern; der Bericht trägt die drei Stempel, gleicher Same malt bitgleich",
                    json!({ "typ": "object", "felder": {
                        "samen": { "typ": "integer" },
                        "kanten": { "typ": "number" },
                        "masche": { "typ": "number" }
                    } }),
                ),
                move |args| bauen(&z, &args),
            );
        }
        {
            let (z, s, p) = (self.zustand.clone(), self.seq.clone(), self.projekt.clone());
            seam.register(
                ToolSpec::simple(
                    "tour.blatt",
                    "Die Tour exportiert sich ins Projekt-Blatt (M28 Kiste 7): der gebaute Hafen (Maße und Stempel) und die aktive Folge wandern als 'tour.hafen' und 'tour.folge' in die Einstellungen — das Projekt wird dirty, project.save legt alles als .wbproj in den Workspace",
                ),
                move |_| blatt(&z, &s, &p),
            );
        }
        {
            let (s, p) = (self.seq.clone(), self.projekt.clone());
            seam.register(
                ToolSpec::simple(
                    "tour.reise",
                    "Die ganze Tour allein aus dem Blatt nachbauen (M28 Kiste 7): Hafen aus 'tour.hafen' neu malen und die drei Stempel gegen das Blatt nageln, die Folge aus 'tour.folge' ins aktive Dokument legen — untreue Stempel scheitern ehrlich, treue melden 'treffer'",
                ),
                move |_| reise(&s, &p),
            );
        }
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;
    use std::sync::Arc;

    /// Die Tour-Folge: ein Rundflug über dem Becken, zwei Kapitel.
    const TOUR_TEXT: &str = "spur blick camera\n\
        key blick 0.0 pos -6 3 8 yaw 0.7 pitch -0.12\n\
        key blick 3.0 pos 0 2.5 5 yaw 0.1 pitch -0.08\n\
        key blick 6.0 pos 5 3 6 yaw -0.6 pitch -0.1\n\
        spur kapitel signal\n\
        key kapitel 2.0 sende kai\n\
        key kapitel 5.0 sende kessel\n";

    fn welt(name: &str) -> (EditorContext, std::path::PathBuf) {
        let ordner = std::env::temp_dir().join(format!("re-tour-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        (ctx, ordner)
    }

    /// Kleiner FNV-1a über Bytes — für den Fingerabdruck der Datei.
    fn fnv(band: &[u8]) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in band {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100_0000_01b3);
        }
        h
    }

    /// Der Agentenlauf: die ganze Tour, Tür für Tür, ohne jeden
    /// Feldgriff — er meldet das Tour-Protokoll als Zahlenreihe.
    fn agentenlauf(name: &str) -> (Vec<u64>, std::path::PathBuf) {
        let (ctx, ordner) = welt(name);
        ctx.call("project.new", json!({ "name": "Hafentour" }))
            .expect("project.new");
        let hafen = ctx.call("tour.bauen", json!({ "samen": 7 })).unwrap();
        ctx.call("seq.from_text", json!({ "text": TOUR_TEXT }))
            .expect("seq.from_text");
        let blatt = ctx.call("tour.blatt", json!({})).unwrap();
        ctx.call("project.save", json!({ "path": "hafen.wbproj" }))
            .expect("project.save");
        let band = std::fs::read(ordner.join("hafen.wbproj")).unwrap();
        let seq = ctx.call("seq.get", json!({})).unwrap();
        let protokoll = vec![
            hafen["stempel_grund"].as_u64().unwrap(),
            hafen["stempel_belag"].as_u64().unwrap(),
            hafen["stempel_tiefe"].as_u64().unwrap(),
            blatt["spuren"].as_u64().unwrap(),
            fnv(&band),
            fnv(serde_json::to_string(&seq).unwrap().as_bytes()),
        ];
        (protokoll, ordner)
    }

    #[test]
    fn ein_agent_baut_die_tour_allein_ueber_die_registry() {
        // Zwei Maschinen, ein Skript aus lauter Registry-Türen: das
        // Tour-Protokoll und die .wbproj-Bytes müssen bitgleich sein.
        let (a, ordner_a) = agentenlauf("zwilling-a");
        let (b, ordner_b) = agentenlauf("zwilling-b");
        assert_eq!(a, b, "zwei Agentenläufe, nicht bitgleiche Protokolle");
        assert_eq!(
            std::fs::read(ordner_a.join("hafen.wbproj")).unwrap(),
            std::fs::read(ordner_b.join("hafen.wbproj")).unwrap(),
            "das Projektblatt ist zeichengleich gemalt"
        );
        // Die Tour steckt wirklich im Blatt — beide Schlüssel.
        let text = std::fs::read_to_string(ordner_a.join("hafen.wbproj")).unwrap();
        assert!(text.contains(SCHLUESSEL_HAFEN), "{SCHLUESSEL_HAFEN} fehlt");
        assert!(text.contains(SCHLUESSEL_FOLGE), "{SCHLUESSEL_FOLGE} fehlt");
        let _ = std::fs::remove_dir_all(ordner_a);
        let _ = std::fs::remove_dir_all(ordner_b);
    }

    #[test]
    fn das_blatt_traegt_die_tour_in_eine_fremde_welt() {
        // Export in eine Welt, Import in einer anderen: die Reise
        // baut Hafen und Folge allein aus dem Blatt treu nach.
        let (protokoll, ordner) = agentenlauf("reise");
        let band = std::fs::read(ordner.join("hafen.wbproj")).unwrap();
        let zweit = welt("reise-ziel");
        std::fs::write(zweit.1.join("hafen.wbproj"), &band).unwrap();
        zweit
            .0
            .call("project.load", json!({ "path": "hafen.wbproj" }))
            .expect("project.load");
        let report = zweit.0.call("tour.reise", json!({})).unwrap();
        assert_eq!(report["treffer"], json!(true), "{report}");
        assert_eq!(
            report["stempel_grund"].as_u64().unwrap(),
            protokoll[0],
            "der Nachbau-Stempel ist nicht der Export-Stempel"
        );
        assert_eq!(
            report["spuren"].as_u64().unwrap(),
            2,
            "zwei Spuren kehren heim"
        );
        // Die heimgekehrte Folge ist dieselbe wie die exportierte:
        // derselbe seq.get-Fingerabdruck wie im Exportlauf.
        let heim = zweit.0.call("seq.get", json!({})).unwrap();
        assert_eq!(
            fnv(serde_json::to_string(&heim).unwrap().as_bytes()),
            protokoll[5],
            "die heimgekehrte Folge ist nicht die exportierte"
        );
        let _ = std::fs::remove_dir_all(ordner);
        let _ = std::fs::remove_dir_all(zweit.1);
    }

    #[test]
    fn die_touren_scheitern_ohne_vorarbeit_ehrlich() {
        let (ctx, ordner) = welt("abweis");
        assert!(ctx
            .call("tour.blatt", json!({}))
            .unwrap_err()
            .contains("tour.bauen"));
        assert!(ctx
            .call("tour.reise", json!({}))
            .unwrap_err()
            .contains("project.new"));
        // Gebaut, aber kein Projekt: das Blatt scheitert ehrlich.
        ctx.call("tour.bauen", json!({ "samen": 7 })).unwrap();
        assert!(ctx
            .call("tour.blatt", json!({}))
            .unwrap_err()
            .contains("project.new"));
        // Und ein Same, der keinen Hafen kennt, wird sauber abgewehrt.
        assert!(ctx
            .call("tour.bauen", json!({ "samen": 7, "kanten": 31 }))
            .unwrap_err()
            .contains("Zweierpotenz"));
        assert!(ctx
            .call("tour.bauen", json!({}))
            .unwrap_err()
            .contains("samen"));
        let _ = std::fs::remove_dir_all(ordner);
    }
}
