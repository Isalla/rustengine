//! Film-Türen — die Nach-Kette wird adressierbar
//! (M18, Kiste 6: „The film kit on the post chain: bloom first, then
//! depth of field and motion blur, vignette/grain/edge tints — plus
//! an FXAA-class web floor").
//!
//! Der Kern liegt in [`re_render::film`]: fünf Pixel-Pässe über einem
//! [`re_render::film::Bild`] und die Treppe [`re_render::film::
//! stufe_fuer`]. Alle Pässe haben in `re-wgpu/film.wgsl` (`FilmGpu`)
//! einen Zug-für-Zug-Spiegel; diese Türen rechnet der Kern vor, damit
//! Agent und Maus dieselbe Zelle lesen wie das Parity-Tor.
//!
//! * `film.stufe` — die Treppe: Desktop volles Kästchen ohne FXAA,
//!   Browser schmaler Bloom mit Boden; `geteilt` bezeugt den einen
//!   Kernel für beide Baustufen;
//! * `film.bloom` — der Leuchtpaß und sein Zeltkreuz auf dem
//!   Nachtgrund: Energiezuwachs, gewachsene und heilige Texel;
//! * `film.schaerfe` — Tiefenunschärfe auf der Tiefenrampe: wie viel
//!   Rundung, wie viel Fokalebene bleibt bitgleich;
//! * `film.zug` — Bewegungsunschärfe an der Scherung: Kantenverlust
//!   in x, unangetastete Ruhelage-Zeile;
//! * `film.korn` — der Kantenauftritt: Vignettierungsfaktor,
//!   Kornwörter, Heller/Dunkler-Bilanz;
//! * `film.fxaa` — der Boden: Kantenzahl und Zwischenwerte vor und
//!   nach dem Pass, unberührte Texel als Durchgriff-Beweis.
//!
//! Alle sechs Türen sind zustandslos: zweimal gleiche Parameter,
//! zweimal bitgleiche Welt. Jeder Paß ist reine Arithmetik — kein
//! Transzendenter verfälscht einen Stempel.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_render::film::{
    bloom, fxaa, kantig, korn_wert, luma, nachtgrund, rand, schergesch, stufe_fuer, tiefenrampe,
    treppenbild, unschaerfe, zug, zwischen, Bild,
};
use serde_json::{json, Value};

use crate::flachwasser::zahl;
use crate::meer::stempel;
use crate::pcg::hex16;

// ── Helfer ────────────────────────────────────────────────────────────

/// Eine ganze Zahl mit Vorgabe und Hüterbereich.
fn ganzzahl(args: &Value, name: &str, vorgabe: f64, lo: f64, hi: f64) -> Result<u32, String> {
    let v = zahl(args, name, vorgabe)?;
    if !v.is_finite() || v.fract() != 0.0 || v < lo || v > hi {
        return Err(format!(
            "film: '{name}' muss eine ganze Zahl zwischen {lo:.0} und {hi:.0} sein"
        ));
    }
    Ok(v as u32)
}

/// Eine Zahl mit Hüterbereich.
fn bereich(args: &Value, name: &str, vorgabe: f64, lo: f64, hi: f64) -> Result<f64, String> {
    let v = zahl(args, name, vorgabe)?;
    if !v.is_finite() || v < lo || v > hi {
        return Err(format!("film: '{name}' muss zwischen {lo} und {hi} liegen"));
    }
    Ok(v)
}

/// Summen-Luma — die Bildenergie.
fn energie(b: &Bild) -> f64 {
    b.texel.iter().map(|c| luma(*c) as f64).sum()
}

/// Kantenpaare nur entlang x (waagrechte Nachbarschaft).
/// Wie viele Texel bitgleich blieben?
fn heilig(a: &Bild, b: &Bild) -> usize {
    a.texel.iter().zip(&b.texel).filter(|(x, y)| x == y).count()
}

/// Kantenpaare nur entlang x: bei der Scherung ist das die Achse,
/// deren Kontrast der Zug-Pass messbar mindern muss.
fn kante_x(b: &Bild) -> usize {
    let mut n = 0;
    for y in 0..b.hohe {
        for x in 1..b.breite {
            let d = luma(b.texel[b.index(x, y)]) - luma(b.texel[b.index(x - 1, y)]);
            if d.abs() > 0.5 {
                n += 1;
            }
        }
    }
    n
}

// ── Die sechs Türen (Werks) ───────────────────────────────────────────

