//! Schall-Türen (M11, re-audio): die Raum-Akustik als reine Zahlenlektüre.
//!
//! `re-audio` mischt — und fast alles daran ist Wiedergabe: Mixer, Stimmen,
//! Geräte, Takt. Genau die erreichen die `audio.*`-Türen schon. Was die
//! Assistentin und der Entwickler aber nicht erreichen, ist die Mathematik
//! *unter* dem Mischer: die Gesetze, nach denen ein Positionston überhaupt
//! pans, gedämpft wird, durch eine Wand stirbt, unter Wasser matt wird, in
//! ein 5.1-Bett oder einen FOA-Block zerlegt wird und welchen Hall eine Zone
//! trägt. Dabei rechnet der Live-Mixer selbst mit genau diesen Funktionen
//! (`spatial::pan_of`, `spatial::dir_of`, `spatial::pan_weights`, die Gesetze
//! aus `out`) — sie sind die eine Wahrheit hinter jeder gestimmten Stimme,
//! nur eben verschlossen hinter dem Hören.
//!
//! Dieses Modul öffnet sie als fünf zustandslose Türen unter dem Präfix
//! `schall.` (ADR-0007, Muster wie `feld`/`paket`/`hud`). Keine Tür öffnet ein
//! Gerät, spielt ab, mischt oder taktet: sie legen Position und Geometrie in
//! die reinen Funktionen der Crate und melden die Zahlen zurück. Das
//! Akustik-Stück (`schall.lage`) ist dasselbe `raumklang`-Regal, das ein Spiel
//! ans Ohr legt; die Bett-Türen sind dieselben Gesetze, die der Mischer pro
//! Stimme anwendet — also Paritäts-Lektüre, nicht ein zweiter Rechner.

use re_agent::capability::ToolSpec;
use re_audio::{immersive, out, raumklang, spatial};
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

/// Zahl der gemeldeten Stücke, ab der eine Antwort gekürzt wird.
const STUECK_CAP: usize = 64;

// ── Lesen-Werkzeuge ─────────────────────────────────────────────────

/// Ein Zahlenpaar `[x, y]` lesen; Vorgabe, wenn das Feld fehlt.
fn paar(args: &Value, name: &str, vorgabe: [f32; 2]) -> Result<[f32; 2], String> {
    match args.get(name) {
        None => Ok(vorgabe),
        Some(v) => {
            let a = v
                .as_array()
                .filter(|a| a.len() == 2)
                .ok_or_else(|| format!("Parameter '{name}' (Liste [x, y]) hat falsche Form"))?;
            let x = a[0]
                .as_f64()
                .ok_or_else(|| format!("'{name}'[0] ist keine Zahl"))? as f32;
            let y = a[1]
                .as_f64()
                .ok_or_else(|| format!("'{name}'[1] ist keine Zahl"))? as f32;
            Ok([x, y])
        }
    }
}

/// Eine Pflichtzahl lesen (Fehler, wenn sie fehlt oder keine Zahl ist).
fn zahl(args: &Value, name: &str) -> Result<f32, String> {
    args.get(name)
        .and_then(|v| v.as_f64())
        .map(|v| v as f32)
        .ok_or_else(|| format!("Parameter '{name}' (Zahl) fehlt"))
}

/// Eine Zahl mit Vorgabe lesen (Nicht-Zahl und Fehlen fallen auf die Vorgabe).
fn zahl_mit(args: &Value, name: &str, vorgabe: f32) -> f32 {
    args.get(name)
        .and_then(|v| v.as_f64())
        .map(|v| v as f32)
        .unwrap_or(vorgabe)
}

/// Kaufmännisch auf vier Nachkommastellen (kein Gleitkomma-Rauschen).
fn rund(v: f32) -> f64 {
    let r = (v as f64 * 1e4).round() / 1e4;
    if r == 0.0 {
        0.0
    } else {
        r
    }
}

