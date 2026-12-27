//! Glanz-Türen — der Screen-Space-Abschnitt wird adressierbar
//! (M18, Kiste 3: „Screen-Space-Reflexionen und -Beleuchtung samt
//! weicher Umgebungsverdeckungs-Stufe").
//!
//! Die Kerne liegen in [`re_render::glanz`]: `spiegelung` (der
//! Reflexionsmarsch durchs Projektionsbild), `ausleuchtung` (derselbe
//! Tritt als eine Abstrahlung Screen-Space-GI) und `dmpfen` (die
//! weiche Umgebungsverdeckung als Scheiben-Taster) — jeder Zug
//! Zug-für-Zug gespiegelt in `re-wgpu/glanz.wgsl` (`cs_glantz`,
//! `cs_daempfen`). Diese Kiste legt die Ansprache darauf:
//!
//! * `glanz.stufe` — die Treppen-Regel: voller Marsch auf dem
//!   Desktop, Streuung plus Dämpfung bis ein Megapixel im Browser,
//!   sonst nur die Dämpfung als Boden;
//! * `glanz.kabinett` — die Referenz-Szene (Boden und Kugel,
//!   analytisch) als gültiges Echo mit Anteilen und Stempel;
//! * `glanz.spiegel` / `glanz.streu` — Spiegelung und Streuung auf
//!   dem Kabinett, die Streuung meldet ihr Energie-Verhältnis zur
//!   Spiegelung;
//! * `glanz.dampf` — die Dämpfung auf dem Tiefenfeld, offen über dem
//!   Himmel, gemindert am Kugelfuß.
//!
//! Wie das Meer und der Nebel sind alle fünf Türen zustandslos:
//! zweimal gleiche Parameter, zweimal bitgleiche Welt. Die f64 der
//! JSON-Welt fallen für die Kern-Spur zu f32 — dieselbe Rundung,
//! dieselbe Tür.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_render::glanz::{
    ausleuchtung, dmpfen, kabinett, spiegelung, stufe_fuer, Dmpfung, Glanz, Szenefeld,
};
use serde_json::{json, Value};

use crate::flachwasser::zahl;
use crate::meer::stempel;
use crate::pcg::hex16;

// ── Helfer ────────────────────────────────────────────────────────────

/// Ein logischer Schalter mit Vorgabe.
fn schalter(args: &Value, name: &str, vorgabe: bool) -> Result<bool, String> {
    match args.get(name) {
        None | Some(Value::Null) => Ok(vorgabe),
        Some(v) => v
            .as_bool()
            .ok_or_else(|| format!("glanz: '{name}' kein logischer Wert")),
    }
}

/// Ein Schirm mit Kamera-Maßen: breit/hoch (8..=512), nah/fern,
/// `tangens` als vorbereitetes Wort, Format — der Kern gültet nach.
fn schirm_aus(args: &Value) -> Result<(u32, u32), String> {
    let breit = zahl(args, "breit", 48.0)?;
    let hohe = zahl(args, "hoch", 32.0)?;
    if !(8.0..=512.0).contains(&breit) || !(8.0..=512.0).contains(&hohe) {
        return Err("glanz: 'breit' und 'hoch' müssen zwischen 8 und 512 liegen".into());
    }
    Ok((breit as u32, hohe as u32))
}

/// Der Marsch-Regler aus der Anfrage — Szene und Tritte in einem Guß;
/// die Güteprüfung übernimmt [`Glanz::pruefen`] an der Kernschwelle.
fn regler_aus(args: &Value) -> Result<Glanz, String> {
    let (breit, hohe) = schirm_aus(args)?;
    let g = Glanz {
        breit,
        hohe,
        nah: zahl(args, "nah", 0.1)? as f32,
        fern: zahl(args, "fern", 100.0)? as f32,
        tangens: zahl(args, "tangens", 0.5774)? as f32,
        format: zahl(args, "format", 1.5)? as f32,
        schritte: zahl(args, "schritte", 32.0)? as u32,
        weite: zahl(args, "weite", 30.0)? as f32,
        dicke: zahl(args, "dicke", 0.3)? as f32,
    };
    g.pruefen()?;
    Ok(g)
}

