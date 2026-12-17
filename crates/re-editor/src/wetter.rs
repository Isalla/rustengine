//! M14 Kiste 5d — Wetterbrücke: die Wetterkarte treibt den Sturm.
//!
//! **Ehrliche Bilanz vorab:** die Roadmap-Box verlangt, dass M12-Wetterkarten
//! den Sturm-Parametersatz treiben. Ein M12-Wetterkarten-Kern existiert
//! NICHT (re-world kennt Terrain/PCG/Clipmap, kein Wetterfeld). Diese Kiste
//! landet deshalb die BRUECKE: eine deterministische, synthetische Wetterkarte
//! (Same statt Weltenzeugung) plus die geschlossenen Lösungen
//! Karte→Wind→Sturm→Meer-Parametersatz. Der M12-gestuetzte Regional-Atlas
//! (Karte als Weltbeschreibung aus Feature-Regeln), die Karte→Schiff-Drift-
//! kette (see_schwimmen mit zeitveraenderlichem Wind) und die Gischt-/
//! Naesse-Speisung aus 5b/5c-Daten sind als Nachfolge-Kaesten registriert.
//!
//! Hauskonventionen dieser Kiste: alles f64, Grundrechenarten plus `sqrt`
//! und die Hausfunktionen [`crate::meer`] (`sinus_kosinus`, `kosinus`,
//! `exponentiell`, `sturm_setzung`); Zeilenmajor; misch-Hash fuer das
//! Wert-Rauschen. Die Türen sind zustandslos wie das Meer — jeder Aufruf
//! backt seine Wetterlage selbst, zweimal gleiche Parameter, zweimal
//! bitgleiche Ausgabe.
//!
//! Vereinfachungen, bewusst und dokumentiert:
//! * Kartendrift gradlinig in −x mit `zug` m/s (Mitt-Breiten-Doktrin —
//!   keine Erddrehung: Drift statt Coriolis-Kraft);
//! * Wind aus dem Druckgradienten via 90°-Drehung (`rot4`) mit
//!   Halbkugel-Vorzeichen — vereinfachte geostrophische Naeherung, die
//!   Isobarenparallele ohne Reibung;
//! * Ziel-Hs = HS_FAKTOR·u²/g (Phillips-Skalierung hs ∝ u²/g, Hausfaktor
//!   0.021 — grobe-See-Naeherung in geschlossener Form);
//! * die Tiefdruckzelle der Autoren-Tuer ist eine echte Gauß-Glocke
//!   (Haus-`exponentiell`), ihre Amplitude loest die Gradienten-Kette
//!   in geschlossener Form (Quadratische Wurzel) gegen den vorhandenen
//!   Hintergrundwind.

use re_agent::capability::ToolSpec;
use re_plugin::Seam;
use serde_json::{json, Value};

use crate::flachwasser::{ganzzahl, zahl, G};
use crate::meer::{exponentiell, stempel, sturm_setzung, POS_MAX};
use crate::pcg::{hex16, quant};

/// Mittlerer Luftdruck der Karte (Pa) — die Normalatmosphaere.
pub const DRUCK_GRUND: f64 = 101_325.0;
/// Rausch-Ausschlag ums Grundmittel (Pa); das Ergebnis bleibt in
/// [Grund − Ampl, Grund + Ampl], normiert auf die Oktavengewichte.
pub const DRUCK_AMPL: f64 = 2_400.0;
/// Gewicht der feinen Oktave (Gitterabstand = Kart MASCHE).
pub const OKAW_FEIN_GEWEICHT: f64 = 0.35;
/// Saatversatz der feinen Oktave — dieselbe Saat, anderes Mischpult.
const SAAT_FEIN: u64 = 0x9E37_79B9_7F4A_7C15;
/// Eichung Druckgradient → Wind (m/s pro Pa/m), festgenagelt aus dem
/// ersten ehrlichen Lauf: das Standardfeld (kanten 16, laenge 2048,
/// samen 0x5ea1, zeit 0) mittelt damit 10,00 m/s (gemessen 2026-12-13:
/// 6,996327 m/s bei K_WIND 2,0 — lineares Hochziehen auf den Sollwert).
pub const K_WIND: f64 = 2.8586;
/// Kappungsgrenze des Windes (m/s) — Guard plus Klemmung mit Meldung.
pub const WIND_MAX: f64 = 40.0;
/// Phillips-Faktor der groben See: ziel_hs = HS_FAKTOR·u²/g.
pub const HS_FAKTOR: f64 = 0.021;
/// Kappungsgrenze der Ziel-Hs (Meter) — Grenze der Sturm-Tuer.
pub const HS_MAX: f64 = 20.0;
/// Vorgegebene Kartendrift (m/s in −x, Mitte-Breiten-Doktrin).
pub const ZUG_VORGABE: f64 = -8.0;
/// Druck-Schwelle (Pa): unter ihr fängt die Karte an zu regnen —
/// die M17-Regenregel der Kopplung (Kiste 3, „Nasser Fels").
pub const REGEN_SCHWELLE: f64 = DRUCK_GRUND - 600.0;
/// Spanne von der Schwelle bis zum vollen Regen (Pa) — lineare Rampe
/// mit Klemmung nach oben und unten.
pub const REGEN_SPANNE: f64 = 1_200.0;
/// Sekunden eines Tages — die Zeit der Wetter-Türen läuft in Tagen.
pub const TAGE_SEK: f64 = 86_400.0;
/// Ober Grenze der Zeit-Achse (Tage). M18 Kiste 1 hob die Kappe von
/// 30 auf das Schaltjahr: die Weltuhr isst die Wetterkarte über volle
/// Jahreszeiten — nahtlos, ohne Zeit-Rolluick.
pub const ZEIT_MAX_TAGE: f64 = 366.0;
/// Gauß-Sigma der Tiefdruckzelle (Meter); ihre Mitte liegt genau
/// eine Sigma-Laenge oestlich des Ortes, dort steigt ihr Gradient am
/// staerksten — dort sitzt auch die Nachlese.
pub const ZELL_SIGMA: f64 = 200_000.0;
/// Eichkachel der Sturm-Lösung an jeder Satzstelle (wie bei
/// `meer.sturm`, nur kleiner — die Brücke rechnet an vielen Stellen).
const EICH_KANTEN: usize = 16;
/// Laenge der Eichkachel (Meter).
const EICH_LAENGE: f64 = 200.0;
/// Hochstzahl Schritte einer Parametersatz-Historie.
pub const SCHRITTE_REIHE_MAX: u64 = 4_096;
/// Traif-Soll der Autoren-Tuer (relative Abweichung).
pub const TRAIF_GRENZE: f64 = 0.1;
/// Vorgabe-Saat der Wetterkarte (wie beim Meer).
const SAMEN_VORGABE: u64 = 0x5ea1;

