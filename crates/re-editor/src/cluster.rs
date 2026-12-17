//! Cluster-Türen — hunderte Lichter werden adressierbar
//! (M18, Kiste 4: „Clustered-Forward+-Beleuchtung: hunderte dynamische
//! Lichter über Compute-Cluster, von beiden Baustufen redlich geteilt").
//!
//! Der Kern liegt in [`re_render::clustered`]: [`re_render::clustered::
//! cull_lichter`] spiegelt Zug für Zug, was der Produktions-Compute-Pass
//! `cs_cull` (`re-wgpu/deferred.wgsl`) schreibt — samt der Kappung auf
//! die ersten sieben Lichter je Cluster und dem redlichen Protokoll des
//! Verlusts. Diese Kiste legt die Ansprache darauf:
//!
//! * `cluster.stufe` — die Rasterfaktoren beider Baustufen, und die
//!   Meldung, dass sie *gleich* sind: ein Kernel, geteilt statt
//!   verschwiegen;
//! * `cluster.schwarm` — die Referenz-Schar als gültiges Echo samt der
//!   Druse in der Mitte;
//! * `cluster.aufnahme` — die Belegungsdichte des Culls: belegt, voll,
//!   mittlere, höchste;
//! * `cluster.ueberlauf` — was die Kappe kostet: gekappte Cluster und
//!   verworfene Lichter, offen gelegt statt verschluckt;
//! * `cluster.pixel` — die Entscheidung des einzelnen Pixels: welche
//!   Lichter seine Zelle trifft, was davon die Kappe behält, was sie
//!   kostet — alles aus demselben Beleg, den der Compute-Pass schreibt.
//!
//! Die *Laufzeit* des Culls ist kein Tür-Ausgang (nicht bitstabil); ihr
//! Maß ist der Messlauf im Integrations-Test, gemeldet nach Technik.
//!
//! Wie der Glanz sind alle fünf Türen zustandslos: zweimal gleiche
//! Parameter, zweimal bitgleiche Welt. Die Kugel-Prüfungen und jede
//! Streuung sind reine Integer- und f32-Rechnung — kein Transzendenter
//! verfälscht einen Stempel.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_render::clustered::{
    ansicht_punkt, bedeckung, cull_lichter, dichte, faktoren_fuer, gitter, kugel_pruefungen,
    projektion, schwarm, Cullergebnis, Dichte, KAPPE,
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
            .ok_or_else(|| format!("cluster: '{name}' kein logischer Wert")),
    }
}

/// Die Kammer: Baustufe, Schirm (32..=4096), Tiefenanker und die Zahl
/// der Schwarm-Lichter (1..=1024 — „hunderte" ist die Vorgabe 200).
struct Kammer {
    browser: bool,
    breit: u32,
    hohe: u32,
    nah: f32,
    fern: f32,
    anzahl: u32,
}

fn kammer_aus(args: &Value) -> Result<Kammer, String> {
    let browser = schalter(args, "browser", false)?;
    let breit = zahl(args, "breit", 320.0)?;
    let hohe = zahl(args, "hoch", 180.0)?;
    if !(32.0..=4096.0).contains(&breit) || !(32.0..=4096.0).contains(&hohe) {
        return Err("cluster: 'breit' und 'hoch' muessen zwischen 32 und 4096 liegen".into());
    }
    let nah = zahl(args, "nah", 0.1)?;
    let fern = zahl(args, "fern", 400.0)?;
    if !(0.01..=10.0).contains(&nah) {
        return Err("cluster: 'nah' muss zwischen 0.01 und 10 liegen".into());
    }
    if !(50.0..=100000.0).contains(&fern) || fern < nah * 10.0 {
        return Err(
            "cluster: 'fern' muss zwischen 50 und 100000 liegen, mindestens 10 x nah".into(),
        );
    }
    let anzahl = zahl(args, "anzahl", 200.0)?;
    if !(1.0..=1024.0).contains(&anzahl) || anzahl.fract() != 0.0 {
        return Err("cluster: 'anzahl' muss eine ganze Zahl zwischen 1 und 1024 sein".into());
    }
    Ok(Kammer {
        browser,
        breit: breit as u32,
        hohe: hohe as u32,
        nah: nah as f32,
        fern: fern as f32,
        anzahl: anzahl as u32,
    })
}

