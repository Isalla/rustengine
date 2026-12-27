//! Sonden-Türen — gebackenes Streulicht wird abfragbar
//! (M18, Kiste 5, zweite Halbkaelte: „Sondenvolumina für gebackenes
//! Streulicht — Geschwister der Offline-Modi des M7-Pfadverfolgers").
//!
//! Der Kern liegt in [`re_render::sonde`]: ein Raster von
//! L1-Sondenvolumen über der kanonischen Halle; das Backen sammelt je
//! Sonde einen festen Fibonacci-Fächer durch denselben SDF-Strahl wie
//! die Offline-Modi (`re_render::sdf::trace`), die Abfrage gewichtet
//! die acht Nachbarsonden dreifach-linear. Diese Kiste legt die
//! Ansprache darauf:
//!
//! * `sonde.feld` — das gebackene Feld selbst: Sonden, Energie-Statistik
//!   (hellste, dunkelste, mittlere Sonde) und der Stempel über alle
//!   Terme — backen ist deterministisch, Lauf für Lauf bitgleich;
//! * `sonde.abfrage` — der Wert an einem Punkt: farbe je Kanal, ob
//!   innen, mit welcher Richtung ausgewertet.
//!
//! Das Volumen ist die laufzeitbillige Schwester des Backofens:
//! Inferenz offline, pro Pixel drei Mul. Beide Türen sind
//! zustandslos: zweimal gleiche Parameter, zweimal bitgleiche Welt.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_render::sonde::{abfragen, backen, faecher, kanonische_halle, SammelCfg, Sondenvolumen};
use serde_json::{json, Value};

use crate::flachwasser::zahl;
use crate::meer::stempel;
use crate::pcg::hex16;

// ── Helfer ────────────────────────────────────────────────────────────

/// Das Referenzvolumen: 8×8×8 m über der Halle, Boden bei y 0.1.
fn referenz_volumen(kanten: u32) -> Sondenvolumen {
    let v = Sondenvolumen {
        ursprung: [-4.0, 0.1, -4.0],
        meter: [8.0, 8.0, 8.0],
        kanten: [kanten, kanten, kanten],
    };
    v.pruefen().expect("Referenzvolumen sitzt");
    v
}

/// Rückgabe und Statistik eines Backlaufs.
fn feld_werk(
    kanten: u32,
    richtungen: u32,
) -> Result<(Vec<re_render::sonde::Sonde>, Value), String> {
    let v = referenz_volumen(kanten);
    let szene = kanonische_halle();
    let feld = backen(&v, &szene, &faecher(richtungen), &SammelCfg::default());
    let helles = feld
        .iter()
        .map(|s| (s.sh[0][0] + s.sh[0][1] + s.sh[0][2]) / 3.0)
        .collect::<Vec<f32>>();
    let hoechste = helles.iter().copied().fold(f32::MIN, f32::max);
    let tiefste = helles.iter().copied().fold(f32::MAX, f32::min);
    let mittlere: f32 = helles.iter().sum::<f32>() / helles.len() as f32;
    let mut werte: Vec<f64> = vec![kanten as f64, richtungen as f64];
    for s in &feld {
        for t in 0..2 {
            for k in 0..3 {
                werte.push(s.sh[t][k] as f64);
            }
        }
    }
    let out = json!({
        "kanten": kanten,
        "richtungen": richtungen,
        "sonden": feld.len(),
        "hoechste": hoechste,
        "tiefste": tiefste,
        "mittlere": mittlere,
        "stempel": hex16(stempel(&werte)),
    });
    Ok((feld, out))
}

// ── Die zwei Türen (Werks) ────────────────────────────────────────────

/// `sonde.feld` — das gebackene Streulichtfeld.
fn feld_tuer(args: &Value) -> Result<Value, String> {
    let kanten = zahl(args, "kanten", 4.0)?;
    if !(1.0..=8.0).contains(&kanten) || kanten.fract() != 0.0 {
        return Err("sonde: 'kanten' muss eine ganze Zahl zwischen 1 und 8 sein".into());
    }
    let richtungen = zahl(args, "richtungen", 64.0)?;
    if !(8.0..=256.0).contains(&richtungen) || richtungen.fract() != 0.0 {
        return Err("sonde: 'richtungen' muss eine ganze Zahl zwischen 8 und 256 sein".into());
    }
    let (_, out) = feld_werk(kanten as u32, richtungen as u32)?;
    Ok(out)
}