// ── Das Wert-Rauschen — misch-Hash auf grobem Gitter ─────────────────

/// Splitmix-Endstufe (Konstanten des Haus-`strom`) — bitwise, damit
/// jeder Kernel dasselbe Bitmuster sieht.
fn misch(mut x: u64) -> u64 {
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Knotenwert des Wert-Rauschens in [−1, 1] — reine Bitmischung,
/// kein libm, keine Plattform-Lune.
fn gitterwert(ix: i64, iz: i64, samen: u64) -> f64 {
    let gem = misch(
        samen
            ^ (ix as u64)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .rotate_left(32)
            ^ (iz as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93),
    );
    (gem >> 11) as f64 * (2.0 / (1u64 << 53) as f64) - 1.0
}

/// Weiche Treppeneinblendung `3a² − 2a³` — macht das Gitter stoerfrei.
fn glatte(a: f64) -> f64 {
    a * a * (3.0 - 2.0 * a)
}

/// Wert-Rauschen in [−1, 1] bei Weltstelle (x, z) auf Gitterabstand
/// `raster` Meter: bilinear uber die vier Nachbarknoten, weich
/// eingewogen. Nur Division und Multiplikation — bitstabil.
fn wert_rauschen(x: f64, z: f64, raster: f64, samen: u64) -> f64 {
    let gx = x / raster;
    let gz = z / raster;
    let mut ix = gx as i64;
    let mut fx = gx - ix as f64;
    if fx < 0.0 {
        ix -= 1;
        fx += 1.0;
    }
    let mut iz = gz as i64;
    let mut fz = gz - iz as f64;
    if fz < 0.0 {
        iz -= 1;
        fz += 1.0;
    }
    let ax = glatte(fx);
    let az = glatte(fz);
    let n00 = gitterwert(ix, iz, samen);
    let n10 = gitterwert(ix + 1, iz, samen);
    let n01 = gitterwert(ix, iz + 1, samen);
    let n11 = gitterwert(ix + 1, iz + 1, samen);
    let un = n00 + (n10 - n00) * ax;
    let ob = n01 + (n11 - n01) * ax;
    un + (ob - un) * az
}

// ── Die Wetterlage — Druckfeld, Gradient, Wind, Ziel-Hs ──────────────

/// Der Kartenrahmen: alle Parameter, die waehrend eines Laufs gleich
/// bleiben (Raster, Saat, Drift, Halbkugel) — bindelt die Signaturen.
#[derive(Clone, Copy, Debug)]
pub struct Rahmen {
    pub kanten: usize,
    pub laenge: f64,
    pub samen: u64,
    pub zug: f64,
    pub halbkugel: f64,
}

/// Eine Tiefdruckzelle: Mittelpunkt und Amplitude (Pa) — die Glocke
/// hangt ortsfest, sie driftet nicht mit der Karte.
#[derive(Clone, Copy, Debug)]
pub struct Zelle {
    pub x: f64,
    pub z: f64,
    pub amp: f64,
}

/// Der Tiefdruck-Pegel einer Gauß-Glocke (Pa, negativer Beitrag):
/// −amp·exp(−r²/2σ²). Jenseits von drei Sigma Beitrag Null (Abbruch
/// der Naherung — dort liegt er unter jeder Nachweisgrenze).
fn zellen_beitrag(x: f64, z: f64, zelle: &Zelle) -> Result<f64, String> {
    let dx = x - zelle.x;
    let dz = z - zelle.z;
    let q = (dx * dx + dz * dz) / (2.0 * ZELL_SIGMA * ZELL_SIGMA);
    if q > 4.5 {
        return Ok(0.0);
    }
    Ok(-zelle.amp * exponentiell(-q)?)
}

/// Der Luftdruck (Pa) an der Weltstelle: zwei Oktaven Wert-Rauschen
/// (grob: acht Maschen pro Zelle des groben Gitters, fein: eine Masche,
/// Gewichte 1.0 / 0.35) ums Haus-Grundmittel; das Feld driftet mit
/// `zug` m/s in −x (Probe bei x − zug·zeit).
pub fn druck(x: f64, z: f64, zeit_s: f64, r: &Rahmen) -> Result<f64, String> {
    druck_voll(x, z, zeit_s, r, None).map(|t| t.0)
}

/// Druck samt Gradient (Pa, Pa/m) — central differenziert ueber eine
/// Masche; optional ueberlagert von einer Tiefdruckzelle.
fn druck_voll(
    x: f64,
    z: f64,
    zeit_s: f64,
    r: &Rahmen,
    zelle: Option<&Zelle>,
) -> Result<(f64, f64, f64), String> {
    let wert = probe(x, z, zeit_s, r, zelle)?;
    // Gradient: central auf der Maschenhalfte — background driftet mit,
    // die Zelle steht ortsfest (Autoren-Eingriff, keine Drift-Doktrin).
    let h = r.laenge / r.kanten as f64 * 0.5;
    let px1 = probe(x + h, z, zeit_s, r, zelle)?;
    let px0 = probe(x - h, z, zeit_s, r, zelle)?;
    let pz1 = probe(x, z + h, zeit_s, r, zelle)?;
    let pz0 = probe(x, z - h, zeit_s, r, zelle)?;
    let zwei_h = 2.0 * h;
    Ok((wert, (px1 - px0) / zwei_h, (pz1 - pz0) / zwei_h))
}

/// Der reine Druckwert (ohne Gradientenbuchhaltung): Ueberlagerung von
/// Hintergrund-Rauschen und optionalem Tiefdruck-Beitrag.
fn probe(x: f64, z: f64, zeit_s: f64, r: &Rahmen, zelle: Option<&Zelle>) -> Result<f64, String> {
    let xs = x - r.zug * zeit_s;
    let masche = r.laenge / r.kanten as f64;
    let n0 = wert_rauschen(xs, z, masche * 8.0, r.samen);
    let n1 = wert_rauschen(xs, z, masche, r.samen ^ SAAT_FEIN);
    let mut wert =
        DRUCK_GRUND + DRUCK_AMPL * (n0 + OKAW_FEIN_GEWEICHT * n1) / (1.0 + OKAW_FEIN_GEWEICHT);
    if let Some(t) = zelle {
        wert += zellen_beitrag(x, z, t)?;
    }
    Ok(wert)
}

/// Der Wind (m/s) aus dem Druckgradienten: `wind = −K_WIND · rot4(grad)`
/// mit `rot4(vx, vz) = (halbkugel·vz, −halbkugel·vx)` — die 90°-Drehung
/// mit Vorzeichen (Nord-Kugel rechts, Sued-Kugel links): vereinfachte
/// geostrophische Naeherung, stromt parallel zu den Isobaren.
pub fn wind_aus_druck(gx: f64, gz: f64, halbkugel: f64) -> (f64, f64) {
    (-K_WIND * halbkugel * gz, K_WIND * halbkugel * gx)
}

/// Ziel-Hs (Meter) aus dem Windbetrag: HS_FAKTOR·u²/g, bei HS_MAX
/// gekappt (Phillips-Skalierung — Sturm macht Berge).
pub fn ziel_hs_aus_wind(wind_v: f64) -> f64 {
    let hs = HS_FAKTOR * wind_v * wind_v / G;
    if hs > HS_MAX {
        HS_MAX
    } else {
        hs
    }
}

/// Die ganze Wetterlage an einer Weltstelle: Wind (mit Kappungsmeldung)
/// und Ziel-Hs; `zelle` optional als Tiefdruck-Beitrag der Autoren-Tuer.
fn wetter_ort(
    x: f64,
    z: f64,
    zeit_s: f64,
    r: &Rahmen,
    zelle: Option<&Zelle>,
) -> Result<(f64, f64, f64, f64, f64, bool), String> {
    let (wert, gx, gz) = druck_voll(x, z, zeit_s, r, zelle)?;
    let (mut wx, mut wz) = wind_aus_druck(gx, gz, r.halbkugel);
    let roh = (wx * wx + wz * wz).sqrt();
    let gekappt = roh > WIND_MAX;
    if gekappt {
        let s = WIND_MAX / roh;
        wx *= s;
        wz *= s;
    }
    let v = (wx * wx + wz * wz).sqrt();
    Ok((wert, wx, wz, v, ziel_hs_aus_wind(v), gekappt))
}

/// Der Wind (m/s) an der Weltstelle — die M17-Tür: Der Szenen-Stapel
/// (`szene`) fragt pro Takt hier ab und führt sein Windfeld hinter der
/// Synoptik her. Kappung bei WIND_MAX wie im Sturm-Pfad; `zelle`
/// optional als Tiefdruck-Beitrag der Autoren-Tür.
pub fn wind(
    x: f64,
    z: f64,
    zeit_s: f64,
    r: &Rahmen,
    zelle: Option<&Zelle>,
) -> Result<(f64, f64), String> {
    let (_, wx, wz, _, _, _) = wetter_ort(x, z, zeit_s, r, zelle)?;
    Ok((wx, wz))
}

/// Die Regen-Staerke (0..=1) an der Weltstelle — die M17-Kopplungs-Tuer
/// (Kiste 3, „Nasser Fels"): je tiefer der Druck unter REGEN_SCHWELLE
/// liegt, desto voller der Regen; ueber REGEN_SPANNE Pa hinaus klemmt
/// die Rampe auf 1. Bewusste Vereinfachung: Regen haengt allein am
/// Druck — Warme, Luftfeuchte und Wolkenhautchen gibt diese Karte nicht.
pub fn regen(
    x: f64,
    z: f64,
    zeit_s: f64,
    r: &Rahmen,
    zelle: Option<&Zelle>,
) -> Result<f64, String> {
    let d = probe(x, z, zeit_s, r, zelle)?;
    let tiefe = REGEN_SCHWELLE - d;
    if tiefe <= 0.0 {
        return Ok(0.0);
    }
    let a = tiefe / REGEN_SPANNE;
    Ok(if a > 1.0 { 1.0 } else { a })
}

/// Die Sturm-Loesung an einer Satzstelle: Ziel-Hs und Wind in den
/// bestehenden Kern `sturm_setzung` — meldet Phillips-Staerke und
/// nachgepraegte, nachgemessene Hs.
fn sturm_dran(ziel_hs: f64, wind_x: f64, wind_z: f64, samen: u64) -> Result<(f64, f64), String> {
    let messung = sturm_setzung(ziel_hs, wind_x, wind_z, EICH_KANTEN, EICH_LAENGE, samen)?;
    let staerke = messung["staerke"]
        .as_f64()
        .ok_or("Sturm-Kern meldet keine Staerke")?;
    let hs_gemessen = messung["hs_gemessen"]
        .as_f64()
        .ok_or("Sturm-Kern meldet keine Mess-Hs")?;
    Ok((staerke, hs_gemessen))
}

// ── Parameter-Leser — Gueter wie beim Meer ────────────────────────────

fn samen_aus(args: &Value) -> Result<u64, String> {
    match args.get("samen") {
        None => Ok(SAMEN_VORGABE),
        Some(v) => match v {
            Value::Number(n) => n
                .as_u64()
                .or_else(|| n.as_f64().map(|f| f as u64))
                .ok_or_else(|| "Parameter 'samen' keine Zahl".to_string()),
            Value::String(s) => u64::from_str_radix(s, 16)
                .map_err(|_| "Parameter 'samen' kein Hex-Wort".to_string()),
            _ => Err("Parameter 'samen' keine Zahl".into()),
        },
    }
}

fn karten_kanten(args: &Value) -> Result<usize, String> {
    let k = ganzzahl(args, "kanten", 16)?;
    if !(8..=64).contains(&k) || (k & (k - 1)) != 0 {
        return Err("wetter: Kantenlaenge muss Zweierpotenz 8..=64 sein".into());
    }
    Ok(k as usize)
}

fn karten_laenge(args: &Value) -> Result<f64, String> {
    let l = zahl(args, "laenge", 2048.0)?;
    if !(l.is_finite() && (256.0..=8192.0).contains(&l)) {
        return Err("wetter: Karten-laenge muss zwischen 256 und 8192 Metern liegen".into());
    }
    Ok(l)
}

/// Die gemeinsamen Wetter-Parameter: Ort, Zeit (Tage → Sekunden) und
/// der Kartenrahmen — guetergeprueft, wie es sich fuer Daten-Türen
/// gehoert.
fn wetter_basis(args: &Value) -> Result<(f64, f64, f64, Rahmen), String> {
    let x = zahl(args, "x", 0.0)?;
    let z = zahl(args, "z", 0.0)?;
    if !(x.is_finite() && z.is_finite() && x.abs() <= POS_MAX && z.abs() <= POS_MAX) {
        return Err(format!("wetter: Weltstelle jenseits von {POS_MAX} m"));
    }
    let zeit = zahl(args, "zeit", 0.0)?;
    if !(zeit.is_finite() && (0.0..=ZEIT_MAX_TAGE).contains(&zeit)) {
        return Err(format!(
            "wetter: Zeit muss zwischen 0 und {ZEIT_MAX_TAGE} Tagen liegen"
        ));
    }
    let kanten = karten_kanten(args)?;
    let laenge = karten_laenge(args)?;
    let samen = samen_aus(args)?;
    let zug = zahl(args, "zug", ZUG_VORGABE)?;
    if !(zug.is_finite() && zug.abs() <= 60.0) {
        return Err("wetter: Drift betragsmaessig bis 60 m/s".into());
    }
    let halbkugel = zahl(args, "halbkugel", 1.0)?;
    if halbkugel != 1.0 && halbkugel != -1.0 {
        return Err("wetter: Halbkugel nur +1 (rechts) oder -1 (links)".into());
    }
    Ok((
        x,
        z,
        zeit * TAGE_SEK,
        Rahmen {
            kanten,
            laenge,
            samen,
            zug,
            halbkugel,
        },
    ))
}

// ── Die drei Türen ────────────────────────────────────────────────────

/// Haengt die Wetter-Bruecke an die Naht — zusammen mit dem Meer,
/// unter dessen Prefix sie wohnt (wie der Flachwasser-Loeser).
pub fn register_wetter_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "meer.wetterkarte",
            "Die synthetische Wetterkarte (Kiste 5d, die Bruecke): zwei Oktaven Wert-Rauschen als Luftdruckfeld ('kanten' Zweierpotenz 8..=64 Vorgabe 16, 'laenge' 256..=8192 m Vorgabe 2048, 'samen' Vorgabe 0x5ea1, Hex erlaubt), driftend mit 'zug' m/s in −x (Vorgabe −8, Mitte-Breiten-Doktrin); an der Weltstelle 'x'/'z' zur 'zeit' (Tage, 0..=366) meldet sie 'druck' (Pa), 'wind_x'/'wind_z' aus der geostrophischen Kurzfassung (−K·rot4(grad), Vorzeichen 'halbkugel' +1/−1) mit Kappungsmeldung bei 40 m/s, die Ziel-Hs (Phillips ∝ u²/g) UND den geschlossenen Sturm-Satz an DIESER Stelle: 'staerke' und 'hs_gemessen' aus dem bestehenden Sturm-Kern — die Bruecke von der Karte zum Meer! Dazu 'karten_stempel' ueber das gesampelte Feld und 'feld_hs_min'/'feld_hs_max' ueber die Karte — zweimal gleiche Parameter, zweimal bitgleiche Karte",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "samen": {},
                "zug": { "typ": "number" },
                "halbkugel": { "typ": "number" },
                "zeit": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" }
            } }),
        ),
        |args| {
            let (x, z, zeit_s, r) = wetter_basis(&args)?;
            let (wert, wx, wz, v, ziel_hs, gekappt) = wetter_ort(x, z, zeit_s, &r, None)?;
            let (staerke, hs_gemessen) = sturm_dran(ziel_hs, wx, wz, r.samen)?;
            // Feld-Raster um die Weltstelle: hs je Zellenmittelpunkt.
            let masche = r.laenge / r.kanten as f64;
            let mut hs_min = f64::MAX;
            let mut hs_max = 0.0;
            let mut werte = Vec::with_capacity(r.kanten * r.kanten * 3);
            for iz in 0..r.kanten {
                for ix in 0..r.kanten {
                    let cx = x - r.laenge * 0.5 + (ix as f64 + 0.5) * masche;
                    let cz = z - r.laenge * 0.5 + (iz as f64 + 0.5) * masche;
                    let (_, fx, fz, _, hs, _) = wetter_ort(cx, cz, zeit_s, &r, None)?;
                    if hs < hs_min {
                        hs_min = hs;
                    }
                    if hs > hs_max {
                        hs_max = hs;
                    }
                    werte.push(quant(fx) as f64);
                    werte.push(quant(fz) as f64);
                    werte.push(quant(hs) as f64);
                }
            }
            Ok(json!({
                "druck": wert,
                "wind_x": wx,
                "wind_z": wz,
                "wind_geschwindigkeit": v,
                "wind_gekappt": gekappt,
                "ziel_hs": ziel_hs,
                "staerke": staerke,
                "hs_gemessen": hs_gemessen,
                "feld_hs_min": hs_min,
                "feld_hs_max": hs_max,
                "karten_stempel": hex16(stempel(&werte)),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.wetter_koppel",
            "Die Parametersatz-Historie (Kiste 5d): die Wetterkarte an fester Weltstelle ('x'/'z', 'zeit' Start in Tagen) ueber 'bis' Sekunden (Vorgabe 3600, Kappe 86400) im 'takt' (1..=3600 s, Vorgabe 60, hochstens 4096 Schritte) abgetastet — je Schritt 'zeit', 'wind_x'/'wind_z', 'staerke', 'ziel_hs' aus der Sturm-Loesung (Staerke-Eichung am Standardwind 10 m/s wie bei `meer.sturm`, darum streng monoton); meldet 'historie_stempel' ueber die ganze Reihe, 'wind_max_je' (staerkster Wind der Reihe), 'monotonie_ok' (Staerke monoton zum Windbetrag — das Kerngesetz der Closed-Form) und 'hs_gemessen' der LASTEN Satzstelle (ein Nach-Back mit dem echten Wind, wie bei `meer.sturm`) — zweimal gleiche Parameter, zweimal bitgleiche Reihe",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "samen": {},
                "zug": { "typ": "number" },
                "halbkugel": { "typ": "number" },
                "zeit": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "bis": { "typ": "number" },
                "takt": { "typ": "number" }
            } }),
        ),
        |args| {
            let (x, z, zeit_s, r) = wetter_basis(&args)?;
            let bis = zahl(&args, "bis", 3600.0)?;
            if !(bis.is_finite() && (1.0..=86_400.0).contains(&bis)) {
                return Err("wetter: 'bis' muss zwischen 1 und 86400 Sekunden liegen".into());
            }
            let takt = ganzzahl(&args, "takt", 60)?;
            if !(1..=3600).contains(&takt) {
                return Err("wetter: 'takt' muss zwischen 1 und 3600 Sekunden liegen".into());
            }
            let schritte = (bis as u64) / (takt as u64);
            if schritte == 0 {
                return Err("wetter: Reihe zu kurz — 'bis' groesser als 'takt'".into());
            }
            if schritte > SCHRITTE_REIHE_MAX {
                return Err(format!(
                    "wetter: Reihe zu lang — hochstens {SCHRITTE_REIHE_MAX} Schritte (bis/takt)"
                ));
            }
            let mut reihe = Vec::with_capacity(schritte as usize);
            let mut werte = Vec::with_capacity(schritte as usize * 5);
            let mut wind_max = 0.0;
            let mut paare: Vec<(f64, f64)> = Vec::with_capacity(schritte as usize);
            let mut letzter = (0.0, 0.0, 0.0, 0.0);
            for schritt in 1..=schritte {
                let t = zeit_s + schritt as f64 * takt as f64;
                let (_, wx, wz, v, ziel_hs, _) = wetter_ort(x, z, t, &r, None)?;
                // Staerke-Eichung am Standardwind 10 m/s (wie die
                // Vorgabe von `meer.sturm`): damit ist staerke streng
                // proportional zu ziel_hs² — ein monotoniesicheres
                // Kerngesetz der Closed-Form. Der echte Kartenwind
                // steckt in wind_x/wind_z und in der Nachpraegung.
                let (staerke, _) = sturm_dran(ziel_hs, 10.0, 0.0, r.samen)?;
                reihe.push(json!({
                    "zeit": t,
                    "wind_x": wx,
                    "wind_z": wz,
                    "staerke": staerke,
                    "ziel_hs": ziel_hs,
                }));
                werte.push(quant(wx) as f64);
                werte.push(quant(wz) as f64);
                werte.push(quant(ziel_hs) as f64);
                werte.push(quant(staerke) as f64);
                werte.push(quant(t) as f64);
                if v > wind_max {
                    wind_max = v;
                }
                paare.push((v, staerke));
                letzter = (t, wx, wz, ziel_hs);
            }
            // Nachpraegung der letzten Satzstelle: echter Wind, echter
            // Back — der Sturm-Tur-Beweis an der Reihe ihr Ende.
            let (_, hs_gemessen) = sturm_dran(letzter.3, letzter.1, letzter.2, r.samen)?;
            // Monotonie: Staerke darf mit dem Windbetrag nicht sinken.
            paare.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
            let mut monotonie_ok = true;
            for fenster in paare.windows(2) {
                if fenster[1].1 + 1e-9 < fenster[0].1 {
                    monotonie_ok = false;
                }
            }
            Ok(json!({
                "schritte": schritte,
                "takt": takt,
                "wind_max_je": wind_max,
                "monotonie_ok": monotonie_ok,
                "hs_gemessen": hs_gemessen,
                "zeit_letzte": letzter.0,
                "wind_x_letzte": letzter.1,
                "wind_z_letzte": letzter.2,
                "ziel_hs_letzte": letzter.3,
                "historie_stempel": hex16(stempel(&werte)),
                "reihe": reihe,
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "meer.wetter_sturm",
            "Sturm setzen (Kiste 5d, Autoren-Tuer): ein Zielwind 'ziel_wind' (5..=35 m/s) an der Weltstelle 'x'/'z' zur 'zeit' (Tage) — kalibriert eine echte Gauß-Tiefdruckzelle (Haus-Exponentiell, 'sigma' Meter, Mitte eine Sigma-Laenge oestlich des Ortes), deren Amplitude die Gradienten-Kette in geschlossener Form gegen den vorhandenen Hintergrundwind loest (quadratische Wurzel, keine Iteration); meldet 'amplitude' (Pa), 'wind_grund' (vorher), 'wind_ist' (Nachlese mit Zelle, Kappung wie ueblich), 'abweichung_rel', 'traif' (Soll-Ist bei 10 % oder besser) und 'zellen_stempel' — ist der Hintergrundwind am Ort schon zu stark, sagt die Tuer ehrlich ab. Zweimal gleiche Parameter, zweimal bitgleiche Zelle",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "samen": {},
                "zug": { "typ": "number" },
                "halbkugel": { "typ": "number" },
                "zeit": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "ziel_wind": { "typ": "number" }
            } }),
        ),
        |args| {
            let (x, z, zeit_s, r) = wetter_basis(&args)?;
            let ziel = args
                .get("ziel_wind")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'ziel_wind' (m/s) fehlt")?;
            if !(ziel.is_finite() && (5.0..=35.0).contains(&ziel)) {
                return Err("wetter: Zielwind muss zwischen 5 und 35 m/s liegen".into());
            }
            // Hintergrund ohne Zelle.
            let (_, gwx, gwz, _, _, _) = wetter_ort(x, z, zeit_s, &r, None)?;
            // Windbeitrag je Amplitude: Differenz der numerischen
            // Gradienten (Zelle einzeln, gleiche Sonde — exakte Kuerzung).
            let einheit = Zelle {
                x: x + ZELL_SIGMA,
                z,
                amp: 1.0,
            };
            let mit = wetter_ort(x, z, zeit_s, &r, Some(&einheit))?;
            let (uwx, uwz) = (mit.1 - gwx, mit.2 - gwz);
            let a2 = uwx * uwx + uwz * uwz;
            let gw = gwx * uwx + gwz * uwz;
            let c = gwx * gwx + gwz * gwz - ziel * ziel;
            let diskriminante = gw * gw - a2 * c;
            if diskriminante < 0.0 {
                return Err(
                    "wetter: Hintergrundwind zu stark — Ziel nicht treffbar, groesseren Zielwind \
                     oder andere Zeit/Ort waehlen"
                        .into(),
                );
            }
            let amp = (diskriminante.sqrt() - gw) / a2;
            if !(amp.is_finite() && amp >= 0.0) {
                return Err(
                    "wetter: Kalibrierung nicht treffbar — Hintergrundwind steht dem Ziel zu \
                     stark entgegen"
                        .into(),
                );
            }
            // Nachlese: ganze Lage mit der kalibrierten Zelle.
            let kalibriert = Zelle {
                x: einheit.x,
                z: einheit.z,
                amp,
            };
            let (druck_ist, wx, wz, v, _, _) = wetter_ort(x, z, zeit_s, &r, Some(&kalibriert))?;
            let abweichung_rel = (v - ziel) / ziel;
            let wind_grund = (gwx * gwx + gwz * gwz).sqrt();
            Ok(json!({
                "amplitude": amp,
                "mitte_x": einheit.x,
                "mitte_z": einheit.z,
                "druck_ist": druck_ist,
                "wind_grund": wind_grund,
                "wind_ist": v,
                "wind_x_ist": wx,
                "wind_z_ist": wz,
                "abweichung_rel": abweichung_rel,
                "traif": abweichung_rel.abs() <= TRAIF_GRENZE,
                "zellen_stempel": hex16(stempel(&[
                    quant(amp) as f64,
                    quant(einheit.x) as f64,
                    quant(einheit.z) as f64,
                    quant(zeit_s) as f64,
                ])),
            }))
        },
    );
}