/// Das Cull-Belegspaar: Ergebnis des gezaehlten Culls und Dichte-Metriken.
fn fasser(k: &Kammer) -> (Cullergebnis, Dichte) {
    let grid = gitter(k.browser, k.breit, k.hohe, k.nah, k.fern);
    let lichter = schwarm(k.anzahl);
    let e = cull_lichter(
        &grid,
        &glam::Mat4::IDENTITY,
        &projektion(k.breit, k.hohe, k.nah, k.fern),
        &lichter,
    );
    let d = dichte(&e.listen);
    (e, d)
}

/// Die Mitte des Schwarms: wie viele Kugeln den Blickpunkt wirklich
/// bedecken — die Druse, an der die Kappe greift.
fn druse(anzahl: u32) -> usize {
    bedeckung(&schwarm(anzahl), glam::Vec3::new(0.0, 0.0, -40.0)).len()
}

// ── Die fünf Türen (Werks) ────────────────────────────────────────────

/// `cluster.stufe` — die Rasterfaktoren und das Bekenntnis zur Teilung.
fn stufe_werk(args: &Value) -> Result<Value, String> {
    let browser = schalter(args, "browser", false)?;
    let f = faktoren_fuer(browser);
    let geteilt = faktoren_fuer(true) == faktoren_fuer(false);
    Ok(json!({
        "stufe": if browser { "halb" } else { "voll" },
        "kachel": f.kachel,
        "scheiben": f.scheiben,
        "kappe": f.kappe,
        "geteilt": geteilt,
        "stempel": hex16(stempel(&[
            f.kachel as f64,
            f.scheiben as f64,
            f.kappe as f64,
            geteilt as u8 as f64,
        ])),
    }))
}

/// `cluster.schwarm` — die Referenz-Schar gültig echoen.
fn schwarm_werk(args: &Value) -> Result<Value, String> {
    let k = kammer_aus(args)?;
    let lichter = schwarm(k.anzahl);
    let summe_tiefe: f64 = lichter.iter().map(|l| -l.position.z as f64).sum();
    let summe_weite: f64 = lichter.iter().map(|l| l.radius as f64).sum();
    let mitte = druse(k.anzahl);
    Ok(json!({
        "anzahl": k.anzahl,
        "summe_tiefe": summe_tiefe,
        "summe_weite": summe_weite,
        "mitte": mitte,
        "stempel": hex16(stempel(&[summe_tiefe, summe_weite, mitte as f64])),
    }))
}

/// `cluster.aufnahme` — die Belegungsdichte des Culls.
fn aufnahme_werk(args: &Value) -> Result<Value, String> {
    let k = kammer_aus(args)?;
    let (e, d) = fasser(&k);
    let grid = gitter(k.browser, k.breit, k.hohe, k.nah, k.fern);
    let kugeln = kugel_pruefungen(&grid, &schwarm(k.anzahl));
    Ok(json!({
        "schirm": [k.breit, k.hohe],
        "cluster": d.cluster,
        "belegte": d.belegte,
        "volle": d.volle,
        "mittlere": d.mittlere,
        "hoechste": d.hoechste,
        "kugeln": kugeln,
        "stempel": hex16(stempel(&[
            d.mittlere,
            d.belegte as f64,
            d.volle as f64,
            d.hoechste as f64,
            e.cluster as f64,
        ])),
    }))
}

/// `cluster.ueberlauf` — was die Kappe kostet, offen gelegt.
fn ueberlauf_werk(args: &Value) -> Result<Value, String> {
    let k = kammer_aus(args)?;
    let (e, _d) = fasser(&k);
    Ok(json!({
        "schirm": [k.breit, k.hohe],
        "kappe": KAPPE,
        "groesste_rohliste": e.groesste_rohliste,
        "gekappte": e.gekappte,
        "verworfene": e.verworfene,
        "stempel": hex16(stempel(&[
            e.groesste_rohliste as f64,
            e.gekappte as f64,
            e.verworfene as f64,
            e.cluster as f64,
        ])),
    }))
}