/// `sonde.abfrage` — der Wert an einem Punkt.
fn abfrage_tuer(args: &Value) -> Result<Value, String> {
    let kanten = zahl(args, "kanten", 4.0)?;
    if !(1.0..=8.0).contains(&kanten) || kanten.fract() != 0.0 {
        return Err("sonde: 'kanten' muss eine ganze Zahl zwischen 1 und 8 sein".into());
    }
    let x = zahl(args, "x", 0.0)?;
    let y = zahl(args, "y", 0.5)?;
    let z = zahl(args, "z", 0.0)?;
    for (n, v) in [("x", x), ("y", y), ("z", z)] {
        if !(-4.0..=4.0).contains(&v) {
            return Err(format!(
                "sonde: '{n}' muss zwischen -4 und 4 liegen (Volumenrand)"
            ));
        }
    }
    let (rx, ry, rz) = (
        zahl(args, "rx", 0.0)?,
        zahl(args, "ry", 1.0)?,
        zahl(args, "rz", 0.0)?,
    );
    for (n, v) in [("rx", rx), ("ry", ry), ("rz", rz)] {
        if !(-1.0..=1.0).contains(&v) {
            return Err(format!("sonde: '{n}' muss zwischen -1 und 1 liegen"));
        }
    }
    let (feld, _) = feld_werk(kanten as u32, 64)?;
    let v = referenz_volumen(kanten as u32);
    let farbe = abfragen(
        &v,
        &feld,
        [x as f32, y as f32, z as f32],
        [rx as f32, ry as f32, rz as f32],
    );
    match farbe {
        Some(f) => Ok(json!({
            "punkt": [x, y, z],
            "richtung": [rx, ry, rz],
            "kanten": kanten,
            "innen": true,
            "farbe": [f[0] as f64, f[1] as f64, f[2] as f64],
            "stempel": hex16(stempel(&[x, y, z, rx, ry, rz, f[0] as f64, f[1] as f64, f[2] as f64])),
        })),
        None => Ok(json!({
            "punkt": [x, y, z],
            "richtung": [rx, ry, rz],
            "kanten": kanten,
            "innen": false,
            "farbe": null,
            "stempel": hex16(stempel(&[x, y, z, rx, ry, rz, -1.0])),
        })),
    }
}

// ── Türen an die Naht ─────────────────────────────────────────────────

/// Hängt die Sondenvolumina an die Naht — zwei Türen unter `sonde.`,
/// beide zustandslos, beide Zwillinge bitgleich.
pub fn register_sonde_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "sonde.feld",
            "Das gebackene Streulichtfeld (M18 Kiste 5): 'kanten' (1..=8 Sonden je Achse, Vorgabe 4) ueber dem Referenzvolumen 8x8x8 m der kanonischen Halle, 'richtungen' (8..=256 Fibonacci-Terne je Sonde, Vorgabe 64) — backt je Sonde einen L1-Satz durch denselben SDF-Strahl wie die Offline-Modi und meldet 'sonden', 'hoechste', 'tiefste' und 'mittlere' Sonde (Mittelterm-Leuchtkraft) samt 'stempel' ueber alle Mittel- und Richtungsterne; deterministisch, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "richtungen": { "typ": "number" }
            } }),
        ),
        |args| feld_tuer(&args),
    );
    seam.register(
        ToolSpec::new(
            "sonde.abfrage",
            "Das Streulicht an einem Punkt (M18 Kiste 5): gebackenes Feld wie bei `sonde.feld` (kanten-Vorgabe 4), dazu 'x'/'y'/'z' (-4..=4, Vorgabe 0/0.5/0) und 'rx'/'ry'/'rz' (-1..=1, Vorgabe 0/1/0) — meldet 'innen' und die dreifach-linear gewichtete, in die Richtung ausgewertete 'farbe' samt 'stempel'; ausserhalb des Volumens: 'innen' false ohne jedes Raten, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "x": { "typ": "number" },
                "y": { "typ": "number" },
                "z": { "typ": "number" },
                "rx": { "typ": "number" },
                "ry": { "typ": "number" },
                "rz": { "typ": "number" }
            } }),
        ),
        |args| abfrage_tuer(&args),
    );
}