/// `film.stufe` — die Treppe des Film-Kästchens.
fn stufe_werk(args: &Value) -> Result<Value, String> {
    let browser = ganzzahl(args, "browser", 0.0, 0.0, 1.0)? == 1;
    let s = stufe_fuer(browser);
    Ok(json!({
        "browser": browser,
        "bloom_rand": s.bloom_rand,
        "halb_aufloesung": s.halb_aufloesung,
        "schaerfe_an": s.schaerfe_an,
        "zug_an": s.zug_an,
        "korn_an": s.korn_an,
        "fxaa_an": s.fxaa_an,
        "geteilt": true,
        "stempel": hex16(stempel(&[
            browser as u8 as f64,
            s.bloom_rand as f64,
            s.halb_aufloesung as u8 as f64,
            s.schaerfe_an as u8 as f64,
            s.zug_an as u8 as f64,
            s.korn_an as u8 as f64,
            s.fxaa_an as u8 as f64,
        ])),
    }))
}

/// `film.bloom` — Leuchtpaß und Zeltkreuz auf dem Nachtgrund.
fn bloom_werk(args: &Value) -> Result<Value, String> {
    let schwelle = bereich(args, "schwelle", 1.0, 0.05, 10.0)? as f32;
    let rand = ganzzahl(args, "rand", 5.0, 1.0, 8.0)?;
    let staeke = bereich(args, "staeke", 1.0, 0.0, 4.0)? as f32;
    let b = nachtgrund();
    let v = bloom(&b, schwelle, rand, staeke)?;
    let gewachsene = b
        .texel
        .iter()
        .zip(&v.texel)
        .filter(|(x, y)| y[0] > x[0] || y[1] > x[1] || y[2] > x[2])
        .count();
    Ok(json!({
        "schwelle": schwelle,
        "rand": rand,
        "staeke": staeke,
        "energie_vor": energie(&b),
        "energie_nach": energie(&v),
        "hellste": v.texel.iter().map(|c| luma(*c) as f64).fold(f64::MIN, f64::max),
        "gewachsene": gewachsene,
        "heilig": heilig(&b, &v),
        "texel": b.texel.len(),
        "stempel": hex16(stempel(&[
            schwelle as f64,
            rand as f64,
            staeke as f64,
            energie(&v),
            gewachsene as f64,
            heilig(&b, &v) as f64,
        ])),
    }))
}

/// `film.schaerfe` — Tiefenunschärfe auf der Rampe.
fn schaerfe_werk(args: &Value) -> Result<Value, String> {
    let fokus = bereich(args, "fokus", 0.5, 0.0, 1.0)? as f32;
    let skala = bereich(args, "skala", 4.0, 0.0, 16.0)? as f32;
    let max_rand = ganzzahl(args, "max", 3.0, 0.0, 8.0)?;
    let b = nachtgrund();
    let t = tiefenrampe(&b);
    let v = unschaerfe(&b, &t, fokus, skala, max_rand)?;
    let gerundet = b.texel.iter().zip(&v.texel).filter(|(x, y)| x != y).count();
    Ok(json!({
        "fokus": fokus,
        "skala": skala,
        "max_rand": max_rand,
        "gerundet": gerundet,
        "heilig": heilig(&b, &v),
        "kantig_vor": kantig(&b, 0.5),
        "kantig_nach": kantig(&v, 0.5),
        "texel": b.texel.len(),
        "stempel": hex16(stempel(&[
            fokus as f64,
            skala as f64,
            max_rand as f64,
            gerundet as f64,
            kantig(&v, 0.5) as f64,
        ])),
    }))
}

/// `film.zug` — Bewegungsunschärfe an der Scherung.
fn zug_werk(args: &Value) -> Result<Value, String> {
    let schritte = ganzzahl(args, "schritte", 4.0, 1.0, 8.0)?;
    let staerke = bereich(args, "staerke", 1.5, 0.0, 4.0)? as f32;
    let b = nachtgrund();
    let g = schergesch(&b, staerke);
    let v = zug(&b, &g, schritte)?;
    Ok(json!({
        "schritte": schritte,
        "staerke": staerke,
        "kantig_vor": kantig(&b, 0.5),
        "kantig_nach": kantig(&v, 0.5),
        "kante_x_vor": kante_x(&b),
        "kante_x_nach": kante_x(&v),
        "heilig": heilig(&b, &v),
        "mittel_vor": energie(&b) / b.texel.len() as f64,
        "mittel_nach": energie(&v) / v.texel.len() as f64,
        "stempel": hex16(stempel(&[
            schritte as f64,
            staerke as f64,
            kante_x(&v) as f64,
            heilig(&b, &v) as f64,
            energie(&v),
        ])),
    }))
}