/// `cluster.pixel` — die Lichter dieses Pixels, Zug für Zug wie der
/// Lighting-Pass: Cluster aufschlagen, Liste lesen, Bedeckung gegenhalten
/// und melden, was die Kappe dem Pixel gestutzt hat.
fn pixel_werk(args: &Value) -> Result<Value, String> {
    let k = kammer_aus(args)?;
    let x = zahl(args, "x", (k.breit / 2) as f64)?;
    let y = zahl(args, "y", (k.hohe / 2) as f64)?;
    if x.fract() != 0.0
        || y.fract() != 0.0
        || x < 0.0
        || x >= k.breit as f64
        || y < 0.0
        || y >= k.hohe as f64
    {
        return Err("cluster: 'x' und 'y' muessen ganze Pixelkoordinaten im Schirm sein".into());
    }
    let f = faktoren_fuer(k.browser);
    let scheibe = zahl(args, "scheibe", 2.0)?;
    if scheibe.fract() != 0.0 || scheibe < 0.0 || scheibe >= f.scheiben as f64 {
        return Err(
            "cluster: 'scheibe' muss eine ganze Zahl zwischen 0 und scheiben-1 sein".into(),
        );
    }
    let grid = gitter(k.browser, k.breit, k.hohe, k.nah, k.fern);
    let (a, b) = grid
        .slice_bounds(scheibe as u32)
        .ok_or("cluster: Scheibe ausserhalb des Rasters")?;
    let tiefe = (a + b) * 0.5;
    let proj = projektion(k.breit, k.hohe, k.nah, k.fern);
    let lichter = schwarm(k.anzahl);
    let e = cull_lichter(&grid, &glam::Mat4::IDENTITY, &proj, &lichter);
    let idx = grid
        .locate(x as u32, y as u32, f.kachel, tiefe)
        .expect("Raster deckt jeden Pixel");
    let p = ansicht_punkt(&proj, k.breit, k.hohe, [x as u32, y as u32], tiefe);
    let liste = &e.listen[idx as usize];
    let bed = bedeckung(&lichter, p);
    let gestutzt = bed.iter().filter(|li| !liste.contains(li)).count();
    let mut werte = vec![idx as f64, tiefe as f64, bed.len() as f64, gestutzt as f64];
    werte.extend(liste.iter().map(|v| *v as f64));
    Ok(json!({
        "pixel": [x as u32, y as u32],
        "scheibe": scheibe as u32,
        "tiefe": tiefe,
        "cluster": idx,
        "liste": liste,
        "anzahl": liste.len(),
        "bedeckung": bed.len(),
        "gestutzt": gestutzt,
        "stempel": hex16(stempel(&werte)),
    }))
}

// ── Türen an die Naht ─────────────────────────────────────────────────

