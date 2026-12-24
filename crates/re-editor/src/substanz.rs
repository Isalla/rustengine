//! M27 Kiste 1 — die Substanz-Tafel über die Naht.
//!
//! Zwei Türen an einer Zelle: `substanz.lesen` meldet das ganze Set,
//! `substanz.setzen` korrigiert ein Feld eines Stoffes. Panel,
//! Agentin und später der Shader trinken aus derselben Zelle — es
//! gibt nicht zwei Wahrheiten über Honig. Die Tafel selbst ist der
//! Kern aus `re_physics::substanz`; hier wohnt nur die living Zelle
//! und ihr Rahmen.

use re_agent::capability::{CapabilityRegistry, ToolSpec};
use re_physics::{Substanz, SubstanzTafel, SUBSTANZ_FELDER};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::meer::stempel;
use crate::pcg::hex16;

/// Die gemeinsame Zelle: Türen (und später Panel und Shader) teilen
/// denselben Stand.
pub type SharedSubstanzTafel = Arc<Mutex<SubstanzTafel>>;

fn klemme(zelle: &SharedSubstanzTafel) -> Result<MutexGuard<'_, SubstanzTafel>, String> {
    zelle
        .lock()
        .map_err(|_| "Substanz-Tafel: die Zelle ist vergiftet".into())
}

/// Ein Stoff als JSON — dieselbe Form in beiden Türen.
fn zeige(name: &str, s: &Substanz) -> Value {
    json!({
        "substanz": name,
        "viskositaet": s.viskositaet,
        "dichte": s.dichte,
        "oberflaeche": s.oberflaeche,
        "anhaften": s.anhaften,
        "trocknet": s.trocknet,
        "farbe": { "rot": s.farbe[0], "gruen": s.farbe[1], "blau": s.farbe[2] },
    })
}

/// Der Stempel über die ganze Tafel — gebacken == gesampelt.
fn tafel_stempel(tafel: &SubstanzTafel) -> String {
    hex16(stempel(&tafel.kette()))
}