/// `film.korn` — Vignette, Korn, Aberration.
fn korn_werk(args: &Value) -> Result<Value, String> {
    let stoerung = bereich(args, "stoerung", 0.3, 0.0, 1.0)? as f32;
    let korn = bereich(args, "korn", 0.05, 0.0, 0.5)? as f32;
    let saat = ganzzahl(args, "saat", 7.0, 0.0, 1000000.0)?;
    let aberration = bereich(args, "aberration", 0.2, 0.0, 1.0)? as f32;
    let b = nachtgrund();
    let v = rand(&b, stoerung, korn, saat, aberration)?;
    let nur_vignette = rand(&b, stoerung, 0.0, saat, 0.0)?;
    let heller = b
        .texel
        .iter()
        .zip(&v.texel)
        .filter(|(x, y)| {
            y[0] as f64 + y[1] as f64 + y[2] as f64 > x[0] as f64 + x[1] as f64 + x[2] as f64
        })
        .count();
    let dunkler = b.texel.len() - heller;
    Ok(json!({
        "stoerung": stoerung,
        "korn": korn,
        "saat": saat,
        "aberration": aberration,
        "eckenfaktor": 1.0 - stoerung as f64,
        "ecke": luma(nur_vignette.texel[nur_vignette.index(0, 0)]) as f64,
        "korn_0_0": korn_wert(saat, 0, 0) as f64,
        "korn_1_1": korn_wert(saat, 1, 1) as f64,
        "heller": heller,
        "dunkler": dunkler,
        "stempel": hex16(stempel(&[
            stoerung as f64,
            korn as f64,
            saat as f64,
            aberration as f64,
            energie(&v),
            heller as f64,
        ])),
    }))
}

/// `film.fxaa` — der Boden der Glättungsstufe auf der Treppe.
fn fxaa_werk(_args: &Value) -> Result<Value, String> {
    let b = treppenbild();
    let v = fxaa(&b)?;
    Ok(json!({
        "kantig_vor": kantig(&b, 0.5),
        "kantig_nach": kantig(&v, 0.5),
        "zwischen_vor": zwischen(&b),
        "zwischen_nach": zwischen(&v),
        "heilig": heilig(&b, &v),
        "texel": b.texel.len(),
        "stempel": hex16(stempel(&[
            kantig(&v, 0.5) as f64,
            zwischen(&v) as f64,
            heilig(&b, &v) as f64,
            energie(&v),
        ])),
    }))
}

// ── Türen an die Naht ─────────────────────────────────────────────────