/// Hängt die Cluster-Beleuchtung an die Naht — fünf Türen unter
/// `cluster.`, alle zustandslos, alle Zwillinge bitgleich.
pub fn register_cluster_tools(seam: &mut Seam) {
    let kammer_schema = json!({ "typ": "object", "felder": {
        "browser": { "typ": "boolean" },
        "breit": { "typ": "number" },
        "hoch": { "typ": "number" },
        "nah": { "typ": "number" },
        "fern": { "typ": "number" },
        "anzahl": { "typ": "number" }
    } });
    seam.register(
        ToolSpec::new(
            "cluster.stufe",
            "Die Rasterfaktoren der Cluster-Beleuchtung (M18 Kiste 4): 'browser' (Vorgabe false) — meldet 'stufe' (voll | halb), 'kachel' (Kachelkante in Pixeln), 'scheiben' (log-Tiefenscheiben), 'kappe' (Lichter pro Cluster) und 'geteilt': true, weil beide Baustufen exakt dieselben Faktoren fuehren — ein Kernel, keine verschluckte Haelfte; dazu der 'stempel', zweimal gleiche Knöpfe, zweimal bitgleich",
            json!({ "typ": "object", "felder": { "browser": { "typ": "boolean" } } }),
        ),
        |args| stufe_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "cluster.schwarm",
            "Die Referenz-Schar gueltig echoen (M18 Kiste 4): 'anzahl' Lichter (1..=1024, Vorgabe 200) aus bitstabiler Integer-Streuung im View-Raum (Kiste 20 x 12 m, 20..60 m tief, Reichweiten 5..9 m) — meldet 'summe_tiefe', 'summe_weite', die 'mitte' (wie viele Kugeln den Blickpunkt 0/0/-40 wirklich bedecken) und den 'stempel'; kein einziger Transzendenter, zweimal gleiche Parameter, zweimal bitgleich",
            kammer_schema.clone(),
        ),
        |args| schwarm_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "cluster.aufnahme",
            "Die Belegungsdichte des Cluster-Culls (M18 Kiste 4): Kammer aus 'browser', Schirm 'breit'/'hoch' (32..=4096, Vorgaben 320/180), 'nah' (0.01..=10), 'fern' (50..=100000, mindestens 10 x nah) und 'anzahl' — meldet 'cluster', 'belegte', 'volle', 'mittlere' und 'hoechste' Belegung samt 'kugeln' (Kugel-Pruefungen als rohe Kostenwaehrung) und 'stempel'; der Cull ist die Zug-fuer-Zug-Referenz des Compute-Passes 'cs_cull', zweimal gleiche Parameter, zweimal bitgleich",
            kammer_schema.clone(),
        ),
        |args| aufnahme_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "cluster.ueberlauf",
            "Was die Kappe kostet (M18 Kiste 4): dieselbe Kammer wie `cluster.aufnahme`, gemessen an der Kappung — meldet 'kappe' (7 Lichter je Cluster), 'groesste_rohliste' (laengste Liste VOR der Kappung), 'gekappte' (Cluster, die schneiden mussten) und 'verworfene' (Lichter ohne Platz) samt 'stempel'; der Verlust steht offen im Protokoll statt im Verborgenen — beide Baustufen verlieren dasselbe, zweimal gleiche Parameter, zweimal bitgleich",
            kammer_schema.clone(),
        ),
        |args| ueberlauf_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "cluster.pixel",
            "Die Lichter dieses Pixels (M18 Kiste 4, Zug-fuer-Zug wie der Lighting-Pass): Kammer wie bei `cluster.aufnahme`, dazu 'x'/'y' (ganze Pixelkoordinaten im Schirm, Vorgabe Mitte) und 'scheibe' (0..=3, Vorgabe 2) — meldet 'cluster', 'tiefe' (Scheibenmitte), die gekappte 'liste' samt 'anzahl', die 'bedeckung' (Kugeln, die den Punkt wirklich erreichen) und 'gestutzt' (wie viele davon die Kappe nicht mehr sah) samt 'stempel' ueber Index, Tiefe und Liste; dieselbe Entscheidung schreibt der Compute-Pass in denselben Zellen, zweimal gleiche Parameter, zweimal bitgleich",
            {
                let mut s = kammer_schema.as_object().unwrap().clone();
                s.insert("x".into(), json!({ "typ": "number" }));
                s.insert("y".into(), json!({ "typ": "number" }));
                s.insert("scheibe".into(), json!({ "typ": "number" }));
                json!({ "typ": "object", "felder": s })
            },
        ),
        |args| pixel_werk(&args),
    );
}

/// Der Deskriptor der Cluster-Stufe: alle Türen unter `cluster.`.
pub fn cluster_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-cluster".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "cluster.".into(),
        summary: "Cluster-Türen der Forward+-Beleuchtung: Rasterfaktoren \
                  beider Baustufen (geteilt, eine Kappe von sieben), die \
                  Referenz-Schar hunderter Lichter, Belegungsdichte und \
                  Kapp-Protokoll (gekappte Cluster, verworfene Lichter) \
                  und die Kostenwährung des Compute-Culls — zustandslos, \
                  bitstabil, Zug-für-Zug-Referenz des Produktionspasses"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `cluster.*`-Türen. Reine
/// Rechnungen ohne eigenen Zustand — die Kammer lebt in der Anfrage.
pub struct ClusterPlugin {
    desc: PluginDescriptor,
}

impl ClusterPlugin {
    pub fn new() -> Self {
        Self {
            desc: cluster_descriptor(),
        }
    }
}