/// Das Kabinett zum Regler — jede Tür malt auf derselben Szene.
fn szene_aus(g: &Glanz) -> Szenefeld {
    kabinett(g.breit, g.hohe, g.nah, g.fern, g.tangens, g.format)
}

/// Die Dämpfungs-Regler aus der Anfrage (teilt die Schirm-Maße).
fn dmpfer_aus(args: &Value) -> Result<Dmpfung, String> {
    let (breit, hohe) = schirm_aus(args)?;
    let d = Dmpfung {
        breit,
        hohe,
        nah: zahl(args, "nah", 0.1)? as f32,
        fern: zahl(args, "fern", 100.0)? as f32,
        tangens: zahl(args, "tangens", 0.5774)? as f32,
        format: zahl(args, "format", 1.5)? as f32,
        radius: zahl(args, "radius", 0.8)? as f32,
        stiche: zahl(args, "stiche", 16.0)? as u32,
        staerke: zahl(args, "staerke", 1.0)? as f32,
        samen: zahl(args, "samen", 11.0)? as u32,
    };
    d.pruefen()?;
    Ok(d)
}

/// Eine horizontale Tastung: 16 Proben über eine Zeile — kompakte
/// Handschrift des Schirms (dieselbe Sitte wie `nebel.godrays`).
fn streife(feld: &[f32], breit: u32, y: u32) -> Vec<f32> {
    (0..16u32)
        .map(|i| {
            let x = if breit > 1 { (i * (breit - 1)) / 15 } else { 0 };
            feld[(y * breit + x) as usize]
        })
        .collect()
}

/// Quersummen-Verdichtung eines RGB-Schirms: Mittel, Größter und die
/// Streife der unteren Zeile — der Stempel hängt an diesen Worten.
fn verdichte(rgb: &[[f32; 3]], g: &Glanz) -> (f64, f64, Vec<f32>) {
    let n = rgb.len();
    let summe: f64 = rgb.iter().map(|c| (c[0] + c[1] + c[2]) as f64).sum();
    let mittel = summe / (3 * n) as f64;
    let groesster = rgb
        .iter()
        .flat_map(|c| c.iter().copied())
        .fold(0.0f32, f32::max);
    let mut kanaele = vec![0.0f32; n];
    for (slot, c) in kanaele.iter_mut().zip(rgb) {
        *slot = (c[0] + c[1] + c[2]) / 3.0;
    }
    (
        mittel,
        groesster as f64,
        streife(&kanaele, g.breit, g.hohe - 2),
    )
}

// ── Die fünf Türen (Werks) ────────────────────────────────────────────

/// `glanz.stufe` — die Treppen-Regel als Antwort.
fn stufe_werk(args: &Value) -> Result<Value, String> {
    let browser = schalter(args, "browser", false)?;
    let breit = zahl(args, "breit", 1920.0)?;
    let hohe = zahl(args, "hoch", 1080.0)?;
    if !breit.is_finite() || !hohe.is_finite() || breit < 1.0 || breit > 1_000_000.0 {
        return Err("glanz: 'breit' muss zwischen 1 und 1000000 liegen".into());
    }
    if hohe < 1.0 || hohe > 1_000_000.0 {
        return Err("glanz: 'hoch' muss zwischen 1 und 1000000 liegen".into());
    }
    let stufe = stufe_fuer(browser, breit as u32, hohe as u32);
    let pixel = breit as u64 * hohe as u64;
    Ok(json!({
        "stufe": stufe.name(),
        "spiegelung": stufe.spiegelung_an(),
        "streuung": stufe.streuung_an(),
        "dmpfung": stufe.dmpfung_an(),
        "pixel": pixel,
        "stempel": hex16(stempel(&[
            pixel as f64,
            stufe.spiegelung_an() as u8 as f64,
            stufe.streuung_an() as u8 as f64,
        ])),
    }))
}