/// Hängt das Film-Kästchen an die Naht — sechs Türen unter `film.`,
/// alle zustandslos, alle Zwillinge bitgleich.
pub fn register_film_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "film.stufe",
            "Die Treppe des Film-Kaestchens (M18 Kiste 6): 'browser' (0 desktopliches Kalestchen ohne FXAA, 1 Browser mit schmalem Bloom, ohne Tiefenschaerfe und Zug, mit FXAA-Boden; Vorgabe 0) — meldet 'bloom_rand', 'halb_aufloesung', 'schaerfe_an', 'zug_an', 'korn_an', 'fxaa_an' und 'geteilt' (beide Baustufen fahren denselben Kernel, nur die Stellung unterscheidet sich) samt 'stempel'; zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": { "browser": { "typ": "number" } } }),
        ),
        |args| stufe_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "film.bloom",
            "Der Bloom auf dem Nachtgrund (M18 Kiste 6): 'schwelle' (0.05..=10, Vorgabe 1), 'rand' (1..=8 Zelt-Radius, Vorgabe 5) und 'staeke' (0..=4, Vorgabe 1) — meldet 'energie_vor' und 'energie_nach' (summierte Luma), 'hellste', 'gewachsene' und 'heilig' (bitgleich verbliebene Texel) samt 'stempel'; der Zeltkreuz ueber dem Leuchtpass ist Zug fuer Zug die Rechnung des GPU-Spiegels cs_bloomh/cs_bloomv, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "schwelle": { "typ": "number" },
                "rand": { "typ": "number" },
                "staeke": { "typ": "number" }
            } }),
        ),
        |args| bloom_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "film.schaerfe",
            "Tiefenunschaerfe auf der Rampe (M18 Kiste 6): 'fokus' (0..=1, Vorgabe 0.5), 'skala' (0..=16, Vorgabe 4) und 'max' (0..=8 Scheibenradius, Vorgabe 3) — der Kreis der Unschaerfe |tiefe-fokus|*skala, ganzzahlig abgestuft, als Kasten-Mittel; meldet 'gerundet', 'heilig' (die Fokalebene bleibt bitgleich), 'kantig_vor' und 'kantig_nach' samt 'stempel'; Zug fuer Zug die Rechnung von `cs_schaerfe`, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "fokus": { "typ": "number" },
                "skala": { "typ": "number" },
                "max": { "typ": "number" }
            } }),
        ),
        |args| schaerfe_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "film.zug",
            "Bewegungsunschaerfe an der Scherung (M18 Kiste 6): 'schritte' (1..=8 Taps, Vorgabe 4) und 'staerke' (0..=4 Scherung, Vorgabe 1.5) — gleiche schwere bilineare Taps entlang des Geschwindigkeitsfelds; meldet 'kantig_vor' und 'kantig_nach' (in x wird gemildert), 'heilig' (die Ruhelage-Zeile bleibt bitgleich) sowie 'mittel_vor' und 'mittel_nach' (Energie erhaelt sich) samt 'stempel'; Zug fuer Zug die Rechnung von `cs_zug`, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "schritte": { "typ": "number" },
                "staerke": { "typ": "number" }
            } }),
        ),
        |args| zug_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "film.korn",
            "Der Kantenauftritt (M18 Kiste 6): 'stoerung' (Vignette 0..=1, Vorgabe 0.3), 'korn' (0..=0.5, Vorgabe 0.05), 'saat' (0..=1000000, Vorgabe 7) und 'aberration' (0..=1, Vorgabe 0.2) — erst radiale Kanalverschiebung, dann Vignette, dann das deterministische Kornwort; meldet 'eckenfaktor' (1-stoerung, an der Ecke erreicht), 'ecke', die Kornwoerter 'korn_0_0' und 'korn_1_1', 'heller' und 'dunkler' samt 'stempel'; das Kornwort ist ein Ganzzahl-Hash, auf der GPU wortgleich, zweimal gleiche Parameter, zweimal bitgleich",
            json!({ "typ": "object", "felder": {
                "stoerung": { "typ": "number" },
                "korn": { "typ": "number" },
                "saat": { "typ": "number" },
                "aberration": { "typ": "number" }
            } }),
        ),
        |args| korn_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "film.fxaa",
            "Der FXAA-Boden der Glaettungsstufe (M18 Kiste 6, keine Parameter) — auf der kanonischen Schwarz-Weiss-Treppe meldet die Tuere 'kantig_vor' und 'kantig_nach' (der Boden erhaelt die Kanten, er zerfliesst sie nicht), 'zwischen_vor' und 'zwischen_nach' (der Beweis der Milderung: wo nur Schwarz und Weiss war, entstehen Zwischenwerte), 'heilig' (glatte Flaeche bleibt bitgleich — Durchgriff bei Spanne null) samt 'stempel'; Zug fuer Zug die Rechnung von `cs_fxaa`, zweimal gleiche Aufrufe, zweimal bitgleich",
            json!({ "typ": "object", "felder": {} }),
        ),
        |args| fxaa_werk(&args),
    );
}

/// Der Deskriptor der Film-Stufe: alle Türen unter `film.`.
pub fn film_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-film".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "film.".into(),
        summary: "Türen des Film-Kästchens auf der Nach-Kette: die \
                  Treppe (volles Kästchen gegen den FXAA-Boden des \
                  Browsers, ein geteilter Kernel), Bloom auf dem \
                  Nachtgrund, Tiefenunschärfe auf der Rampe, \
                  Bewegungsunschärfe an der Scherung, der \
                  Kantenauftritt aus Vignette, Korn und Aberration \
                  und das Treppen-Urteil des FXAA-Bodens — \
                  zustandslos, bitstabil, Zug für Zug gespiegelt"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `film.*`-Türen. Reine
/// Rechnungen ohne eigenen Zustand — das Bild lebt in der Anfrage.
pub struct FilmPlugin {
    desc: PluginDescriptor,
}

impl FilmPlugin {
    pub fn new() -> Self {
        Self {
            desc: film_descriptor(),
        }
    }
}