/// Name normalisieren: Groß-/Kleinschreibung, Unter- und Bindestriche gleich.
fn name_norm(roh: &str) -> String {
    roh.chars()
        .filter(|c| *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

/// Die drei Hall-Presets, die `re-audio` kennt — Reihenfolge = Auskunft.
const PRESETS: [(&str, immersive::EaxPreset); 3] = [
    ("kammer", immersive::EaxPreset::KAMMER),
    ("halle", immersive::EaxPreset::HALLE),
    ("kabine", immersive::EaxPreset::KABINE),
];

fn preset_aus_name(roh: &str) -> Option<(&'static str, immersive::EaxPreset)> {
    let norm = name_norm(roh);
    PRESETS.iter().find(|(n, _)| *n == norm).copied()
}

/// Die vier Ausgabebasen, die `re-audio` beschreiben kann.
const BETTEN: [(&str, out::Layout); 4] = [
    ("stereo", out::Layout::Stereo),
    ("binaural", out::Layout::Binaural),
    ("surround51", out::Layout::Surround51),
    ("foa2d", out::Layout::Foa2D),
];

fn bett_aus_name(roh: &str) -> Option<(&'static str, out::Layout)> {
    let norm = name_norm(roh);
    BETTEN.iter().find(|(n, _)| *n == norm).copied()
}

// ── Werke ───────────────────────────────────────────────────────────

/// `schall.ort` — Pan, Richtung und Abstandsdämpfung einer Weltquelle.
fn ort_werk(args: &Value) -> Result<Value, String> {
    let quelle = paar(args, "quelle", [0.0, 0.0])?;
    if args.get("quelle").is_none() {
        return Err("Parameter 'quelle' (Liste [x, y]) fehlt".into());
    }
    let hoerer = paar(args, "hoerer", [0.0, 0.0])?;
    let blick = paar(args, "blick", [0.0, -1.0])?;
    let rechts = paar(args, "rechts", [1.0, 0.0])?;
    let bezug = zahl_mit(args, "bezug", 1.0);
    let horizont = zahl_mit(args, "horizont", 100.0);
    let hoerer_raum = spatial::Listener {
        pos: hoerer,
        forward: blick,
        right: rechts,
    };
    let pan = spatial::pan_of(&hoerer_raum, quelle);
    let (links, rechter) = spatial::pan_weights(pan);
    let (seite, vorne) = spatial::dir_of(&hoerer_raum, quelle);
    let dx = quelle[0] - hoerer[0];
    let dy = quelle[1] - hoerer[1];
    let abstand = (dx * dx + dy * dy).sqrt();
    let daempfung = spatial::attenuate(abstand, bezug, horizont);
    Ok(json!({
        "pan": rund(pan),
        "gewichte": [rund(links), rund(rechter)],
        "richtung": [rund(seite), rund(vorne)],
        "abstand": rund(abstand),
        "daempfung": rund(daempfung),
        "bezug": rund(bezug),
        "horizont": rund(horizont),
    }))
}

/// Eine Zonen-Liste lesen: `pos`, `radius`, `preset`, `anteil`.
fn zonen_lesen(args: &Value) -> Result<Vec<raumklang::KlangZone>, String> {
    let liste = match args.get("zonen") {
        None => return Ok(Vec::new()),
        Some(v) => v,
    };
    let felder = if let Value::Array(a) = liste {
        a.clone()
    } else if liste.is_null() {
        Vec::new()
    } else {
        return Err("'zonen' ist keine Liste".into());
    };
    if felder.len() > STUECK_CAP {
        return Err(format!(
            "'zonen' hat {} Eintraege (Hoechstzahl {STUECK_CAP})",
            felder.len()
        ));
    }
    let mut out = Vec::with_capacity(felder.len());
    for (i, feld) in felder.iter().enumerate() {
        let pos = paar(feld, "pos", [0.0, 0.0])?;
        let radius = match feld.get("radius") {
            Some(v) => v
                .as_f64()
                .ok_or_else(|| format!("'zonen'[{i}].radius ist keine Zahl"))?
                as f32,
            None => return Err(format!("'zonen'[{i}].radius fehlt")),
        };
        let roh = feld
            .get("preset")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("'zonen'[{i}].preset (Name) fehlt"))?;
        let (_, preset) = preset_aus_name(roh).ok_or_else(|| {
            format!("'zonen'[{i}]: unbekanntes Preset {roh:?} (kammer/halle/kabine)")
        })?;
        let anteil = zahl_mit(feld, "anteil", 0.3);
        out.push(raumklang::KlangZone {
            pos,
            radius,
            preset,
            anteil: anteil.clamp(0.0, 1.0),
        });
    }
    Ok(out)
}

/// Eine Wand-Liste lesen: `pos`, `radius`, `dichte`.
fn waende_lesen(args: &Value) -> Result<Vec<raumklang::Wand>, String> {
    let liste = match args.get("waende") {
        None => return Ok(Vec::new()),
        Some(v) => v,
    };
    let felder = if let Value::Array(a) = liste {
        a.clone()
    } else if liste.is_null() {
        Vec::new()
    } else {
        return Err("'waende' ist keine Liste".into());
    };
    if felder.len() > STUECK_CAP {
        return Err(format!(
            "'waende' hat {} Eintraege (Hoechstzahl {STUECK_CAP})",
            felder.len()
        ));
    }
    let mut out = Vec::with_capacity(felder.len());
    for (i, feld) in felder.iter().enumerate() {
        let pos = paar(feld, "pos", [0.0, 0.0])?;
        let radius = match feld.get("radius") {
            Some(v) => v
                .as_f64()
                .ok_or_else(|| format!("'waende'[{i}].radius ist keine Zahl"))?
                as f32,
            None => return Err(format!("'waende'[{i}].radius fehlt")),
        };
        let dichte = zahl_mit(feld, "dichte", 1.0).max(0.0);
        out.push(raumklang::Wand {
            pos,
            radius,
            dichte,
        });
    }
    Ok(out)
}

/// `schall.lage` — die Akustik am Ohr: Zone, Verdeckung, Tauch-Mix.
fn lage_werk(args: &Value) -> Result<Value, String> {
    let hoerer = paar(args, "hoerer", [0.0, 0.0])?;
    let quelle = paar(args, "quelle", [0.0, 0.0])?;
    if args.get("quelle").is_none() {
        return Err("Parameter 'quelle' (Liste [x, y]) fehlt".into());
    }
    let tiefe = zahl_mit(args, "tiefe", 0.0);
    let tiefe_heil = if tiefe.is_finite() {
        tiefe.max(0.0)
    } else {
        0.0
    };
    let zonen = zonen_lesen(args)?;
    let waende = waende_lesen(args)?;
    let lage = raumklang::lage(&zonen, &waende, hoerer, quelle, tiefe);
    let tauch = raumklang::tauch_mix(tiefe);
    let bed = raumklang::deckung(&waende, hoerer, quelle);
    Ok(json!({
        "zone": lage.zone.map(|i| i as u64),
        "zonenanzahl": zonen.len(),
        "wandanzahl": waende.len(),
        "tiefe": rund(tiefe_heil),
        "rt60": rund(lage.rt60),
        "anteil": rund(lage.anteil),
        "direktes": rund(lage.direktes),
        "hf": rund(lage.hf),
        "pol": rund(lage.pol),
        "blockiert": lage.blockiert,
        "sehn": rund(bed.sehn),
        "tauch": { "pegel": rund(tauch.pegel), "pol": rund(tauch.pol), "nass": rund(tauch.nass) },
    }))
}

/// `schall.betten` — die Ausgabebasen, die `schall.bett` versteht.
fn betten_werk(_args: &Value) -> Result<Value, String> {
    let stuecke: Vec<Value> = BETTEN
        .iter()
        .map(|(name, layout)| {
            json!({
                "name": name,
                "kanalanzahl": layout.channels(),
                "kurz": match layout {
                    out::Layout::Stereo => "L, R - der Klassiker und die Vorgabe",
                    out::Layout::Binaural => "L, R fuer Koepfhorer: ILD, ITD und Kopfschatten pro Stimme",
                    out::Layout::Surround51 => "5.1-Bett (L, R, C, LFE, Ls, Rs), Pan ueber VBAP",
                    out::Layout::Foa2D => "2D-FOA (W, X, Y) first order, Ebene",
                },
            })
        })
        .collect();
    Ok(json!({ "anzahl": stuecke.len(), "betten": stuecke }))
}

/// `schall.bett` — eine Richtung in ein Ausgabebett zerlegen.
fn bett_werk(args: &Value) -> Result<Value, String> {
    let roh = args
        .get("bett")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'bett' (Name) fehlt")?;
    let (name, layout) = bett_aus_name(roh)
        .ok_or_else(|| format!("unbekanntes Bett {roh:?} (siehe 'schall.betten')"))?;
    let seite = zahl(args, "seite")?;
    let vorne = zahl(args, "vorne")?;
    let gewinn = zahl_mit(args, "gewinn", 1.0);
    let rate = zahl_mit(args, "rate", 48_000.0).clamp(1.0, 1_000_000.0) as u32;
    let vbap = out::vbap_51(seite, vorne);
    let foa = out::foa_encode(seite, vorne, gewinn);
    let (hoerer_links, hoerer_rechts) = out::foa_decode_stereo(foa[0], foa[1]);
    let gesetz = out::binaural_law(seite, rate);
    Ok(json!({
        "bett": name,
        "kanalanzahl": layout.channels(),
        "richtung": [rund(seite), rund(vorne)],
        "gewinn": rund(gewinn),
        "rate": rate,
        "vbap": vbap.iter().map(|g| rund(*g)).collect::<Vec<f64>>(),
        "foa": foa.iter().map(|g| rund(*g)).collect::<Vec<f64>>(),
        "foa_hoerer": [rund(hoerer_links), rund(hoerer_rechts)],
        "binaural": {
            "gewicht_nahe": rund(gesetz.w_near),
            "gewicht_ferne": rund(gesetz.w_far),
            "ferne_seite": if gesetz.right_is_far { "rechts" } else { "links" },
            "kopfschatten": rund(gesetz.shadow),
            "versatz_samples": rund(gesetz.delay),
        },
    }))
}

/// `schall.hall` — die Hall-Presets und die Weiche EAX-Senke / offene Kette.
fn hall_werk(args: &Value) -> Result<Value, String> {
    let vorrat: Vec<Value> = PRESETS
        .iter()
        .map(|(name, preset)| {
            json!({
                "name": name,
                "zerfallszeit": rund(preset.decay_time),
                "rt60": rund(immersive::open_rt60(preset)),
                "diffusion": rund(preset.diffusion),
                "dichte": rund(preset.density),
            })
        })
        .collect();
    let grund = json!({ "anzahl": vorrat.len(), "presets": vorrat });
    let roh = match args.get("preset") {
        None => return Ok(grund),
        Some(v) => v
            .as_str()
            .ok_or_else(|| "'preset' ist kein Name".to_string())?,
    };
    let (name, preset) = preset_aus_name(roh)
        .ok_or_else(|| format!("unbekanntes Preset {roh:?} (kammer/halle/kabine)"))?;
    let caps = immersive::SinkCaps {
        atmos: false,
        dtsx: false,
        eax: args.get("eax").and_then(|v| v.as_bool()).unwrap_or(false),
    };
    let route = immersive::route_reverb(&caps, &preset);
    let (zweig, rt60) = match route {
        immersive::ReverbRoute::EaxSink(p) => ("eax-senke", rund(immersive::open_rt60(&p))),
        immersive::ReverbRoute::OpenChain { rt60 } => ("offene-kette", rund(rt60)),
    };
    let mut aus = grund;
    aus["preset"] = json!({
        "name": name,
        "zerfallszeit": rund(preset.decay_time),
        "rt60": rund(immersive::open_rt60(&preset)),
        "raum_hf": rund(preset.room_hf),
        "reflexionen_mdb": rund(preset.reflections_gain),
        "vorlauf_ms": rund(preset.reflections_delay_ms),
        "predelay_ms": rund(preset.reverb_delay_ms),
        "hall_mdb": rund(preset.reverb_gain),
        "diffusion": rund(preset.diffusion),
        "dichte": rund(preset.density),
        "weg": zweig,
    });
    aus["weg"] = json!(zweig);
    aus["rt60"] = json!(rt60);
    aus["eax"] = json!(caps.eax);
    Ok(aus)
}

// ── Registry ────────────────────────────────────────────────────────

/// Die schall-Türen an den Seam hängen (fünf Türen, Präfix `schall.`).
pub fn register_schall_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "schall.ort",
            "Der Ort eines Positionstons (M11, re-audio): berechnet aus 'quelle' [x, y] relativ zum Hoerer 'hoerer' [x, y] (Blick 'blick', Rechts 'rechts') den Pan ('pan' -1 bis +1), die Kanalgewichte ('gewichte' [links, rechts]), die Richtung ('richtung' [seite, vorne]), den 'abstand' und die quadratische Abstandsd'aempfung zwischen 'bezug' (Vorgabe 1) und 'horizont' (Vorgabe 100); dieselben Funktionen, die der Live-Mixer pro Stimme anwendet -- reine Zahlenlektuere, es wird nichts gehoert, gemischt oder ein Gerat geoeffnet",
            json!({ "typ": "object", "felder": {
                "quelle": { "typ": "array" },
                "hoerer": { "typ": "array" },
                "blick": { "typ": "array" },
                "rechts": { "typ": "array" },
                "bezug": { "typ": "number" },
                "horizont": { "typ": "number" }
            } }),
        ),
        |args| ort_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "schall.lage",
            "Die Akustik am Ohr (M11, re-audio): buendelt Hall-Zonen, Verdeckung und Tauch-Mix zu einer Lage; 'hoerer' und 'quelle' [x, y], 'tiefe' in Metern unter Wasser (Vorgabe 0), 'zonen' als Liste von {pos, radius, preset kammer/halle/kabine, anteil} und 'waende' als Liste von {pos, radius, dichte}; meldet getragene 'zone', 'rt60', Hall-Anteil, die Gain des trockenen ('direktes') und des hohen ('hf') Signals, Daempfer-'pol', 'blockiert', die Sehnenlaenge 'sehn' durch Material und den 'tauch'-Mix; Haus-Arithmetik ohne Transzendente, von Lauf zu Lauf bitgleich -- es wird nichts gehoert, gemischt oder ein Gerat geoeffnet",
            json!({ "typ": "object", "felder": {
                "hoerer": { "typ": "array" },
                "quelle": { "typ": "array" },
                "tiefe": { "typ": "number" },
                "zonen": { "typ": "array" },
                "waende": { "typ": "array" }
            } }),
        ),
        |args| lage_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "schall.betten",
            "Die Ausgabebasen des Mixers (M11, re-audio): nennt die vier Betten, die 'schall.bett' zerlegen kann -- stereo und binaural (je 2 Kanaele), surround51 (6) und foa2d (3) -- mit Kanalanzahl und Kurztext; reine Auskunft, kein Wert noetig",
            json!({ "typ": "object", "felder": {} }),
        ),
        |args| betten_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "schall.bett",
            "Eine Richtung in ein Ausgabebett legen (M11, re-audio): zerlegt die Richtung 'seite' und 'vorne' (hoerer-relativ, Seite > 0 = rechts) fuer das 'bett' stereo/binaural/surround51/foa2d nach den Gesetzen des Mixers -- 'vbap' (5 Sprecher-Gewichte), 'foa' (W, X, Y aus 'gewinn'), die Stereo-Rueckgewinnung 'foa_hoerer' und die binauralen Gesetze ('gewicht_nahe', 'gewicht_ferne', 'ferne_seite', 'kopfschatten', 'versatz_samples' bei 'rate', Vorgabe 48000); es wird nichts gehoert, ein Bett geschrieben oder ein Gerat geoeffnet",
            json!({ "typ": "object", "felder": {
                "bett": { "typ": "string" },
                "seite": { "typ": "number" },
                "vorne": { "typ": "number" },
                "gewinn": { "typ": "number" },
                "rate": { "typ": "number" }
            } }),
        ),
        |args| bett_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "schall.hall",
            "Die Hall-Weiche (M11, re-audio): ohne 'preset' nennt sie die drei Presets kammer/halle/kabine mit Zerfallszeit und abgeleiteter Nachhallzeit 'rt60'; mit 'preset' meldet sie dessen EAX-Zahlen (raum_hf, reflexionen_mdb, vorlauf_ms, predelay_ms, hall_mdb, diffusion, dichte) und wohin die Weiche sie schickt -- 'weg' eax-senke bei 'eax': true, sonst offene-kette mit abgeleiteter 'rt60'; reine Datenlektuere, es wird nichts gehoert, ein Preset geladen oder eine Senke geoeffnet",
            json!({ "typ": "object", "felder": {
                "preset": { "typ": "string" },
                "eax": { "typ": "boolean" }
            } }),
        ),
        |args| hall_werk(&args),
    );
}