/// `glanz.kabinett` — die Referenz-Szene gültig echoen.
fn kabinett_werk(args: &Value) -> Result<Value, String> {
    let g = regler_aus(args)?;
    let feld = szene_aus(&g);
    let n = feld.tiefe.len();
    let (mut himmel, mut kugel, mut boden) = (0u64, 0u64, 0u64);
    let mut summe_tiefe = 0.0f64;
    for k in 0..n {
        summe_tiefe += feld.tiefe[k] as f64;
        if feld.tiefe[k] >= 1.0 {
            himmel += 1;
        } else if feld.farbe[k] == [0.8, 0.25, 0.15] {
            kugel += 1;
        } else {
            boden += 1;
        }
    }
    Ok(json!({
        "schirm": [g.breit, g.hohe],
        "anteile": {
            "himmel": himmel as f64 / n as f64,
            "kugel": kugel as f64 / n as f64,
            "boden": boden as f64 / n as f64,
        },
        "stempel": hex16(stempel(&[
            summe_tiefe,
            himmel as f64,
            kugel as f64,
            boden as f64,
        ])),
    }))
}

/// `glanz.spiegel` — der Reflexionsmarsch durchs Kabinett.
fn spiegel_werk(args: &Value) -> Result<Value, String> {
    let g = regler_aus(args)?;
    let feld = szene_aus(&g);
    let aus = spiegelung(&feld, &g)?;
    let (mittel, groesster, streife) = verdichte(&aus, &g);
    let mut werte = vec![mittel, groesster];
    werte.extend(streife.iter().map(|v| *v as f64));
    Ok(json!({
        "schirm": [g.breit, g.hohe],
        "schritte": g.schritte,
        "weite": g.weite,
        "dicke": g.dicke,
        "mittel": mittel,
        "groesster": groesster,
        "streife": streife,
        "stempel": hex16(stempel(&werte)),
    }))
}

/// `glanz.streu` — dieselbe Spur mit Spreizung; das Verhältnis zur
/// Spiegelung ist die Streuungs-Post (eine Abstrahlung, halbiert).
fn streu_werk(args: &Value) -> Result<Value, String> {
    let g = regler_aus(args)?;
    let spreizung = zahl(args, "spreizung", 0.6)? as f32;
    let samen = zahl(args, "samen", 7.0)? as u32;
    let feld = szene_aus(&g);
    let streu = ausleuchtung(&feld, &g, spreizung, samen)?;
    let spiegel = spiegelung(&feld, &g)?;
    let summe = |v: &[[f32; 3]]| -> f64 { v.iter().map(|c| (c[0] + c[1] + c[2]) as f64).sum() };
    let (a, b) = (summe(&spiegel), summe(&streu));
    let verhaeltnis = if a > 1e-9 { b / a } else { 0.0 };
    let (mittel, groesster, streife) = verdichte(&streu, &g);
    let mut werte = vec![mittel, groesster, verhaeltnis];
    werte.extend(streife.iter().map(|v| *v as f64));
    Ok(json!({
        "schirm": [g.breit, g.hohe],
        "spreizung": spreizung,
        "samen": samen,
        "mittel": mittel,
        "groesster": groesster,
        "verhaeltnis": verhaeltnis,
        "streife": streife,
        "stempel": hex16(stempel(&werte)),
    }))
}

/// `glanz.dampf` — die weiche Umgebungsverdeckung auf dem Tiefenfeld.
fn dampf_werk(args: &Value) -> Result<Value, String> {
    let d = dmpfer_aus(args)?;
    let szene = kabinett(d.breit, d.hohe, d.nah, d.fern, d.tangens, d.format);
    let ao = dmpfen(&szene.tiefe, &d)?;
    let n = ao.len();
    let mittel = ao.iter().map(|v| *v as f64).sum::<f64>() / n as f64;
    let kleinster = ao.iter().fold(1.0f32, |a, v| a.min(*v));
    let mut werte = vec![mittel, kleinster as f64];
    werte.extend(streife(&ao, d.breit, d.hohe - 2).iter().map(|v| *v as f64));
    Ok(json!({
        "schirm": [d.breit, d.hohe],
        "radius": d.radius,
        "stiche": d.stiche,
        "staerke": d.staerke,
        "samen": d.samen,
        "mittel": mittel,
        "kleinster": kleinster,
        "streife": streife(&ao, d.breit, d.hohe - 2),
        "stempel": hex16(stempel(&werte)),
    }))
}