impl Default for FilmPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for FilmPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_film_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hueter_wehren_unfug() {
        assert!(stufe_werk(&json!({ "browser": 2 })).is_err());
        assert!(bloom_werk(&json!({ "rand": 0 })).is_err());
        assert!(bloom_werk(&json!({ "schwelle": 50.0 })).is_err());
        assert!(schaerfe_werk(&json!({ "fokus": 1.5 })).is_err());
        assert!(schaerfe_werk(&json!({ "max": 9 })).is_err());
        assert!(zug_werk(&json!({ "schritte": 0 })).is_err());
        assert!(korn_werk(&json!({ "stoerung": 1.5 })).is_err());
        assert!(korn_werk(&json!({ "korn": 0.9 })).is_err());
    }

    #[test]
    fn zwillinge_bitgleich() {
        type Ruft = (fn(&Value) -> Result<Value, String>, Value);
        let ruft: [Ruft; 6] = [
            (stufe_werk, json!({ "browser": 1 })),
            (bloom_werk, json!({ "schwelle": 0.5, "rand": 3 })),
            (schaerfe_werk, json!({ "fokus": 0.25, "max": 2 })),
            (zug_werk, json!({ "schritte": 2, "staerke": 2.0 })),
            (korn_werk, json!({ "saat": 11, "korn": 0.02 })),
            (fxaa_werk, json!({})),
        ];
        for (tuer, args) in ruft {
            let a = tuer(&args).unwrap();
            let b = tuer(&args).unwrap();
            assert_eq!(a.to_string(), b.to_string(), "Zwillinge divergieren: {a}");
        }
    }

    #[test]
    fn treppe_und_boeden_sitzen() {
        let d = stufe_werk(&json!({})).unwrap();
        assert_eq!(d["fxaa_an"], false);
        assert_eq!(d["bloom_rand"], 5);
        let b = stufe_werk(&json!({ "browser": 1 })).unwrap();
        assert_eq!(b["fxaa_an"], true);
        assert_eq!(b["schaerfe_an"], false);
        assert_eq!(d["geteilt"], true);
        // Bloom: Energie wächst, ein Rand bleibt heilig.
        let v = bloom_werk(&json!({})).unwrap();
        assert!(v["energie_nach"].as_f64().unwrap() > v["energie_vor"].as_f64().unwrap());
        assert!(v["heilig"].as_u64().unwrap() > 0);
        // Scherfe: die Fokalebene heiligt willentlich Texele.
        let v = schaerfe_werk(&json!({})).unwrap();
        assert!(v["gerundet"].as_u64().unwrap() > 0);
        assert!(v["heilig"].as_u64().unwrap() > 0);
        // Zug: an der Scher-Achse x mildert der Pass messbar, die
        // Ruhelage-Zeile heiligt (mindestens eine Bildbreite).
        let v = zug_werk(&json!({})).unwrap();
        assert!(
            v["kante_x_nach"].as_u64().unwrap() < v["kante_x_vor"].as_u64().unwrap(),
            "Scherung mindert die x-Kanten nicht: {v}"
        );
        assert!(
            v["heilig"].as_u64().unwrap() >= 48,
            "Ruhelage-Zeile rubert: {v}"
        );
        // FXAA-Boden: Zwischenwerte entstehen, Kanten bleiben sitzen.
        let v = fxaa_werk(&json!({})).unwrap();
        assert_eq!(v["zwischen_vor"].as_u64().unwrap(), 0);
        assert!(v["zwischen_nach"].as_u64().unwrap() > 0);
        assert!(v["heilig"].as_u64().unwrap() > 0);
    }

    #[test]
    fn goldstempel_sitzen() {
        // Die genagelten Stempel der sechs Beweis-Rufe (2026-12-17,
        // x86_64): aendert sich ein Wort, meldet das Tor Alarm.
        assert_eq!(
            stufe_werk(&json!({})).unwrap()["stempel"],
            "93c20705121a788c"
        );
        assert_eq!(
            bloom_werk(&json!({})).unwrap()["stempel"],
            "cde29503f3454c28"
        );
        assert_eq!(
            schaerfe_werk(&json!({})).unwrap()["stempel"],
            "2122b6cfc5dacdc0"
        );
        assert_eq!(zug_werk(&json!({})).unwrap()["stempel"], "b6f39afdde156267");
        assert_eq!(
            korn_werk(&json!({})).unwrap()["stempel"],
            "fead830549fa961a"
        );
        assert_eq!(
            fxaa_werk(&json!({})).unwrap()["stempel"],
            "95d158ec79b3a3d4"
        );
    }
}