/// Hängt die beiden Substanz-Türen an die Registry.
pub fn register_substanz_tools(reg: &mut CapabilityRegistry, zelle: SharedSubstanzTafel) {
    {
        let z = zelle.clone();
        reg.register(
            ToolSpec::simple(
                "substanz.lesen",
                "Die Substanz-Tafel lesen: alle Stoffe mit je Viskosität, Dichte, \
                 Oberflächenspannung, Anhaften, Trocknungszeit (null = trocknet nie) \
                 und Farbe, dazu Zahl und Tafel-Stempel — dieselbe Quelle, die \
                 substanz.setzen korrigiert",
            ),
            move |_| {
                let t = klemme(&z)?;
                let zeilen: Vec<Value> = t.zeilen().iter().map(|(n, s)| zeige(n, s)).collect();
                let stempel = tafel_stempel(&t);
                Ok(json!({
                    "substanzen": zeilen,
                    "anzahl": zeilen.len(),
                    "felder": SUBSTANZ_FELDER,
                    "stempel": stempel,
                }))
            },
        );
    }
    {
        let z = zelle;
        reg.register(
            ToolSpec::new(
                "substanz.setzen",
                "Ein Feld eines Tafel-Stoffes korrigieren: 'substanz', 'feld', 'wert' — \
                 die Felder sind viskositaet, dichte, oberflaeche, anhaften, trocknet, \
                 farbe_rot, farbe_gruen, farbe_blau; ein negatives 'trocknet' meldet den \
                 Stoff trocknungslos. Muell, unbekannte Stoffe und Felder sagen ab und \
                 lassen die Tafel unangetastet; meldet den neuen Stoff und den \
                 Tafel-Stempel",
                json!({ "typ": "object", "felder": {
                    "substanz": { "typ": "string" },
                    "feld": { "typ": "string" },
                    "wert": { "typ": "number" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("substanz")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'substanz' fehlt")?;
                let feld = args
                    .get("feld")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'feld' fehlt")?;
                let wert = args
                    .get("wert")
                    .and_then(|v| v.as_f64())
                    .ok_or("Parameter 'wert' fehlt")?;
                let mut t = klemme(&z)?;
                let alt = t
                    .wert(name)
                    .ok_or_else(|| format!("substanz: '{name}' steht nicht auf der Tafel"))?;
                let neu = t
                    .setzen(name, feld, wert as f32)
                    .map_err(|e| e.replace("substanz: ", ""))?;
                let stempel = tafel_stempel(&t);
                Ok(json!({
                    "ok": true,
                    "substanz": name,
                    "feld": feld,
                    "alt": zeige(name, &alt),
                    "neu": zeige(name, &neu),
                    "stempel": stempel,
                }))
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn aufbau() -> (CapabilityRegistry, SharedSubstanzTafel) {
        let zelle: SharedSubstanzTafel = Arc::new(Mutex::new(SubstanzTafel::quelle()));
        let mut reg = CapabilityRegistry::new();
        register_substanz_tools(&mut reg, zelle.clone());
        (reg, zelle)
    }

    /// Die Absage einer Tür als Text.
    fn abweis(r: Result<Value, re_agent::capability::CapabilityError>) -> String {
        r.err().map(|e| e.to_string()).unwrap_or_default()
    }

    #[test]
    fn die_lesetuer_meldet_das_ganze_set() {
        let (reg, _) = aufbau();
        let r = reg.call("substanz.lesen", json!({})).expect("lesen");
        assert_eq!(r["anzahl"], json!(5));
        assert_eq!(r["substanzen"].as_array().unwrap().len(), 5);
        assert_eq!(r["substanzen"][0]["substanz"], json!("wasser"));
        assert!(r["stempel"].as_str().unwrap().len() == 16);
        // Zweimal lesen stempelt dieselbe Zahl — die Tür backt keine
        // zweite Wahrheit.
        let zweiter = reg.call("substanz.lesen", json!({})).expect("lesen");
        assert_eq!(r["stempel"], zweiter["stempel"]);
        // Der Stempel der Quelle, gemessen 2026-12-24 — festzunageln:
        // eine veränderte Standard-Tafel meldet eine neue Zahl.
        assert_eq!(r["stempel"], json!("9d760f653e956f64"));
    }

    #[test]
    fn die_setztuer_traegt_und_die_lese_tuer_sieht_es() {
        let (reg, zelle) = aufbau();
        let vorher = reg.call("substanz.lesen", json!({})).unwrap()["stempel"]
            .as_str()
            .unwrap()
            .to_string();
        let r = reg
            .call(
                "substanz.setzen",
                json!({ "substanz": "farbe", "feld": "viskositaet", "wert": 3.0 }),
            )
            .expect("setzen");
        assert_eq!(r["ok"], json!(true));
        assert_eq!(r["neu"]["viskositaet"], json!(3.0));
        assert_eq!(r["alt"]["viskositaet"], json!(1.5));
        let nachher = reg.call("substanz.lesen", json!({})).unwrap()["stempel"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(vorher, nachher, "ein Satz muss den Stempel bewegen");
        // Die Zelle selbst spricht dieselbe Sprache wie die Tür.
        assert_eq!(
            zelle.lock().unwrap().wert("farbe").unwrap().viskositaet,
            3.0
        );
        // Ein negatives 'trocknet' meldet den Stoff trocknungslos.
        let stumm = reg
            .call(
                "substanz.setzen",
                json!({ "substanz": "farbe", "feld": "trocknet", "wert": -1.0 }),
            )
            .expect("abmelden");
        assert_eq!(stumm["neu"]["trocknet"], Value::Null);
    }

    #[test]
    fn die_tueren_wehren_muell_und_unbekanntes_ab() {
        let (reg, zelle) = aufbau();
        let vorher = zelle.lock().unwrap().kette();
        // Muell im Wert.
        let r = reg.call(
            "substanz.setzen",
            json!({ "substanz": "wasser", "feld": "dichte", "wert": -5.0 }),
        );
        assert!(abweis(r).contains("dichte"), "die Absage nennt das Feld");
        // Unbekanntes Feld und unbekannter Stoff.
        assert!(abweis(reg.call(
            "substanz.setzen",
            json!({ "substanz": "farbe", "feld": "zaehler", "wert": 1.0 })
        ))
        .contains("Feld"));
        assert!(abweis(reg.call(
            "substanz.setzen",
            json!({ "substanz": "Quecksilber", "feld": "dichte", "wert": 1.0 })
        ))
        .contains("Quecksilber"));
        // Fehlende Parameter.
        assert!(
            abweis(reg.call("substanz.setzen", json!({ "feld": "dichte" }))).contains("substanz")
        );
        // Und die Tafel ist unangetastet.
        assert_eq!(
            zelle.lock().unwrap().kette(),
            vorher,
            "jede Absage ließ die Quelle heil"
        );
    }
}