// ── Türen an die Naht ─────────────────────────────────────────────────

/// Hängt den Glanz an die Naht — fünf Türen unter `glanz.`, alle
/// zustandslos, alle Zwillinge bitgleich.
pub fn register_glanz_tools(seam: &mut Seam) {
    let schirm_schema = json!({ "typ": "object", "felder": {
        "breit": { "typ": "number" },
        "hoch": { "typ": "number" },
        "nah": { "typ": "number" },
        "fern": { "typ": "number" },
        "tangens": { "typ": "number" },
        "format": { "typ": "number" }
    } });
    seam.register(
        ToolSpec::new(
            "glanz.stufe",
            "Die Treppen-Regel des Screen-Space-Glanzes (M18 Kiste 3): 'browser' (Vorgabe false) samt Schirmmass 'breit'/'hoch' (1..=1e6, Vorgaben 1920/1080) — meldet 'stufe' (voll | halb | boden) nebst den Schaltern 'spiegelung' (voller Reflexionsmarsch, nur Desktop), 'streuung' (Screen-Space-GI bis ein Megapixel im Browser) und 'dmpfung' (traegt jede Stufe — der Boden braucht allein das Tiefenfeld) samt 'pixel' und 'stempel' — reine Ganzzahl-Arithmetik, zweimal gleiche Knöpfe, zweimal bitgleich dieselbe Stufe",
            json!({ "typ": "object", "felder": {
                "browser": { "typ": "boolean" },
                "breit": { "typ": "number" },
                "hoch": { "typ": "number" }
            } }),
        ),
        |args| stufe_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "glanz.kabinett",
            "Die Referenz-Szene gueltig echoen (M18 Kiste 3): Boden auf -1.5 m und Kugel (Radius 2, Mittelpunkt 0/0.2/-6), analytisch in Sichtkoordinaten — Schirm 'breit'/'hoch' (8..=512, Vorgaben 48/32), 'nah' (0.01..=10), 'fern' (50..=100000, mindestens 10 x nah), halbe Oeffnung als Wort 'tangens' = tan(fovy/2) (0.1..=5) und Seitenverhaeltnis 'format' (0.2..=5) — meldet 'anteile' (himmel/kugel/boden) ueber dem Tiefenfeld samt 'stempel'; dieselbe Szene betreten Spiegel, Streuung und Daempfung, zustandslos wie das Meer",
            schirm_schema.clone(),
        ),
        |args| kabinett_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "glanz.spiegel",
            "Screen-Space-Reflexion durchs Kabinett (M18 Kiste 3, Zug-fuer-Zug-Spiegel `cs_glantz`): Schirm und Kamera wie bei `glanz.kabinett`, dazu Marsch 'schritte' (4..=64), 'weite' (0.5..=1000 m) und Treffer-'dicke' (0.01..=10 m) — meldet 'mittel', 'groesster' und die 16er-'streife' ueber der zweitletzten Zeile samt 'stempel'; der Marsch tritt durchs Projektionsbild (naechster Texel, binere Nachlesung, Winkel-, Rand- und Abstandsblende) in festgelegter f32-Spur, zweimal gleiche Parameter, zweimal bitgleich",
            {
                let mut s = schirm_schema.as_object().unwrap().clone();
                s.insert("schritte".into(), json!({ "typ": "number" }));
                s.insert("weite".into(), json!({ "typ": "number" }));
                s.insert("dicke".into(), json!({ "typ": "number" }));
                json!({ "typ": "object", "felder": s })
            },
        ),
        |args| spiegel_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "glanz.streu",
            "Screen-Space-Beleuchtung: derselbe Marsch mit Spreizung als eine Abstrahlung (M18 Kiste 3) — Parameter wie `glanz.spiegel`, dazu Streu-'spreizung' (0..=1, Vorgabe 0.6) und PCG-'samen' (Vorgabe 7) — meldet 'mittel', 'groesster', die 'streife' samt 'stempel' und das 'verhaeltnis' der Streuungsenergie zur Spiegelung (eine Abstrahlung, Gewicht halbiert, darum unter eins); die Kette ist eine bitexakte u32-PCG, Zug-fuer-Zug in `cs_glantz` gespiegelt, zweimal gleiche Parameter, zweimal bitgleich",
            {
                let mut s = schirm_schema.as_object().unwrap().clone();
                s.insert("schritte".into(), json!({ "typ": "number" }));
                s.insert("weite".into(), json!({ "typ": "number" }));
                s.insert("spreizung".into(), json!({ "typ": "number" }));
                s.insert("samen".into(), json!({ "typ": "number" }));
                json!({ "typ": "object", "felder": s })
            },
        ),
        |args| streu_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "glanz.dampf",
            "Weiche Umgebungsverdeckung auf dem Tiefenfeld (M18 Kiste 3, Zug-fuer-Zug-Spiegel `cs_daempfen`): Schirm und Kamera wie bei `glanz.kabinett` ohne Marsch-Knöpfe, dazu Scheiben-'radius' (0.05..=50 m), 'stiche' (1..=32, Vorgaben 16), 'staerke' (0..=2) und PCG-'samen' (Vorgabe 11) — meldet 'mittel', 'kleinster' und die 'streife' samt 'stempel'; kein einziger Transzendenter-Tritt (nur round, min, max und eine Zweierpotenz-Teilung), Himmel bleibt offen, am Kugelfuß knickt die Kurve, zweimal gleiche Parameter, zweimal bitgleich",
            {
                let mut s = schirm_schema.as_object().unwrap().clone();
                s.insert("radius".into(), json!({ "typ": "number" }));
                s.insert("stiche".into(), json!({ "typ": "number" }));
                s.insert("staerke".into(), json!({ "typ": "number" }));
                s.insert("samen".into(), json!({ "typ": "number" }));
                json!({ "typ": "object", "felder": s })
            },
        ),
        |args| dampf_werk(&args),
    );
}