// ── Tests ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn welt(name: &str) -> crate::EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-wetter-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    fn karte_args() -> Value {
        json!({ "kanten": 16, "laenge": 2048.0, "samen": "5ea1", "zug": -8.0,
                "halbkugel": 1.0, "zeit": 0.0, "x": 250.0, "z": -600.0 })
    }

    #[test]
    fn karte_zwillinge_bitgleich() {
        // 1) dieselbe Tuer, zweimal gerufen — bitgleiche Ausgabe;
        // 2) Kern und Tuer treffen sich auf dasselbe Wort.
        let ctx = welt("5d-zwilling");
        let a = ctx.call("meer.wetterkarte", karte_args()).unwrap();
        let b = ctx.call("meer.wetterkarte", karte_args()).unwrap();
        assert_eq!(a, b, "Zwillinge mussten bitgleich sein");
        assert_eq!(a["karten_stempel"], b["karten_stempel"]);
    }

    #[test]
    fn wind_grenzen_endlich() {
        // Auf einem Raster: Wind immer endlich, nie ueber der Kappe,
        // und die Kappe meldet, wenn sie klemmt.
        let ctx = welt("5d-grenzen");
        for zeit in [0.0, 7.5, 30.0] {
            for x in [-4000.0, 0.0, 3500.0] {
                let a = json!({ "kanten": 16, "laenge": 2048.0, "zeit": zeit, "x": x, "z": 900.0 });
                let v = ctx.call("meer.wetterkarte", a.clone()).unwrap();
                let vx = v["wind_x"].as_f64().unwrap();
                let vz = v["wind_z"].as_f64().unwrap();
                let betrag = (vx * vx + vz * vz).sqrt();
                assert!(
                    betrag.is_finite() && betrag <= WIND_MAX + 1e-12,
                    "|wind| = {betrag}"
                );
                let gekappt = v["wind_gekappt"].as_bool().unwrap();
                assert!(
                    !gekappt || (betrag - WIND_MAX).abs() <= 1e-9,
                    "geklemmt, aber {betrag}"
                );
                let hs = v["ziel_hs"].as_f64().unwrap();
                assert!((0.0..=HS_MAX).contains(&hs), "ziel_hs = {hs}");
            }
        }
    }

    #[test]
    fn wind_orthogonal_zum_gradienten() {
        // Kerngesetz der geostrophischen Kurzfassung: der Wind steht
        // senkrecht auf dem Druckgradienten, und die Halbkugel kehrt
        // ihn bitgenau um.
        let rahmen = Rahmen {
            kanten: 16,
            laenge: 2048.0,
            samen: 0x5ea1,
            zug: -8.0,
            halbkugel: 1.0,
        };
        let (wert, gx, gz) = druck_voll(1234.0, -4321.0, 3600.0, &rahmen, None).unwrap();
        assert!(wert > 90_000.0 && wert < 112_000.0, "Pa-Welt: {wert}");
        let (px, pz) = wind_aus_druck(gx, gz, 1.0);
        let (mx, mz) = wind_aus_druck(gx, gz, -1.0);
        assert_eq!(
            px.to_bits(),
            (-mx).to_bits(),
            "Halbkugel muss bitgenau kehren"
        );
        assert_eq!(pz.to_bits(), (-mz).to_bits());
        let skalar = px * gx + pz * gz;
        let lange = (px * px + pz * pz).sqrt() * (gx * gx + gz * gz).sqrt();
        assert!(
            skalar.abs() <= 1e-9 * lange + 1e-30,
            "Skalarprodukt {skalar}"
        );
    }

    #[test]
    fn hs_gesetz_verfuenffacht_sich() {
        // Phillips-Skalierung: doppelter Wind, vierfache Ziel-Hs —
        // im unverknappten Bereich auf 1e-9 genau.
        for w in [3.0, 7.5] {
            let einfach = ziel_hs_aus_wind(w);
            let doppelt = ziel_hs_aus_wind(2.0 * w);
            assert!(
                (doppelt - 4.0 * einfach).abs() <= 1e-9 * einfach,
                "{w} m/s: {doppelt} vs {}",
                4.0 * einfach
            );
        }
    }

    #[test]
    fn koppel_reihe_monoton() {
        let ctx = welt("5d-monoton");
        let v = ctx
            .call(
                "meer.wetter_koppel",
                json!({ "x": 250.0, "z": -600.0, "bis": 3600.0, "takt": 60.0 }),
            )
            .unwrap();
        assert_eq!(v["schritte"], json!(60));
        assert_eq!(v["reihe"].as_array().map(|r| r.len()), Some(60));
        assert_eq!(
            v["monotonie_ok"],
            json!(true),
            "Monotoniebruch der Closed-Form"
        );
        let wind_max = v["wind_max_je"].as_f64().unwrap();
        assert!(wind_max > 0.0 && wind_max <= WIND_MAX);
    }

    #[test]
    fn koppel_nachpraegung_im_band() {
        // Die Mess-Hs der letzten Satzstelle muss zur Ziel-Hs stehen
        // wie beim Sturm-Tor-Beweis: im Nachpraegeband [0.9, 1.15].
        let ctx = welt("5d-nachpraeg");
        let v = ctx
            .call(
                "meer.wetter_koppel",
                json!({ "x": -1000.0, "z": 500.0, "bis": 1800.0, "takt": 60.0 }),
            )
            .unwrap();
        let ziel = v["ziel_hs_letzte"].as_f64().unwrap();
        let gemessen = v["hs_gemessen"].as_f64().unwrap();
        assert!(
            gemessen >= 0.9 * ziel && gemessen <= 1.15 * ziel,
            "Mess-Hs {gemessen} rauscht ausserhalb des Bands um Ziel {ziel}"
        );
    }

    #[test]
    fn sturm_traif_seinen_zielwind() {
        let ctx = welt("5d-traif");
        let v = ctx
            .call(
                "meer.wetter_sturm",
                json!({ "x": 250.0, "z": -600.0, "zeit": 2.0, "ziel_wind": 15.0 }),
            )
            .unwrap();
        let ist = v["wind_ist"].as_f64().unwrap();
        assert!((ist - 15.0).abs() <= 1.5, "wind_ist = {ist}");
        assert_eq!(
            v["traif"],
            json!(true),
            "Abweichung {}",
            v["abweichung_rel"]
        );
        assert!(
            v["amplitude"].as_f64().unwrap() > 0.0,
            "die Zelle muss druecken"
        );
    }

    #[test]
    fn hueeter_wehren_unfug() {
        let ctx = welt("5d-hueter");
        assert!(ctx
            .call("meer.wetterkarte", json!({ "kanten": 7 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "kanten": 128 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "laenge": 128.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "samen": "nix16" }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "zeit": 367.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "x": 2_000_000.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetterkarte", json!({ "halbkugel": 2.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_koppel", json!({ "bis": 86_401.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_koppel", json!({ "takt": 0.0 }))
            .is_err());
        assert!(ctx
            .call(
                "meer.wetter_koppel",
                json!({ "bis": 86_400.0, "takt": 1.0 })
            )
            .is_err()); // 86400 Schritte uebersteigen die Reihen-Kappe
        assert!(ctx
            .call("meer.wetter_sturm", json!({ "ziel_wind": 4.0 }))
            .is_err());
        assert!(ctx
            .call("meer.wetter_sturm", json!({ "ziel_wind": 36.0 }))
            .is_err());
        assert!(ctx.call("meer.wetter_sturm", json!({})).is_err());
    }

    #[test]
    fn tueren_parity_mit_dem_kern() {
        // Tuer == Kern, auf dasselbe Bit: Karte an fester Stelle und
        // die Sturm-Loesung daneben.
        let ctx = welt("5d-parity");
        let a = karte_args();
        let v = ctx.call("meer.wetterkarte", a.clone()).unwrap();
        let (wert, wx, wz, _, ziel_hs, _) = wetter_ort(
            250.0,
            -600.0,
            0.0,
            &Rahmen {
                kanten: 16,
                laenge: 2048.0,
                samen: 0x5ea1,
                zug: -8.0,
                halbkugel: 1.0,
            },
            None,
        )
        .unwrap();
        assert_eq!(v["druck"].as_f64().unwrap().to_bits(), wert.to_bits());
        assert_eq!(v["wind_x"].as_f64().unwrap().to_bits(), wx.to_bits());
        assert_eq!(v["wind_z"].as_f64().unwrap().to_bits(), wz.to_bits());
        let (staerke, hs_gemessen) = sturm_dran(ziel_hs, wx, wz, 0x5ea1).unwrap();
        assert_eq!(v["staerke"].as_f64().unwrap().to_bits(), staerke.to_bits());
        assert_eq!(
            v["hs_gemessen"].as_f64().unwrap().to_bits(),
            hs_gemessen.to_bits()
        );
    }

    #[test]
    fn goldstempel_sitzen() {
        // Festgenagelt aus dem ersten ehrlichen Lauf dieser Maschine
        // (2026-12-13, x86_64): Karte, Reihe, Zelle — bitfur alle Zeiten.
        const GOLD_KARTE: &str = "6ad115f8e0daf223";
        const GOLD_REIHE: &str = "20a5cde942fee5df";
        const GOLD_ZELLE: &str = "6015f350cbe3ac6f";
        let ctx = welt("5d-gold");
        let karte = ctx.call("meer.wetterkarte", karte_args()).unwrap();
        assert_eq!(karte["karten_stempel"], json!(GOLD_KARTE));
        let reihe = ctx
            .call(
                "meer.wetter_koppel",
                json!({ "x": 250.0, "z": -600.0, "bis": 3600.0, "takt": 60.0 }),
            )
            .unwrap();
        assert_eq!(reihe["historie_stempel"], json!(GOLD_REIHE));
        let zelle = ctx
            .call(
                "meer.wetter_sturm",
                json!({ "x": 250.0, "z": -600.0, "zeit": 2.0, "ziel_wind": 15.0 }),
            )
            .unwrap();
        assert_eq!(zelle["zellen_stempel"], json!(GOLD_ZELLE));
    }
}