impl Default for ClusterPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for ClusterPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_cluster_tools(&mut seam);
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
        zweimal(&stufe_werk, &json!({ "browser": true }));
        zweimal(&schwarm_werk, &json!({ "anzahl": 128 }));
        zweimal(&aufnahme_werk, &json!({ "breit": 256, "hoch": 144 }));
        zweimal(&ueberlauf_werk, &json!({ "anzahl": 300 }));
        zweimal(&pixel_werk, &json!({ "anzahl": 64, "scheibe": 1 }));
    }

    #[test]
    fn hueter_wehren_unfug() {
        assert!(stufe_werk(&json!({ "browser": "ja" })).is_err());
        assert!(schwarm_werk(&json!({ "anzahl": 0.0 })).is_err());
        assert!(schwarm_werk(&json!({ "anzahl": 2000 })).is_err());
        assert!(aufnahme_werk(&json!({ "breit": 16 })).is_err());
        assert!(aufnahme_werk(&json!({ "hoch": 8192 })).is_err());
        assert!(ueberlauf_werk(&json!({ "nah": 0.001 })).is_err());
        assert!(ueberlauf_werk(&json!({ "fern": 20.0 })).is_err());
        assert!(pixel_werk(&json!({ "x": 999999.0 })).is_err());
        assert!(pixel_werk(&json!({ "scheibe": 4.0 })).is_err());
        assert!(pixel_werk(&json!({ "x": 12.5 })).is_err());
    }

    #[test]
    fn teilung_und_druse_lesen_wahr() {
        // Beide Baustufen führen dieselben Faktoren — die Kiste hält,
        // was ihr Name verspricht.
        let desktop = stufe_werk(&json!({})).unwrap();
        let browser = stufe_werk(&json!({ "browser": true })).unwrap();
        assert_eq!(desktop["geteilt"], true);
        assert_eq!(desktop["kachel"], browser["kachel"]);
        assert_eq!(desktop["scheiben"], browser["scheiben"]);
        assert_eq!(desktop["kappe"], KAPPE as u64);
        assert_eq!(desktop["stufe"], "voll");
        assert_eq!(browser["stufe"], "halb");
        // Die Druse drückt: mittig liegen mehr als eine Kappe voll Kugeln.
        let s = schwarm_werk(&json!({})).unwrap();
        assert!(
            s["mitte"].as_u64().unwrap() as usize > KAPPE,
            "Schwarm drückt nicht: {s}"
        );
        // Und der Cull meldet den Überlauf redlich.
        let u = ueberlauf_werk(&json!({})).unwrap();
        assert!(
            u["gekappte"].as_u64().unwrap() > 0,
            "kein Überlauf gemeldet: {u}"
        );
        assert!(
            u["verworfene"].as_u64().unwrap() > 0,
            "Verlust verschluckt: {u}"
        );
    }

    #[test]
    fn dichte_und_waehrung_zusammen() {
        let a = aufnahme_werk(&json!({})).unwrap();
        let u = ueberlauf_werk(&json!({})).unwrap();
        assert_eq!(a["cluster"], 960); // 20 x 12 Kacheln mal 4 Scheiben
        assert!(
            u["groesste_rohliste"].as_u64().unwrap() > KAPPE as u64,
            "unter der Kappe kein Ueberlauf-Bild: {u}"
        );
        assert!(
            a["hoechste"].as_u64().unwrap() <= KAPPE as u64,
            "Kappe gebrochen"
        );
        assert!(a["volle"].as_u64().unwrap() > 0, "keine volle Cluster: {a}");
        // Das Mittel-Pixel des Vorgaben-Schirms sieht eine volle Zelle —
        // und meldet redlich, was der Kappe zum Opfer fiel.
        let px = pixel_werk(&json!({})).unwrap();
        assert!(
            px["anzahl"].as_u64().unwrap() > 0,
            "Pixel sieht nichts: {px}"
        );
        assert!(px["bedeckung"].as_u64().unwrap() >= px["anzahl"].as_u64().unwrap());
        assert_eq!(
            px["liste"].as_array().unwrap().len() as u64,
            px["anzahl"].as_u64().unwrap()
        );
    }

    #[test]
    fn goldstempel_sitzen() {
        // Die genagelten Stempel der fünf Beweis-Rufe (2026-12-17,
        // x86_64): ändert sich ein Wort, meldet das Tor Alarm.
        let stufe = stufe_werk(&json!({ "browser": true })).unwrap();
        assert_eq!(stufe["stempel"], "d14de9777d53bd14");
        let schwarm = schwarm_werk(&json!({})).unwrap();
        assert_eq!(schwarm["stempel"], "6cfc0cc33c852f2d");
        let aufnahme = aufnahme_werk(&json!({})).unwrap();
        assert_eq!(aufnahme["stempel"], "7a6ef1d8bf85ed46");
        let ueberlauf = ueberlauf_werk(&json!({})).unwrap();
        assert_eq!(ueberlauf["stempel"], "a6d20ebd1f1605d5");
        let pixel = pixel_werk(&json!({})).unwrap();
        assert_eq!(pixel["stempel"], "c861991431ec77ea");
    }
}