/// Der Deskriptor der Schall-Stufe: alle Türen unter `schall.`.
pub fn schall_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-schall".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "schall.".into(),
        summary: "Türen der Raum-Akustik (M11, re-audio): Ort eines Positionstons \
                  (Pan, Richtung, Abstandsdämpfung), gebündelte Lage am Ohr \
                  (Zonen-Hall, Wandverdeckung, Tauch-Mix), die vier Ausgabebasen \
                  mit ihren Zerlegungs-Gesetzen und die Hall-Weiche EAX-Senke \
                  gegen offene Kette — dieselben reinen Funktionen, mit denen \
                  der Mischer jede gestimmte Stimme legt, zustandslos lesbar; \
                  kein Gerät, keine Wiedergabe, kein Mischen"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `schall.*`-Türen. Reine
/// Zahlenlektüre ohne eigenen Zustand — Geometrie und Presets leben in der Anfrage.
pub struct SchallPlugin {
    desc: PluginDescriptor,
}

impl SchallPlugin {
    pub fn new() -> Self {
        Self {
            desc: schall_descriptor(),
        }
    }
}

impl Default for SchallPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for SchallPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_schall_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ─────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ort_meldet_die_rechnung_des_mixers() {
        // Quelle rechts vom Hoerer: voller rechter Kanal; bei Abstand 3
        // laengst ausserhalb der Referenz 1, also quadratischer Fall 1/9.
        let out = ort_werk(&json!({ "quelle": [3.0, 0.0], "horizont": 100.0 })).unwrap();
        assert_eq!(out["pan"], json!(1.0));
        assert_eq!(out["gewichte"], json!([0.0, 1.0]));
        assert_eq!(out["abstand"], json!(3.0));
        assert_eq!(out["daempfung"], json!(0.1111));