/// Der Deskriptor der Glanz-Stufe: alle Türen unter `glanz.`.
pub fn glanz_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-glanz".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "glanz.".into(),
        summary: "Glanz-Türen des Screen-Space-Abschnitts: Treppen-Regel (voller \
                  Marsch / Streuung bis ein Megapixel / Dämpfungs-Boden), das \
                  Kabinett als gültige Referenz-Szene, Reflexionsmarsch und \
                  Streuung mit Energie-Verhältnis und die weiche \
                  Umgebungsverdeckung — zustandslos, bitstabil, Zug-für-Zug \
                  gespiegelt auf der GPU"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `glanz.*`-Türen. Reine
/// Rechnungen ohne eigenen Zustand — die Szene lebt in der Anfrage.
pub struct GlanzPlugin {
    desc: PluginDescriptor,
}

impl GlanzPlugin {
    pub fn new() -> Self {
        Self {
            desc: glanz_descriptor(),
        }
    }
}

impl Default for GlanzPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for GlanzPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_glanz_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn zweimal(f: &dyn Fn(&Value) -> Result<Value, String>, args: &Value) -> Value {
        let a = f(args).expect("erster Ruf");
        let b = f(args).expect("zweiter Ruf");
        assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren");
        a
    }

    #[test]
    fn zwillinge_bitgleich() {
        zweimal(
            &stufe_werk,
            &json!({ "browser": true, "breit": 1280, "hoch": 720 }),
        );
        zweimal(&kabinett_werk, &json!({ "breit": 40, "hoch": 28 }));
        zweimal(&spiegel_werk, &json!({ "schritte": 16, "weite": 20.0 }));
        zweimal(&streu_werk, &json!({ "spreizung": 0.4, "samen": 99 }));
        zweimal(&dampf_werk, &json!({ "radius": 1.2, "stiche": 8 }));
    }

    #[test]
    fn hueter_wehren_unfug() {
        assert!(stufe_werk(&json!({ "breit": 0.0 })).is_err());
        assert!(kabinett_werk(&json!({ "breit": 4.0 })).is_err());
        assert!(kabinett_werk(&json!({ "breit": 999.0 })).is_err());
        assert!(spiegel_werk(&json!({ "schritte": 2 })).is_err());
        assert!(spiegel_werk(&json!({ "weite": 0.2 })).is_err());
        assert!(streu_werk(&json!({ "spreizung": 1.5 })).is_err());
        assert!(dampf_werk(&json!({ "stiche": 33 })).is_err());
        assert!(dampf_werk(&json!({ "staerke": 3.0 })).is_err());
        assert!(stufe_werk(&json!({ "browser": "ja" })).is_err());
    }

    #[test]
    fn treppe_und_szene_lesen_wahr() {
        let desktop = stufe_werk(&json!({})).unwrap();
        assert_eq!(desktop["stufe"], "voll");
        assert_eq!(desktop["spiegelung"], true);
        let browser = stufe_werk(&json!({ "browser": true, "breit": 1280, "hoch": 720 })).unwrap();
        assert_eq!(browser["stufe"], "halb");
        assert_eq!(browser["spiegelung"], false);
        assert_eq!(browser["streuung"], true);
        let boden = stufe_werk(&json!({ "browser": true, "breit": 3840, "hoch": 2160 })).unwrap();
        assert_eq!(boden["stufe"], "boden");
        assert_eq!(boden["streuung"], false);
        assert_eq!(boden["dmpfung"], true);
        // Das Kabinett steht: Himmel oben, Kugel und Boden darunter.
        let kab = kabinett_werk(&json!({})).unwrap();
        let a = &kab["anteile"];
        assert!(a["himmel"].as_f64().unwrap() > 0.1);
        assert!(a["kugel"].as_f64().unwrap() > 0.05);
        assert!(a["boden"].as_f64().unwrap() > 0.1);
        let summe: f64 = a
            .as_object()
            .unwrap()
            .values()
            .map(|v| v.as_f64().unwrap())
            .sum();
        assert!(
            (summe - 1.0).abs() < 1e-6,
            "Anteile summieren nicht: {summe}"
        );
    }

    #[test]
    fn spiegel_streu_und_dampf_auf_einer_szene() {
        // Der Boden spiegelt die Kugel, die Streuung bleibt unter der
        // Spiegelung, und die Dämpfung knickt am Kugelfuß.
        let sp = spiegel_werk(&json!({})).unwrap();
        assert!(
            sp["groesster"].as_f64().unwrap() > 0.05,
            "Boden spiegelt nicht: {sp}"
        );
        let st = streu_werk(&json!({})).unwrap();
        let v = st["verhaeltnis"].as_f64().unwrap();
        assert!(
            v > 0.0 && v < 1.0,
            "Streuung nicht unter der Spiegelung: {v}"
        );
        let d = dampf_werk(&json!({})).unwrap();
        assert!(
            d["kleinster"].as_f64().unwrap() < 0.95,
            "keine Dämpfung: {d}"
        );
        // Zwilling über die Tür: gleiche Parameter, gleiches Wort.
        let d2 = dampf_werk(&json!({})).unwrap();
        assert_eq!(d["stempel"], d2["stempel"]);
    }

    #[test]
    fn goldstempel_sitzen() {
        // Die genagelten Stempel der drei Beweis-Rufe (2026-12-17,
        // x86_64): ändert sich ein Wort, meldet das Tor Alarm.
        let stufe = stufe_werk(&json!({ "browser": true, "breit": 1920, "hoch": 1080 })).unwrap();
        assert_eq!(stufe["stempel"], "1494f5f5db5df6d1");
        let spiegel = spiegel_werk(&json!({})).unwrap();
        assert_eq!(spiegel["stempel"], "c0f82335b344a19a");
        let dampf = dampf_werk(&json!({ "radius": 1.0, "stiche": 12 })).unwrap();
        assert_eq!(dampf["stempel"], "be4f140777326144");
    }
}