/// Der Deskriptor der Sondenstufe: alle Türen unter `sonde.`.
pub fn sonde_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-sonde".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "sonde.".into(),
        summary: "Türen der Sondenvolumina: das gebackene \
                  Streulichtfeld der kanonischen Halle (L1-Sonden, \
                  Fibonacci-Fächer, Offline-Strahl) mit \
                  Energie-Statistik und Vollstempel, und die \
                  dreifach-lineare Punkt-Abfrage — Geschwister-Modus \
                  der Offline-Schiene, zustandslos, bitstabil"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `sonde.*`-Türen. Reine
/// Rechnungen ohne eigenen Zustand — das Volumen lebt in der Anfrage.
pub struct SondePlugin {
    desc: PluginDescriptor,
}

impl SondePlugin {
    pub fn new() -> Self {
        Self {
            desc: sonde_descriptor(),
        }
    }
}

impl Default for SondePlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for SondePlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_sonde_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hueter_wehren_unfug() {
        assert!(feld_tuer(&json!({ "kanten": 0 })).is_err());
        assert!(feld_tuer(&json!({ "kanten": 2.5 })).is_err());
        assert!(feld_tuer(&json!({ "richtungen": 4 })).is_err());
        assert!(abfrage_tuer(&json!({ "x": 9.0 })).is_err());
        assert!(abfrage_tuer(&json!({ "ry": 2.0 })).is_err());
    }

    #[test]
    fn feld_helt_die_kugel() {
        let v = feld_tuer(&json!({ "kanten": 2, "richtungen": 32 })).unwrap();
        // Unter der Lichtkugel ist es heller als im Volumen im Mittel.
        assert!(v["hoechste"].as_f64().unwrap() > v["mittlere"].as_f64().unwrap());
        assert!(v["tiefste"].as_f64().unwrap() <= v["mittlere"].as_f64().unwrap());
        assert_eq!(v["sonden"].as_u64().unwrap(), 8);
    }

    #[test]
    fn abfrage_und_feld_eine_welt() {
        // Unter der Kugel naeher am Licht als in der fernen Ecke.
        let nahe = abfrage_tuer(&json!({ "x": 0.0, "y": 0.5, "z": 0.0 })).unwrap();
        let ferne = abfrage_tuer(&json!({ "x": 3.5, "y": 0.5, "z": 3.5 })).unwrap();
        assert!(nahe["innen"].as_bool().unwrap());
        assert!(nahe["farbe"][0].as_f64().unwrap() > ferne["farbe"][0].as_f64().unwrap());
        // Unter dem Volumenboden (y -4, Volumen beginnt bei 0.1):
        // 'innen' false, keine Farbe, kein Raten.
        let raus = abfrage_tuer(&json!({ "y": -4.0 })).unwrap();
        assert!(!raus["innen"].as_bool().unwrap());
        assert!(raus["farbe"].is_null());
        assert_eq!(raus["stempel"].as_str().unwrap().len(), 16);
    }

    #[test]
    fn zwillinge_bitgleich() {
        for args in [json!({ "kanten": 2, "richtungen": 16 }), json!({})] {
            let a = feld_tuer(&args).unwrap();
            let b = feld_tuer(&args).unwrap();
            assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren");
        }
        for args in [json!({ "x": 1.0, "y": 1.5, "kanten": 2 }), json!({})] {
            let a = abfrage_tuer(&args).unwrap();
            let b = abfrage_tuer(&args).unwrap();
            assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren");
        }
    }

    #[test]
    fn goldstempel_sitzen() {
        // Die genagelten Stempel der beiden Beweis-Rufe (2026-12-17,
        // x86_64): aendert sich ein Wort, meldet das Tor Alarm.
        let feld = feld_tuer(&json!({})).unwrap();
        assert_eq!(feld["stempel"], "6075768947c59c2f");
        let frage = abfrage_tuer(&json!({})).unwrap();
        assert_eq!(frage["stempel"], "1bd8089cdd05f94a");
    }
}