        // Innerhalb der Referenz: unveraendert die Eins.
        let nah = ort_werk(&json!({ "quelle": [0.0, -0.5] })).unwrap();
        assert_eq!(nah["daempfung"], json!(1.0));

        // Frontale Quelle: mittig, Richtung (0, 1).
        let vorn = ort_werk(&json!({ "quelle": [0.0, -5.0] })).unwrap();
        assert_eq!(vorn["pan"], json!(0.0));
        assert_eq!(vorn["richtung"], json!([0.0, 1.0]));

        // Quadratischer Fall ausserhalb der Referenz, Stille jenseits des Horizonts.
        let weit =
            ort_werk(&json!({ "quelle": [4.0, 0.0], "bezug": 1.0, "horizont": 10.0 })).unwrap();
        assert_eq!(weit["daempfung"], json!(0.0625));
        let ferner =
            ort_werk(&json!({ "quelle": [50.0, 0.0], "bezug": 1.0, "horizont": 10.0 })).unwrap();
        assert_eq!(ferner["daempfung"], json!(0.0));
    }

    #[test]
    fn ort_heilt_entartete_geometrie() {
        // Quelle auf dem Ohr: mittig und frontal, keine Pan-Arithmetik am Nuller.
        let out = ort_werk(&json!({ "quelle": [0.0, 0.0] })).unwrap();
        assert_eq!(out["pan"], json!(0.0));
        assert_eq!(out["richtung"], json!([0.0, 1.0]));
        assert_eq!(out["abstand"], json!(0.0));
        // Verkuerzter Rechtsvektor (Horer dreht die Achse): Pan bleibt in der Spur.
        let schief = ort_werk(&json!({
            "quelle": [0.0, 2.0], "blick": [0.0, 1.0], "rechts": [1.0, 0.0]
        }))
        .unwrap();
        assert_eq!(schief["richtung"], json!([0.0, 1.0]));
    }

    #[test]
    fn lage_buendelt_zone_wand_und_tauchgang() {
        // Freiland, kein Tauchgang: alles die Eins, keine Zone, kein Hall.
        let frei = lage_werk(&json!({ "quelle": [3.0, 0.0] })).unwrap();
        assert_eq!(frei["zone"], Value::Null);
        assert_eq!(frei["rt60"], json!(0.0));
        assert_eq!(frei["direktes"], json!(1.0));
        assert_eq!(frei["hf"], json!(1.0));
        assert_eq!(frei["pol"], json!(1.0));
        assert_eq!(frei["blockiert"], json!(false));

        // Halle ueber dem Ohr: rt60 3.2, Anteil = Zonen-Anteil (Tauch-Faktor 1).
        let halle = lage_werk(&json!({
            "quelle": [3.0, 0.0],
            "zonen": [{ "pos": [0.0, 0.0], "radius": 10.0, "preset": "halle", "anteil": 0.4 }]
        }))
        .unwrap();
        assert_eq!(halle["zone"], json!(0));
        assert_eq!(halle["rt60"], json!(3.2));
        assert_eq!(halle["anteil"], json!(0.4));

        // Wand zwischen Hoerer und Quelle: blockiert, das Helle stirbt zuerst.
        let wand = lage_werk(&json!({
            "quelle": [10.0, 0.0],
            "waende": [{ "pos": [5.0, 0.0], "radius": 2.0, "dichte": 1.0 }]
        }))
        .unwrap();
        assert_eq!(wand["blockiert"], json!(true));
        assert!(wand["sehn"].as_f64().unwrap() > 3.9);
        assert!(wand["hf"].as_f64().unwrap() < wand["direktes"].as_f64().unwrap());

        // Tauchgang: Pegel und Pol fallen mit der Tiefe, die Oberflaeche hebt den Hall.
        let nass = lage_werk(&json!({
            "quelle": [3.0, 0.0],
            "tiefe": 2.0,
            "zonen": [{ "pos": [0.0, 0.0], "radius": 10.0, "preset": "kammer", "anteil": 0.6 }]
        }))
        .unwrap();
        assert_eq!(nass["tauch"]["pegel"], json!(0.7692));
        assert_eq!(nass["tauch"]["pol"], json!(0.25));
        assert_eq!(nass["tauch"]["nass"], json!(1.6667));
        assert_eq!(nass["anteil"], json!(1.0)); // 0.6 * 1.6667, gesaettigt
        assert_eq!(nass["direktes"], json!(0.7692));
        assert_eq!(nass["rt60"], json!(0.6));
    }

    #[test]
    fn betten_nennen_vier_basen_und_bett_zerlegt() {
        let liste = betten_werk(&json!({})).unwrap();
        assert_eq!(liste["anzahl"], json!(4));
        let namen: Vec<&str> = liste["betten"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| b["name"].as_str().unwrap())
            .collect();
        assert_eq!(namen, vec!["stereo", "binaural", "surround51", "foa2d"]);

        // Exakt auf dem rechten Sprecher des 5.1-Betts: der traegt allein
        // (derselbe Punktort, den re-audio in seinen Unit-Toeren naegelt).
        let rechts = bett_werk(&json!({
            "bett": "surround51", "seite": 0.5, "vorne": 0.8660254
        }))
        .unwrap();
        assert_eq!(rechts["kanalanzahl"], json!(6));
        assert!(rechts["vbap"][1].as_f64().unwrap() > 0.999);
        // Summe der Quadrate = konstante Leistung.
        let leistung: f64 = rechts["vbap"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g.as_f64().unwrap() * g.as_f64().unwrap())
            .sum();
        assert!((leistung - 1.0).abs() < 0.01, "VBAP-Leistung {leistung}");

        // FOA: W traegt den Gewinn, X folgt der Seite mit Wurzel 2; die
        // Rueckgewinnung legt den Gewinn auf beide Hoerer.
        let foa = bett_werk(&json!({ "bett": "foa2d", "seite": 1.0, "vorne": 0.0, "gewinn": 2.0 }))
            .unwrap();
        assert_eq!(foa["kanalanzahl"], json!(3));
        assert_eq!(foa["foa"][0], json!(2.0));
        assert_eq!(foa["foa"][1], json!(2.8284));
        assert_eq!(foa["foa_hoerer"], json!([4.0, 0.0]));
        let bip =
            bett_werk(&json!({ "bett": "binaural", "seite": -1.0, "vorne": 0.0, "rate": 48000.0 }))
                .unwrap();
        assert_eq!(bip["binaural"]["ferne_seite"], json!("rechts"));
        assert_eq!(bip["binaural"]["versatz_samples"], json!(43.2));
        assert_eq!(bip["binaural"]["kopfschatten"], json!(0.4));

        // Jeder gelistete Name ist eine gueltige Eingabe.
        for n in namen {
            assert!(
                bett_werk(&json!({ "bett": n, "seite": 0.0, "vorne": 1.0 })).is_ok(),
                "Bett {n} muss durchgehen"
            );
        }
    }

    #[test]
    fn hall_weicht_presets_und_senken() {
        let vorrat = hall_werk(&json!({})).unwrap();
        assert_eq!(vorrat["anzahl"], json!(3));
        let zeiten: Vec<f64> = vorrat["presets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["rt60"].as_f64().unwrap())
            .collect();
        assert_eq!(zeiten, vec![0.6, 3.2, 0.25]);

        // Ohne Faehigkeit: offene Kette mit abgeleiteter Zeit.
        let offen = hall_werk(&json!({ "preset": "Halle" })).unwrap();
        assert_eq!(offen["weg"], json!("offene-kette"));
        assert_eq!(offen["rt60"], json!(3.2));
        assert_eq!(offen["preset"]["vorlauf_ms"], json!(40.0));

        // Mit EAX-Senke: das Preset geht nach aussen, die Zeit bleibt dieselbe.
        let eax = hall_werk(&json!({ "preset": "kabine", "eax": true })).unwrap();
        assert_eq!(eax["weg"], json!("eax-senke"));
        assert_eq!(eax["rt60"], json!(0.25));
    }

    #[test]
    fn boese_argumente_paniken_nicht() {
        // Fehlende, falsche und uebergrosse Gaben: ueberall saubere Absage.
        assert!(ort_werk(&json!({})).is_err()); // 'quelle' fehlt
        assert!(ort_werk(&json!({ "quelle": [1.0] })).is_err()); // falsche Laenge
        assert!(ort_werk(&json!({ "quelle": ["a", "b"] })).is_err()); // keine Zahlen
        assert!(ort_werk(&json!({ "quelle": [null, 1e18] })).is_err()); // kein Element-Zahlenpaar
        assert!(ort_werk(&json!({ "quelle": [0.0, 2.0], "bezug": true, "horizont": "x" })).is_ok()); // Vorgaben tragen
        assert!(lage_werk(&json!({ "quelle": [0.0, 0.0], "waende": "keine Liste" })).is_err());
        assert!(lage_werk(&json!({
            "quelle": [0.0, 0.0],
            "zonen": [{ "pos": [0.0, 0.0], "radius": 1.0, "preset": "dom" }]
        }))
        .is_err()); // unbekanntes Preset
        assert!(lage_werk(&json!({
            "quelle": [0.0, 0.0],
            "zonen": [{ "pos": [0.0, 0.0], "radius": "b", "preset": "kammer" }]
        }))
        .is_err()); // radius keine Zahl
        assert!(lage_werk(&json!({ "quelle": [0.0, 0.0], "tiefe": -5.0 })).is_ok()); // geklemmt
        assert!(bett_werk(&json!({ "bett": "atmos", "seite": 0.0, "vorne": 1.0 })).is_err());
        assert!(bett_werk(&json!({ "bett": "stereo" })).is_err()); // Richtung fehlt
        assert!(bett_werk(
            &json!({ "bett": "foa2d", "seite": 1e18, "vorne": -1e18, "rate": 1e18 })
        )
        .is_ok()); // klemmt, statt zu paniken
        assert!(hall_werk(&json!({ "preset": 7 })).is_err());
        assert!(hall_werk(&json!({ "preset": "kammer", "eax": "ja" })).is_ok());
        // bool-Vorgabe
    }
}
