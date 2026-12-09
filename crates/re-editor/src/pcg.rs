//! M12-1: Beschreibung zuerst — das Dokument ist der Gesetzgeber,
//! der Keim wird abgeleitet, nie umgekehrt (Regel des Product Owners:
//! keine Seed-Lotterie).
//!
//! Die Grundbausteine, auf denen die ganze prozedurale Kette steht:
//!
//! * **Welten-ID** — ein Inhaltsadresse: FNV-1a über den kanonischen
//!   Text des Parameters-Dokuments (Schlüssel rekursiv sortiert,
//!   Einfügereihenfolge ist Rauschen).
//! * **Schicht-Namespaces** — jeder Schichtstrom wird aus dem Text
//!   *ihrer eigenen* Schicht gewürfelt. Wer eine Sektion editiert,
//!   würfelt nur diesen Strom neu; die übrigen Schichten bleiben
//!   zeichengleich.
//! * **Variationen** — „noch zehn davon“: ein Zähler hängt als
//!   Endung an den Dokument- bzw. Schichttext. Zähler 0 ist die
//!   Grundwelt.
//! * **Strom** — SplitMix64 auf dem abgeleiteten Keim; identisch auf
//!   jeder Plattform (derselbe geordnete Geist wie der
//!   Terrain-Rauschkern, hier ohne Gitter).
//!
//! Alles ist rein — ein Dokument hinein, Bytes heraus. Die Türen
//! `pcg.describe`, `pcg.strom`, `pcg.variation`, `pcg.feld` und
//! `pcg.chip` reichen den Kernel eins zu eins durch
//! (Paritäts-Doktrin: Maus und Agentin klicken dieselbe Tür).
//!
//! M12-2, der Generator-Kern, sitzt obendrauf: [`feld`] sampelt das
//! Rauschfeld einer Schicht *im Weltkoordinaten-Raum* (derselbe
//! Rauschkern wie das Terrain — ein Code, nie ein zweiter Weg), und
//! [`chip`] wertet Streuregeln auf dem abgeleiteten Schichtstrom aus:
//! lehnen-verwerfendes Setzen gedichtegesteuerter Punkte mit
//! Rauschmodulation, dazu ein **Inhaltsstempel** über den
//! quantisierten Punktlisten. Gleiche Beschreibung, gleicher Stempel
//! auf jeder Maschine — Multiplayer überträgt die Beschreibung (oder
//! ihre Inhaltsadresse), nie die Geometrie. Nur IEEE-Arithmetik und
//! Polynome, keine Transzendenten: bitstabil über Plattformen.

use serde_json::{json, Value};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};

/// Der Deskriptor der PCG-Stufe: alle Türen unter `pcg.`.
pub fn pcg_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-pcg".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "pcg.".into(),
        summary: "Prozedurale Welten: Parameters-Dokument, abgeleitete \
                  Welten-ID, Schicht-Namespaces, Variationen und \
                  Steuer-Bitmap-Karten mit Inpainting-Beweis"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `pcg.*`-Werkzeuge ueber die
/// Naht. Der Kernel ist rein — eine Zelle braucht es dafuer nicht.
pub struct PcgPlugin {
    desc: PluginDescriptor,
}

impl PcgPlugin {
    pub fn new() -> Self {
        Self {
            desc: pcg_descriptor(),
        }
    }
}

impl Default for PcgPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for PcgPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_pcg_tools(&mut seam);
        Ok(())
    }
}

/// Größenkappe des Dokument-Textes (64 KB) — schützt Hash und Report.
const MAX_DOK: usize = 64 * 1024;
/// Kappe der Stromlänge je Abhebung.
const MAX_ABHEB: usize = 1024;
/// Kappe der Kapitelkante (Meter) — Rauschen und Setzen bleiben begrenzt.
const MAX_KANTE: f64 = 512.0;
/// Erwartete Punkte je Kapitel — wer drüber will, muss dichten senken.
const MAX_PUNKTE: f64 = 2048.0;

/// FNV-1a (64 Bit) — plattformneutral, keine Fremdkiste.
fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn hex16(wert: u64) -> String {
    format!("{wert:016x}")
}

/// Kanonischer Text: Schlüssel rekursiv sortiert, kompakt. Gleiche
/// Bedeutung, gleiche Bytes — egal, in welcher Reihenfolge jemand
/// das Dokument tippte.
pub fn kanonisch(wert: &Value) -> String {
    fn sortiert(wert: &Value) -> Value {
        match wert {
            Value::Object(karten) => {
                let mut auf = serde_json::Map::new();
                for (schluessel, kind) in karten {
                    auf.insert(schluessel.clone(), sortiert(kind));
                }
                Value::Object(auf)
            }
            Value::Array(liste) => Value::Array(liste.iter().map(sortiert).collect()),
            other => other.clone(),
        }
    }
    sortiert(wert).to_string()
}

/// Prüft die Form und nennt die Schichten (die Schlüssel des
/// Wurzelobjekts). Kappe vor dem ersten Hash.
pub fn schichten(dok: &Value) -> Result<Vec<String>, String> {
    let karten = dok
        .as_object()
        .ok_or("Parameter-Dokument muss ein Objekt sein — Schichten sind seine Schluessel")?;
    if karten.is_empty() {
        return Err("Das Dokument traegt keine Schicht".to_string());
    }
    let text = dok.to_string();
    if text.len() > MAX_DOK {
        return Err(format!(
            "Dokument {} Byte uebersteigen die Kappe von {} KB",
            text.len(),
            MAX_DOK / 1024
        ));
    }
    // Der reservierte Karten-Schlüssel ist Steuerdaten, keine Schicht:
    // die Saat-Ableitung der Schichten bleibt unter sich.
    Ok(karten
        .keys()
        .filter(|k| k.as_str() != KARTEN_SCHLUESSEL)
        .cloned()
        .collect())
}

/// Die Welten-ID: Inhaltsadresse des ganzen Dokuments. Der
/// Variationszähler hängt als Endung an (0 = Grundwelt).
pub fn welt_id(dok: &Value, zaehler: u64) -> Result<String, String> {
    schichten(dok)?;
    let basis = kanonisch(dok);
    Ok(if zaehler == 0 {
        hex16(fnv1a(&basis))
    } else {
        hex16(fnv1a(&format!("{basis}#{zaehler}")))
    })
}

/// Der Keim einer Schicht: nur ihr eigener Text (plus
/// Variationsendung) würfelt ihren Strom. Andere Schichten bleiben
/// unangetastet, wenn sich diese hier ändert.
pub fn schicht_keim(dok: &Value, schicht: &str, zaehler: u64) -> Result<u64, String> {
    let wert = dok
        .as_object()
        .and_then(|karten| karten.get(schicht))
        .ok_or_else(|| format!("Schicht '{schicht}' fehlt im Dokument"))?;
    schichten(dok)?;
    let text = format!("{schicht}:{}", kanonisch(wert));
    Ok(if zaehler == 0 {
        fnv1a(&text)
    } else {
        fnv1a(&format!("{text}#{zaehler}"))
    })
}

/// SplitMix64 — der abgeleitete Strom. Gleicher Keim, gleiche Folge,
/// auf jeder Plattform.
pub fn strom(keim: u64, anzahl: usize) -> Vec<u64> {
    let mut x = keim;
    let mut zahlen = Vec::with_capacity(anzahl);
    for _ in 0..anzahl {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        zahlen.push(z ^ (z >> 31));
    }
    zahlen
}

/// Weltkoordinaten → Einheitskoordinaten des Rauschfelds: 64 m sind
/// eine Rauscheinheit, damit benachbarte Kapitel dasselbe Wellenbild
/// lesen. Der Wert liegt in [−0.5, 0.5]; nur IEEE-Arithmetik und
/// Polynome — bitstabil auf jeder Plattform.
pub fn feld(keim: u64, okaven: u32, x: f64, z: f64) -> Result<f64, String> {
    if !x.is_finite() || !z.is_finite() {
        return Err("Feldkoordinaten müssen endlich sein".to_string());
    }
    Ok(crate::terrain::rauschen(keim, okaven, (x / 64.0) as f32, (z / 64.0) as f32) as f64)
}

/// Ein Punkt des Generators — quantisiert auf Viertelmillimeter,
/// damit der Stempel überall dieselben Bytes sieht.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Punkt {
    pub x: i64,
    pub z: i64,
    pub skala: i64,
}

fn quant(wert: f64) -> i64 {
    (wert * 4096.0).round() as i64
}

// ── Steuer-Bitmap-Karten (Biom-Karten, Inpainting-Masken) ────────────

/// Reservierter Wurzel-Schlüssel des Dokuments: hier wohnen die
/// Steuer-Bitmap-Karten. Sie sind keine Schicht — die Saat-Ableitung
/// der Schichten bleibt davon unberührt, nur die Kapitel-Keims referenzierender
/// Schichten lesen die Karte.
pub const KARTEN_SCHLUESSEL: &str = "karten";
/// Grenzen der Kartenzelle in Meter.
const MIN_ZELLE: f64 = 0.0625;
const MAX_ZELLE: f64 = 4096.0;
/// Kappe je Seitenlänge und Gesamtzahl der Zellen einer Karte.
const MAX_SEITE: i64 = 256;
const MAX_ZELLEN: usize = 16_384;
/// Kappe der gelesenen Zellen je Kapitel — schützt den Stempel-
/// Haushalt großer Karten unter kleiner Zellkante.
const MAX_GELESENE_ZELLEN: usize = 4_096;
/// Marge (Blendrand) des Inpaintings in Meter: 0..=1024.
const MAX_MARGE: f64 = 1024.0;
/// Fensterhalbmesser des Inpainting-Beweises.
const MAX_RADIUS: i64 = 6;
/// Obergrenze der Kartenwerte und der Dichte-Faktoren.
const MAX_KARTEN_WERT: i64 = 1_000_000;
const MAX_FAKTOR: f64 = 8.0;

/// Nach erfolgreicher Prüfung: Maße und Daten einer Karte.
struct KartenMass {
    ux: f64,
    uz: f64,
    zelle: f64,
    breite: usize,
    hoehe: usize,
    werte: Vec<i64>,
}

/// Liest und prüft eine Karte aus dem Dokument. Form vor Breite:
/// Länge, Ganzzahligkeit und Kappen werden ehrlich abgewiesen.
fn karten_auslesen(dok: &Value, name: &str) -> Result<KartenMass, String> {
    let karten = dok
        .get(KARTEN_SCHLUESSEL)
        .and_then(|k| k.get(name))
        .ok_or_else(|| {
            format!("Karte '{name}' fehlt im Dokument (Schluessel {KARTEN_SCHLUESSEL})")
        })?;
    let ursprung = karten
        .get("ursprung")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 2)
        .ok_or("'ursprung' muss [x, z] sein")?;
    let ux = ursprung[0]
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or("'ursprung[0]' muss eine endliche Zahl sein")?;
    let uz = ursprung[1]
        .as_f64()
        .filter(|v| v.is_finite())
        .ok_or("'ursprung[1]' muss eine endliche Zahl sein")?;
    let zelle = karten
        .get("zelle")
        .and_then(|v| v.as_f64())
        .filter(|v| (MIN_ZELLE..=MAX_ZELLE).contains(v))
        .ok_or(format!(
            "'zelle' muss zwischen {MIN_ZELLE} und {MAX_ZELLE} Metern liegen"
        ))?;
    let seite = |name: &str| -> Result<usize, String> {
        let v = karten
            .get(name)
            .and_then(|v| v.as_i64())
            .filter(|v| *v >= 1 && *v <= MAX_SEITE)
            .ok_or(format!(
                "'{name}' muss eine ganze Zahl von 1 bis {MAX_SEITE} sein"
            ))?;
        Ok(v as usize)
    };
    let breite = seite("breite")?;
    let hoehe = seite("hoehe")?;
    if breite * hoehe > MAX_ZELLEN {
        return Err(format!(
            "Karte hat {} Zellen ueber der Kappe {MAX_ZELLEN}",
            breite * hoehe
        ));
    }
    let werte: Vec<i64> = karten
        .get("werte")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == breite * hoehe)
        .ok_or(format!(
            "'werte' muss genau breite*hoehe = {} Zahlen enthalten",
            breite * hoehe
        ))?
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|v| *v >= 0 && *v <= MAX_KARTEN_WERT)
                .ok_or_else(|| "Kartenwerte müssen ganze Zahlen von 0 bis 1000000 sein".to_string())
        })
        .collect::<Result<_, _>>()?;
    Ok(KartenMass {
        ux,
        uz,
        zelle,
        breite,
        hoehe,
        werte,
    })
}

/// Die Kartennamen des Dokuments, sortiert — ehrliche Reportliste.
pub fn karten_namen(dok: &Value) -> Vec<String> {
    let mut namen: Vec<String> = dok
        .get(KARTEN_SCHLUESSEL)
        .and_then(|k| k.as_object())
        .map(|k| k.keys().cloned().collect())
        .unwrap_or_default();
    namen.sort();
    namen
}

/// Weltkoordinaten → Zellenindex (auch außerhalb der Karte — der
/// Aufrufer prüft die Grenze). Nur IEEE-Arithmetik, überall gleich.
fn zellen_index(m: &KartenMass, x: f64, z: f64) -> (i64, i64) {
    let ix = ((x - m.ux) / m.zelle).floor() as i64;
    let iz = ((z - m.uz) / m.zelle).floor() as i64;
    (ix, iz)
}

/// Die Karte an einer Weltkoordinate abtasten: Wert und Zelle;
/// außerhalb meldet sie 'innerhalb: false' statt zu raten.
pub fn karten_abtasten(dok: &Value, name: &str, x: f64, z: f64) -> Result<Value, String> {
    if !x.is_finite() || !z.is_finite() {
        return Err("Abtastkoordinaten müssen endlich sein".to_string());
    }
    let m = karten_auslesen(dok, name)?;
    let (ix, iz) = zellen_index(&m, x, z);
    let innen = ix >= 0 && iz >= 0 && (ix as usize) < m.breite && (iz as usize) < m.hoehe;
    Ok(json!({
        "karte": name,
        "koordinaten": [x, z],
        "zelle": [ix, iz],
        "innerhalb": innen,
        "wert": if innen { json!(m.werte[iz as usize * m.breite + ix as usize]) } else { Value::Null },
    }))
}

/// Stempel einer Kartenregion zwischen zwei Weltkoordinaten: nur die
/// überlappenden Zellen wandern in den Hash, zeilenmajor und
/// indexfest — derselbe Rechenweg, den Maler und Leser gehen.
/// Rückgabe: (Stempel, gelesene Zellen).
pub fn karten_region_stempel(
    dok: &Value,
    name: &str,
    minx: f64,
    minz: f64,
    maxx: f64,
    maxz: f64,
) -> Result<(String, usize), String> {
    let m = karten_auslesen(dok, name)?;
    // Halb-offene Zellen [Start, Ende): eine Region liest eine Zelle nur,
    // wenn sie sie mit positiver Breite überlappen — wer nur die Kante
    // streift, liest nicht mit. Nur IEEE-Arithmetik, überall gleich.
    let x_lo = minx.min(maxx);
    let x_hi = minx.max(maxx);
    let z_lo = minz.min(maxz);
    let z_hi = minz.max(maxz);
    let ix0 = ((x_lo - m.ux) / m.zelle).floor() as i64;
    let ix1 = ((x_hi - m.ux) / m.zelle).ceil() as i64 - 1;
    let iz0 = ((z_lo - m.uz) / m.zelle).floor() as i64;
    let iz1 = ((z_hi - m.uz) / m.zelle).ceil() as i64 - 1;
    // Berührt die Region die Karte nicht einmal? Dann liest sie nichts.
    let beruehrt = ix1 >= 0 && iz1 >= 0 && ix0 < m.breite as i64 && iz0 < m.hoehe as i64;
    if !beruehrt {
        return Ok((hex16(fnv1a("leere region")), 0));
    }
    let a = ix0.max(0);
    let b = ix1.min(m.breite as i64 - 1);
    let c = iz0.max(0);
    let d = iz1.min(m.hoehe as i64 - 1);
    let anzahl = ((b - a + 1) * (d - c + 1)) as usize;
    if anzahl > MAX_GELESENE_ZELLEN {
        return Err(format!(
            "Region liest {anzahl} Karten-Zellen ueber der Kappe {MAX_GELESENE_ZELLEN} — grobere Karte oder kleinere Marge"
        ));
    }
    let mut text = String::new();
    for iz in c..=d {
        for ix in a..=b {
            text.push_str(&format!(
                "{};{};{};",
                ix,
                iz,
                m.werte[iz as usize * m.breite + ix as usize]
            ));
        }
    }
    Ok((hex16(fnv1a(&text)), anzahl))
}

/// Der Kapitel-Keim: ohne Karte wie eh und je (`keim#cx,cz`), mit
/// Kartenreferenz zusätzlich der Stempel der Region, die das Kapitel
/// samt Marge liest — genau daran hängt das Inpainting-Versprechen:
/// Wer außerhalb dieser Region malt, ruehrt den Keim nicht an.
/// Rückgabe: (Keim, Regions-Report {Stempel, gelesene Zellen}).
fn kapitel_keim(
    dok: &Value,
    keim: u64,
    schicht: &str,
    cx: i64,
    cz: i64,
    kante: f64,
) -> Result<(u64, Option<(String, usize)>), String> {
    let reg = dok
        .as_object()
        .and_then(|k| k.get(schicht))
        .ok_or_else(|| format!("Schicht '{schicht}' fehlt im Dokument"))?;
    let name = match reg.get("karte") {
        None | Some(Value::Null) => {
            return Ok((fnv1a(&format!("{}#{cx},{cz}", hex16(keim))), None));
        }
        Some(v) => v
            .as_str()
            .ok_or("'karte' muss ein Kartenname (String) sein")?,
    };
    let marge = reg
        .get("marge")
        .map(|v| {
            v.as_f64()
                .filter(|v| v.is_finite() && *v >= 0.0)
                .map(|v| v.min(MAX_MARGE))
                .ok_or("'marge' muss eine Zahl von 0 bis 1024 sein")
        })
        .transpose()?
        .unwrap_or(0.0);
    let (stempel, anzahl) = karten_region_stempel(
        dok,
        name,
        cx as f64 * kante - marge,
        cz as f64 * kante - marge,
        (cx as f64 + 1.0) * kante + marge,
        (cz as f64 + 1.0) * kante + marge,
    )?;
    Ok((
        fnv1a(&format!("{}#{cx},{cz}@{}", hex16(keim), stempel)),
        Some((stempel, anzahl)),
    ))
}

/// Der Inpainting-Beweis: ein Kartenfeld wird übermalt (Index und
/// neuer Wert) — welche Kapitel würfeln neu, welche bleiben gleich?
/// Nur deren Keim liest die gemalte Zelle (plus Marge); alle anderen
/// behalten zeichengleiche Keime, und Determinismus heißt: gleicher
/// Keim, gleiche Punkte. Die Welten-ID als Inhaltsadresse des ganzen
/// Dokuments ändert sich naturgemäß immer — das ist Adressierung,
/// keine Neuberechnung der fernen Kapitel.
pub fn inpaint_beweis(
    dok: &Value,
    schicht: &str,
    zaehler: u64,
    kante: f64,
    radius: i64,
    zelle: (i64, i64),
    neuer_wert: i64,
) -> Result<Value, String> {
    if !(4.0..=MAX_KANTE).contains(&kante) {
        return Err(format!("Kapitelkante {kante} ausserhalb 4..={MAX_KANTE}"));
    }
    if !(1..=MAX_RADIUS).contains(&radius) {
        return Err(format!("Beweisradius {radius} ausserhalb 1..={MAX_RADIUS}"));
    }
    if !(0..=MAX_KARTEN_WERT).contains(&neuer_wert) {
        return Err(format!("neuer Wert ausserhalb 0..={MAX_KARTEN_WERT}"));
    }
    let keim = schicht_keim(dok, schicht, zaehler)?;
    let reg = dok
        .as_object()
        .and_then(|k| k.get(schicht))
        .ok_or_else(|| format!("Schicht '{schicht}' fehlt im Dokument"))?;
    let name = reg.get("karte").and_then(|v| v.as_str()).ok_or(
        "Die Schicht muss eine Karte referenzieren ('karte'), sonst gibt es nichts zu übermalen",
    )?;
    let m = karten_auslesen(dok, name)?;
    let (ix, iz) = zelle;
    if ix < 0 || iz < 0 || ix >= m.breite as i64 || iz >= m.hoehe as i64 {
        return Err(format!(
            "Zelle ({ix},{iz}) liegt ausserhalb der Karte ({}x{})",
            m.breite, m.hoehe
        ));
    }
    let mut neu = dok.clone();
    neu[KARTEN_SCHLUESSEL][name]["werte"][iz as usize * m.breite + ix as usize] = json!(neuer_wert);
    // Fenster um das Kapitel, das den Zellmittelpunkt trägt.
    let mx = m.ux + (ix as f64 + 0.5) * m.zelle;
    let mz = m.uz + (iz as f64 + 0.5) * m.zelle;
    let cx0 = (mx / kante).floor() as i64;
    let cz0 = (mz / kante).floor() as i64;
    let mut geroellt: Vec<Value> = Vec::new();
    let mut gleich = 0usize;
    let mut gesamt = 0usize;
    for cz in (cz0 - radius)..=(cz0 + radius) {
        for cx in (cx0 - radius)..=(cx0 + radius) {
            let alt = kapitel_keim(dok, keim, schicht, cx, cz, kante)?.0;
            let jetzt = kapitel_keim(&neu, keim, schicht, cx, cz, kante)?.0;
            gesamt += 1;
            if alt != jetzt {
                geroellt.push(json!([cx, cz]));
            } else {
                gleich += 1;
            }
        }
    }
    Ok(json!({
        "karte": name,
        "zelle": [ix, iz],
        "neuer_wert": neuer_wert,
        "radius": radius,
        "kante": kante,
        "geroellt": geroellt,
        "anzahl_geroellt": geroellt.len(),
        "anzahl_gleich": gleich,
        "gesamt": gesamt,
        "welt_id_alt": welt_id(dok, zaehler)?,
        "welt_id_neu": welt_id(&neu, zaehler)?,
        "regel": "Nur Kapitel, deren Keim die gemalte Zelle (plus Marge) liest, wuerfeln neu — der Rest bleibt keimgleich und damit punktgleich.",
    }))
}

/// Ein Kapitel Streuung: die Schicht trägt die Regel (`dichte`,
/// `okaven`, `skala_min`, `skala_max`). Gewürfelt wird auf dem
/// Schichtstrom, namespaceiert pro Kapitel — Nachbarkapitel rühren
/// einander nicht an. Der Rückgabe-Wert trägt die Punkte und den
/// Inhaltsstempel: gleiche Beschreibung, gleiche Punkte, jede
/// Maschine dasselbe Bild.
pub fn chip(
    dok: &Value,
    schicht: &str,
    zaehler: u64,
    cx: i64,
    cz: i64,
    kante: f64,
) -> Result<Value, String> {
    let keim = schicht_keim(dok, schicht, zaehler)?;
    if !(4.0..=MAX_KANTE).contains(&kante) {
        return Err(format!("Kapitelkante {kante} ausserhalb 4..={MAX_KANTE}"));
    }
    if cx.abs() > 1_000_000 || cz.abs() > 1_000_000 {
        return Err("Kapitelkoordinaten uebersteigen 1e6".to_string());
    }
    let reg = dok
        .as_object()
        .and_then(|k| k.get(schicht))
        .ok_or_else(|| format!("Schicht '{schicht}' fehlt im Dokument"))?;
    let zahl = |name: &str, default: f64| -> Result<f64, String> {
        match reg.get(name) {
            None | Some(Value::Null) => Ok(default),
            Some(v) => v
                .as_f64()
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("'{name}' muss eine Zahl sein")),
        }
    };
    let dichte = zahl("dichte", 0.002)?;
    let okaven = zahl("okaven", 3.0)?.clamp(1.0, 6.0) as u32;
    let s_min = zahl("skala_min", 0.75)?;
    let s_max = zahl("skala_max", 1.25)?;
    if dichte < 0.0 {
        return Err("'dichte' muss >= 0 sein".to_string());
    }
    if s_min < 0.0 || s_max < s_min {
        return Err("skala_min/skala_max unsinnig".to_string());
    }
    // Dichte-Rezepte: die Dichte-Regeln der Dichte-Graphik — Liste von
    // [Kartenwert, Faktor]; außerhalb (oder ohne Treffer) gilt
    // 'sonst_faktor'. Ohne Kartenreferenz bleibt alles beim Alten.
    let mut rezete: Vec<(i64, f64)> = Vec::new();
    match reg.get("dichte_rezete") {
        None | Some(Value::Null) => {}
        Some(liste) => {
            let paare = liste
                .as_array()
                .ok_or("'dichte_rezete' muss eine Liste von [wert, faktor] sein")?;
            if paare.len() > 64 {
                return Err("'dichte_rezete' uebersteigt 64 Regeln".to_string());
            }
            for par in paare {
                let a = par.as_array().ok_or("Regel muss [wert, faktor] sein")?;
                if a.len() != 2 {
                    return Err("Regel muss [wert, faktor] sein".to_string());
                }
                let w = a[0].as_i64().ok_or("Regelwert muss eine ganze Zahl sein")?;
                let f = a[1]
                    .as_f64()
                    .filter(|v| v.is_finite() && *v >= 0.0 && *v <= MAX_FAKTOR)
                    .ok_or(format!(
                        "Regelfaktor muss eine Zahl von 0 bis {MAX_FAKTOR} sein"
                    ))?;
                rezete.push((w, f));
            }
        }
    }
    let sonst_faktor = match reg.get("sonst_faktor") {
        None | Some(Value::Null) => 1.0,
        Some(v) => v
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.0 && *v <= MAX_FAKTOR)
            .ok_or(format!(
                "'sonst_faktor' muss eine Zahl von 0 bis {MAX_FAKTOR} sein"
            ))?,
    };
    let karten_referenz: Option<String> = match reg.get("karte") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_str()
                .ok_or("'karte' muss ein Kartenname (String) sein")?
                .to_string(),
        ),
    };
    // Formprüfung der referenzierten Karte — wer auf eine fehlende
    // oder krumme Karte zeigt, bekommt hier die ehrliche Absage.
    // Dieselben Maße benutzt gleich auch der Dichte-Faktor.
    let masse = karten_referenz
        .as_deref()
        .map(|name| karten_auslesen(dok, name))
        .transpose()?;
    let dichte_faktor = |wx: f64, wz: f64| -> f64 {
        let m = match &masse {
            Some(m) => m,
            None => return 1.0,
        };
        let (ix, iz) = zellen_index(m, wx, wz);
        if ix < 0 || iz < 0 || ix >= m.breite as i64 || iz >= m.hoehe as i64 {
            return sonst_faktor;
        }
        let wert = m.werte[iz as usize * m.breite + ix as usize];
        match rezete.iter().find(|(w, _)| *w == wert) {
            Some((_, f)) => *f,
            None => sonst_faktor,
        }
    };
    let erwartet = dichte * kante * kante;
    if erwartet > MAX_PUNKTE {
        return Err(format!(
            "erwartete Punkte {erwartet:.0} uebersteigen die Kappe {MAX_PUNKTE:.0} (dichte senken oder kante kleiner)"
        ));
    }
    // Ablehnungsprobe mit festem Budget — endet immer.
    let budget = ((erwartet * 4.0).ceil() as usize).clamp(64, 16_384);
    let (kapitel_keim, regions_report) = kapitel_keim(dok, keim, schicht, cx, cz, kante)?;
    let wurfe = strom(kapitel_keim, budget * 4);
    let u = |i: usize| -> f64 { (wurfe[i] >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0) };
    let mut punkte: Vec<Punkt> = Vec::new();
    let mut i = 0usize;
    for _n in 0..budget {
        let fx = u(i);
        let fz = u(i + 1);
        i += 2;
        let wx = (cx as f64 + fx) * kante;
        let wz = (cz as f64 + fz) * kante;
        // Rauschmodulation: 0.5..=1.5 der Nenn-Dichte, wellig im Feld.
        // Mit Karte wirkt zusätzlich das Dichte-Rezept der Zelle (sonst
        // 'sonst_faktor'); ohne Karte ist der Faktor exakt 1.0.
        let modulation = 1.0 + feld(keim, okaven, wx, wz)?;
        let p_annahme =
            ((dichte * kante * kante / budget as f64) * modulation * dichte_faktor(wx, wz))
                .min(1.0);
        if u(i) < p_annahme {
            let s = u(i + 1);
            punkte.push(Punkt {
                x: quant(wx),
                z: quant(wz),
                skala: quant(s_min + (s_max - s_min) * s),
            });
        }
        i += 2;
    }
    let text: String = punkte
        .iter()
        .map(|pt| format!("{},{},{};", pt.x, pt.z, pt.skala))
        .collect();
    let stempel = hex16(fnv1a(&text));
    let mut meldung = json!({
        "kapitel": [cx, cz],
        "kante": kante,
        "schicht": schicht,
        "zaehler": zaehler,
        "keim": hex16(keim),
        "punkte_erwartet": erwartet,
        "anzahl": punkte.len(),
        "stempel": stempel,
        "punkte": punkte.iter().map(|pt| json!([pt.x, pt.z, pt.skala])).collect::<Vec<_>>(),
    });
    if let (Some(name), Some((regions_stempel, anzahl))) = (&karten_referenz, &regions_report) {
        meldung["karte"] = json!({
            "name": name,
            "region_stempel": regions_stempel,
            "zellen_gelesen": anzahl,
        });
    }
    Ok(meldung)
}

/// Hängt die PCG-Werkzeuge an die Naht — reine Adressaten des
/// Dokuments, keine eigene Zelle nötig.
pub fn register_pcg_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "pcg.describe",
            "Das Parameters-Dokument melden: Welten-ID (Inhaltsadresse), Schichten und je ihr Schicht-Keim — Formprüfung inklusive",
            json!({ "typ": "object", "felder": { "dokument": {} } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let liste = schichten(dok)?;
            let grund = welt_id(dok, 0)?;
            let keime: serde_json::Map<String, Value> = liste
                .iter()
                .map(|s| {
                    (
                        s.clone(),
                        json!(hex16(schicht_keim(dok, s, 0).unwrap_or_default())),
                    )
                })
                .collect();
            Ok(json!({
                "welt_id": grund,
                "schichten": liste,
                "schicht_keime": keime,
                "karten": karten_namen(dok),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.strom",
            "Den abgeleiteten Zufallsstrom einer Schicht abheben: 'dokument', 'schicht', optional 'zaehler' (Variation, 0 = Grundwelt) und 'anzahl' (bis 1024) — gleicher Keim, gleiche Folge, auf jeder Maschine",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "zaehler": { "typ": "number" },
                "anzahl": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let schicht = args
                .get("schicht")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'schicht' fehlt")?;
            let zaehler = args
                .get("zaehler")
                .map(|v| {
                    v.as_f64()
                        .filter(|z| z.is_finite() && *z >= 0.0)
                        .map(|z| z as u64)
                        .ok_or("'zaehler' muss eine Zahl >= 0 sein")
                })
                .transpose()?
                .unwrap_or(0);
            let anzahl = args
                .get("anzahl")
                .map(|v| {
                    v.as_f64()
                        .filter(|z| z.is_finite() && *z >= 1.0 && *z <= MAX_ABHEB as f64)
                        .map(|z| z as usize)
                        .ok_or(format!("'anzahl' muss eine Zahl von 1 bis {MAX_ABHEB} sein"))
                })
                .transpose()?
                .unwrap_or(8);
            let keim = schicht_keim(dok, schicht, zaehler)?;
            Ok(json!({
                "schicht": schicht,
                "zaehler": zaehler,
                "keim": hex16(keim),
                "zahlen": strom(keim, anzahl).iter().map(|z| json!(hex16(*z))).collect::<Vec<_>>(),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.variation",
            "„Noch zehn davon“: die Welten-IDs der Variationen eines Dokuments — Zaehler 0 ist die Grundwelt, jede Endung wuerfelt alle Stroeme neu",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "anzahl": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let anzahl = args
                .get("anzahl")
                .map(|v| {
                    v.as_f64()
                        .filter(|z| z.is_finite() && *z >= 1.0 && *z <= 20.0)
                        .map(|z| z as u64)
                        .ok_or("'anzahl' muss eine Zahl von 1 bis 20 sein")
                })
                .transpose()?
                .unwrap_or(10);
            let grund = welt_id(dok, 0)?;
            let variationen: Vec<Value> = (0..anzahl)
                .map(|z| json!({ "zaehler": z, "welt_id": welt_id(dok, z).unwrap_or_default() }))
                .collect();
            Ok(json!({ "grund_id": grund, "variationen": variationen }))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.feld",
            "Das Rauschfeld einer Schicht an einer Weltkoordinate sampeln: 'dokument', 'schicht', 'x', 'z', optional 'zaehler' und 'okaven' — derselbe Rauschkern wie das Terrain, bitstabil auf jeder Plattform",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "zaehler": { "typ": "number" },
                "okaven": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let schicht = args
                .get("schicht")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'schicht' fehlt")?;
            let zaehler = args
                .get("zaehler")
                .and_then(|v| v.as_f64())
                .filter(|z| z.is_finite() && *z >= 0.0)
                .map(|z| z as u64)
                .unwrap_or(0);
            let okaven = args
                .get("okaven")
                .and_then(|v| v.as_f64())
                .map(|o| o.clamp(1.0, 6.0) as u32)
                .unwrap_or(3);
            let x = args
                .get("x")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'x' fehlt")?;
            let z = args
                .get("z")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'z' fehlt")?;
            let keim = schicht_keim(dok, schicht, zaehler)?;
            let wert = feld(keim, okaven, x, z)?;
            Ok(json!({ "schicht": schicht, "koordinaten": [x, z], "wert": wert }))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.chip",
            "Ein Kapitel Streuung deterministisch erzeugen: 'dokument', 'schicht', 'cx', 'cz', optional 'kante' (4..=512 m) und 'zaehler' — die Schicht traegt die Regel (dichte, okaven, skala_min, skala_max) und darf eine Karte referenzieren ('karte', 'marge', 'dichte_rezete', 'sonst_faktor'): dann haengt ihr Kapitel-Keim am Regions-Stempel der Karte, und die Punkte werden nach den Dichte-Rezepten der ueberstrichenen Zellen gewichtet; Punkte sind auf Viertelmillimeter gequantelt, der Inhaltsstempel beweist: gleiche Beschreibung, gleiche Punkte, auf jeder Maschine",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "cx": { "typ": "number" },
                "cz": { "typ": "number" },
                "kante": { "typ": "number" },
                "zaehler": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let schicht = args
                .get("schicht")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'schicht' fehlt")?;
            let punkt = |name: &str| -> Result<i64, String> {
                args.get(name)
                    .and_then(|v| v.as_f64())
                    .filter(|v| v.is_finite() && v.fract() == 0.0)
                    .map(|v| v as i64)
                    .ok_or_else(|| format!("'{name}' muss eine ganze Zahl sein"))
            };
            let kante = args.get("kante").and_then(|v| v.as_f64()).unwrap_or(64.0);
            let zaehler = args
                .get("zaehler")
                .and_then(|v| v.as_f64())
                .filter(|z| z.is_finite() && *z >= 0.0)
                .map(|z| z as u64)
                .unwrap_or(0);
            chip(dok, schicht, zaehler, punkt("cx")?, punkt("cz")?, kante)
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.karte",
            "Eine Steuer-Bitmap-Karte des Dokuments melden (Biom-Karte, Maske): 'dokument', 'karte' — Maße, Zellzahl, Inhaltsstempel und Wertevorrat; Karten wohnen im reservierten Schluessel 'karten' und sind keine Schicht",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "karte": { "typ": "string" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("karte")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'karte' fehlt")?;
            let m = karten_auslesen(dok, name)?;
            let min = m.werte.iter().min().copied().unwrap_or(0);
            let max = m.werte.iter().max().copied().unwrap_or(0);
            let stempel = hex16(fnv1a(
                &dok.get(KARTEN_SCHLUESSEL)
                    .and_then(|k| k.get(name))
                    .map(kanonisch)
                    .unwrap_or_default(),
            ));
            Ok(json!({
                "karte": name,
                "ursprung": [m.ux, m.uz],
                "zelle": m.zelle,
                "breite": m.breite,
                "hoehe": m.hoehe,
                "zellen": m.breite * m.hoehe,
                "werte_min": min,
                "werte_max": max,
                "stempel": stempel,
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.wert",
            "Eine Karten an einer Weltkoordinate abtasten: 'dokument', 'karte', 'x', 'z' — meldet Wert und Zellindex; außerhalb der Karte ehrlich 'innerhalb: false' statt geraten",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "karte": { "typ": "string" },
                "x": { "typ": "number" },
                "z": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("karte")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'karte' fehlt")?;
            let x = args
                .get("x")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'x' fehlt")?;
            let z = args
                .get("z")
                .and_then(|v| v.as_f64())
                .ok_or("Parameter 'z' fehlt")?;
            karten_abtasten(dok, name, x, z)
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.inpaint",
            "Das Inpainting-Versprechen im Fenster beweisen: 'dokument', 'schicht', 'zelle' [ix,iz], 'neuer_wert', optional 'radius' (1..=6), 'kante' und 'zaehler' — malt die Zelle um und meldet, welche Kapitel neu wuerfeln (nur die, deren Keim die Zone plus Marge liest) und welche keimgleich ruhen",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "zelle": {},
                "neuer_wert": { "typ": "number" },
                "radius": { "typ": "number" },
                "kante": { "typ": "number" },
                "zaehler": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let schicht = args
                .get("schicht")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'schicht' fehlt")?;
            let zelle = args
                .get("zelle")
                .and_then(|v| v.as_array())
                .filter(|a| a.len() == 2)
                .ok_or("'zelle' muss [ix, iz] sein")?;
            let ganzzahl = |v: &Value, name: &str| -> Result<i64, String> {
                v.as_i64()
                    .filter(|v| v.abs() <= 1_000_000)
                    .ok_or(format!("'{name}' muss eine ganze Zahl sein"))
            };
            let neuer_wert = args
                .get("neuer_wert")
                .and_then(|v| v.as_i64())
                .ok_or("'neuer_wert' muss eine ganze Zahl sein")?;
            let radius = args
                .get("radius")
                .and_then(|v| v.as_i64())
                .unwrap_or(2);
            let kante = args.get("kante").and_then(|v| v.as_f64()).unwrap_or(64.0);
            let zaehler = args
                .get("zaehler")
                .and_then(|v| v.as_f64())
                .filter(|z| z.is_finite() && *z >= 0.0)
                .map(|z| z as u64)
                .unwrap_or(0);
            inpaint_beweis(
                dok,
                schicht,
                zaehler,
                kante,
                radius,
                (ganzzahl(&zelle[0], "zelle[0]")?, ganzzahl(&zelle[1], "zelle[1]")?),
                neuer_wert,
            )
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;
    use std::sync::Arc;

    fn dokument(boden: &str) -> Value {
        json!({
            "gelaende": { "okaven": 4, "hoehe": 12.0 },
            "streusaat": { "dichte": 0.3, "art": boden },
        })
    }

    fn welt(name: &str) -> EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-pcg-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    #[test]
    fn kanonischer_text_traegt_keine_einfuere_reihenfolge() {
        let a = json!({ "b": { "y": 2, "x": 1 }, "a": [3, { "k": 1, "j": 2 }] });
        let b = json!({ "a": [3, { "j": 2, "k": 1 }], "b": { "x": 1, "y": 2 } });
        assert_eq!(kanonisch(&a), kanonisch(&b));
        assert_eq!(
            welt_id(&a, 0).unwrap(),
            welt_id(&b, 0).unwrap(),
            "Inhaltsadresse: gleicher Inhalt, gleiche ID"
        );
    }

    #[test]
    fn schicht_aendert_nur_ihren_eigenen_strom() {
        let grund = dokument("eiche");
        let editiert = dokument("buche");
        // Die editierte Schicht würfelt sich neu …
        assert_ne!(
            schicht_keim(&grund, "streusaat", 0).unwrap(),
            schicht_keim(&editiert, "streusaat", 0).unwrap()
        );
        // … die unberührte Schicht bleibt zeichengleich — Namespace-Trick.
        assert_eq!(
            schicht_keim(&grund, "gelaende", 0).unwrap(),
            schicht_keim(&editiert, "gelaende", 0).unwrap()
        );
        assert_eq!(
            strom(schicht_keim(&grund, "gelaende", 0).unwrap(), 16),
            strom(schicht_keim(&editiert, "gelaende", 0).unwrap(), 16)
        );
        // Und die Inhaltsadresse des Ganzen folgt jeder Änderung.
        assert_ne!(welt_id(&grund, 0).unwrap(), welt_id(&editiert, 0).unwrap());
    }

    #[test]
    fn variation_sind_gezaehlte_welten_und_frische_stroeme() {
        let dok = dokument("eiche");
        let grund = welt_id(&dok, 0).unwrap();
        let erste = welt_id(&dok, 1).unwrap();
        assert_ne!(grund, erste);
        assert_eq!(grund, welt_id(&dok, 0).unwrap(), "Zähler 0 ist stabil");
        assert_ne!(
            schicht_keim(&dok, "gelaende", 0).unwrap(),
            schicht_keim(&dok, "gelaende", 1).unwrap(),
            "Variation wuerfelt jeden Schichtstrom neu"
        );
    }

    #[test]
    fn formpruefung_wehrt_unfug_ab() {
        assert!(schichten(&json!([1, 2])).is_err());
        assert!(schichten(&json!({})).is_err());
        assert!(welt_id(&json!("text"), 0).is_err());
        // Über die Kappe: 100 KB Ballast in einer Schicht.
        let dick = json!({ "schwer": { "daten": "x".repeat(100 * 1024) } });
        let fehler = schichten(&dick).unwrap_err();
        assert!(fehler.contains("Kappe"), "{fehler}");
    }

    #[test]
    fn tueren_reichen_den_kernel_durch() {
        let ctx = welt("tueren");
        let dok = dokument("eiche");
        let bericht = ctx
            .call("pcg.describe", json!({ "dokument": dok }))
            .unwrap();
        assert_eq!(bericht["welt_id"], json!(welt_id(&dok, 0).unwrap()));
        assert_eq!(bericht["schichten"], json!(["gelaende", "streusaat"]));
        assert_eq!(
            bericht["schicht_keime"]["gelaende"],
            json!(hex16(schicht_keim(&dok, "gelaende", 0).unwrap()))
        );
        let abflug = ctx
            .call(
                "pcg.strom",
                json!({ "dokument": dok, "schicht": "gelaende", "anzahl": 4 }),
            )
            .unwrap();
        assert_eq!(
            abflug["zahlen"],
            json!(strom(schicht_keim(&dok, "gelaende", 0).unwrap(), 4)
                .iter()
                .map(|z| hex16(*z))
                .collect::<Vec<_>>())
        );
        let var = ctx
            .call("pcg.variation", json!({ "dokument": dok, "anzahl": 3 }))
            .unwrap();
        assert_eq!(var["grund_id"], json!(welt_id(&dok, 0).unwrap()));
        assert_eq!(var["variationen"].as_array().unwrap().len(), 3);
        // Unbekannte Schicht: ehrliche Absage.
        assert!(ctx
            .call("pcg.strom", json!({ "dokument": dok, "schicht": "nix" }))
            .is_err());
        // Ohne Dokument: Absage, bevor irgendein Hashing beginnt.
        assert!(ctx.call("pcg.describe", json!({})).is_err());
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    // ── M12-2: Generator-Kern ─────────────────────────────────────────

    fn streusaat(dichte: f64) -> Value {
        json!({
            "gelaende": { "okaven": 4, "hoehe": 12.0 },
            "streusaat": { "dichte": dichte, "okaven": 3, "skala_min": 0.8, "skala_max": 1.2 },
        })
    }

    #[test]
    fn chip_stempel_ist_stabil_und_kapitel_sind_verschieden() {
        let dok = streusaat(0.004);
        let a = chip(&dok, "streusaat", 0, 3, -2, 64.0).unwrap();
        let b = chip(&dok, "streusaat", 0, 3, -2, 64.0).unwrap();
        assert_eq!(a, b, "gleiche Beschreibung, gleiche Punkte — immer");
        assert!(
            a["anzahl"].as_u64().unwrap() > 0,
            "Nullpunkte waeren ein Feind"
        );
        let nachbar = chip(&dok, "streusaat", 0, 4, -2, 64.0).unwrap();
        assert_ne!(
            a["stempel"], nachbar["stempel"],
            "benachbarte Kapitel wuerfeln sich verschieden"
        );
        // Points are quantized integers.
        let p0 = &a["punkte"][0];
        assert!(
            p0[0].as_i64().is_some() && p0[1].as_i64().is_some() && p0[2].as_i64().is_some(),
            "Punkte werden gequantelt geliefert"
        );
    }

    #[test]
    fn fremde_schicht_laesst_das_kapitel_ruhen() {
        let grund = streusaat(0.004);
        let geaendert = json!({
            "gelaende": { "okaven": 5, "hoehe": 30.0 },
            "streusaat": grund["streusaat"].clone(),
        });
        assert_eq!(
            chip(&grund, "streusaat", 0, 1, 1, 64.0).unwrap()["stempel"],
            chip(&geaendert, "streusaat", 0, 1, 1, 64.0).unwrap()["stempel"],
            "eine editierte Fremdschicht darf das Kapitel nicht versehren"
        );
        let eigene = json!({
            "gelaende": grund["gelaende"].clone(),
            "streusaat": { "dichte": 0.004, "okaven": 3, "skala_min": 0.8, "skala_max": 1.21 },
        });
        assert_ne!(
            chip(&grund, "streusaat", 0, 1, 1, 64.0).unwrap()["stempel"],
            chip(&eigene, "streusaat", 0, 1, 1, 64.0).unwrap()["stempel"],
            "die eigene Schicht wuerfelt sich neu"
        );
    }

    #[test]
    fn dichte_und_kappen_wehren() {
        let leer = streusaat(0.0);
        assert_eq!(
            chip(&leer, "streusaat", 0, 0, 0, 64.0).unwrap()["anzahl"],
            json!(0)
        );
        let wucht = streusaat(1.0); // 1.0 * 512^2 weit ueber der Kappe
        let fehler = chip(&wucht, "streusaat", 0, 0, 0, 512.0).unwrap_err();
        assert!(fehler.contains("Kappe"), "{fehler}");
        assert!(chip(&streusaat(0.004), "streusaat", 0, 0, 0, 2.0)
            .unwrap_err()
            .contains("ausserhalb"));
        assert!(chip(&streusaat(0.004), "streusaat", 0, 2_000_000, 0, 64.0)
            .unwrap_err()
            .contains("1e6"));
    }

    #[test]
    fn feld_ist_weltfest_abgeleitet_und_ehrlich() {
        let dok = streusaat(0.004);
        let keim = schicht_keim(&dok, "streusaat", 0).unwrap();
        let a = feld(keim, 3, 1234.5, -678.25).unwrap();
        let b = feld(keim, 3, 1234.5, -678.25).unwrap();
        assert_eq!(a, b, "derselbe Ort, derselbe Wert — bitgenau");
        assert!(
            (-0.5..=0.5).contains(&a),
            "Wert {a} ausserhalb der Feldgrenze"
        );
        let andre_keim = schicht_keim(&dok, "gelaende", 0).unwrap();
        assert_ne!(a, feld(andre_keim, 3, 1234.5, -678.25).unwrap());
        assert!(feld(keim, 3, f64::NAN, 0.0).is_err());
    }

    #[test]
    fn goldener_stempel_haelt_ueber_plattformen() {
        // Die drei Goldwerte sind auf dem Pi (ARM) gewuerfelt und
        // fest genagelt. Laeuft dieser Test auch auf x86-CE gruen,
        // ist die Plattformgleichheit des Kernels bewiesen — der
        // Multiplayer darf die Beschreibung schicken, nie Geometrie.
        let dok = streusaat(0.004);
        let bericht = chip(&dok, "streusaat", 0, 3, -2, 64.0).unwrap();
        assert_eq!(bericht["keim"], json!("e484792483399a80"));
        assert_eq!(bericht["anzahl"], json!(16));
        assert_eq!(bericht["stempel"], json!("44654470aed6b910"));
    }

    #[test]
    fn generator_tueren_melden_was_der_kernel_rechnet() {
        let ctx = welt("generator");
        let dok = streusaat(0.004);
        let bericht = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": dok, "schicht": "streusaat", "cx": 2, "cz": 5 }),
            )
            .unwrap();
        let kernel = chip(&dok, "streusaat", 0, 2, 5, 64.0).unwrap();
        assert_eq!(bericht, kernel, "Tuer und Kernel — ein Code, ein Wort");
        let feld_tuer = ctx
            .call(
                "pcg.feld",
                json!({ "dokument": dok, "schicht": "streusaat", "x": 40.0, "z": -9.5 }),
            )
            .unwrap();
        let keim = schicht_keim(&dok, "streusaat", 0).unwrap();
        assert_eq!(feld_tuer["wert"], json!(feld(keim, 3, 40.0, -9.5).unwrap()));
        // Krumme Kapitelzahl: ehrliche Absage.
        assert!(ctx
            .call(
                "pcg.chip",
                json!({ "dokument": dok, "schicht": "streusaat", "cx": 2.5, "cz": 5 })
            )
            .is_err());
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    // ── Steuer-Bitmap-Karten & Inpainting (M12 Kasten 1, Rest) ──────

    /// Test-Karte: 4×4 Zellen à 128 m, die Schicht referenziert sie
    /// ohne Marge — ein Kapitel liest dann exakt seine Zelle(n).
    fn biom_karte(werte: Vec<i64>) -> Value {
        json!({
            "streusaat": { "dichte": 0.004, "okaven": 3, "karte": "biom", "marge": 0.0 },
            "karten": { "biom": {
                "ursprung": [0.0, 0.0], "zelle": 128.0,
                "breite": 4, "hoehe": 4, "werte": werte
            } },
        })
    }

    #[test]
    fn karten_formpruefung_wehrt_unfug_ab() {
        let kurz = json!({
            "streusaat": { "dichte": 0.004 },
            "karten": { "biom": { "ursprung": [0.0, 0.0], "zelle": 128.0,
                                  "breite": 2, "hoehe": 2, "werte": [1, 2, 3] } },
        });
        assert!(
            karten_auslesen(&kurz, "biom").is_err(),
            "Laenge muss breite*hoehe treffen"
        );
        let gleitend = json!({
            "streusaat": { "dichte": 0.004 },
            "karten": { "biom": { "ursprung": [0.0, 0.0], "zelle": 128.0,
                                  "breite": 2, "hoehe": 2, "werte": [1, 2.5, 3, 4] } },
        });
        assert!(
            karten_auslesen(&gleitend, "biom").is_err(),
            "Kartenwerte sind ganzzahlig"
        );
        assert!(
            karten_auslesen(&streusaat(0.004), "biom").is_err(),
            "ohne Karten-Schluessel keine Karte"
        );
        // Der reservierte Schluessel ist Steuerdaten, keine Schicht.
        let dok = biom_karte(vec![1; 16]);
        assert_eq!(schichten(&dok).unwrap(), vec!["streusaat".to_string()]);
        assert_eq!(karten_namen(&dok), vec!["biom".to_string()]);
    }

    #[test]
    fn karte_liest_weltkoordinaten_und_meldet_aussen_ehrlich() {
        let werte: Vec<i64> = (0..16).map(|i| (i % 3) + 1).collect();
        let dok = biom_karte(werte.clone());
        let innen = karten_abtasten(&dok, "biom", 130.0, 5.0).unwrap();
        assert_eq!(innen["innerhalb"], json!(true));
        assert_eq!(innen["zelle"], json!([1, 0]));
        assert_eq!(innen["wert"], json!(werte[1]));
        let aussen = karten_abtasten(&dok, "biom", -1.0, 5.0).unwrap();
        assert_eq!(aussen["innerhalb"], json!(false));
        assert_eq!(aussen["wert"], Value::Null);
    }

    #[test]
    fn region_stempel_liest_nur_ueberlappende_zellen() {
        let dok = biom_karte(vec![1; 16]);
        let (a, n) = karten_region_stempel(&dok, "biom", 0.0, 0.0, 128.0, 128.0).unwrap();
        assert_eq!(n, 1, "ein Kapitelkantenfeld liest genau eine Zelle");
        // Ferne Zelle (3,3) übermalen: die nahe Region hält still …
        let mut malt = dok.clone();
        malt["karten"]["biom"]["werte"][15] = json!(9);
        let (b, _) = karten_region_stempel(&malt, "biom", 0.0, 0.0, 128.0, 128.0).unwrap();
        assert_eq!(a, b, "ferne Farbe ruehrt die Lese-Region nicht an");
        // … die gemalte Zelle selbst meldet anders.
        let mut nah = dok.clone();
        nah["karten"]["biom"]["werte"][0] = json!(9);
        let (c, _) = karten_region_stempel(&nah, "biom", 0.0, 0.0, 128.0, 128.0).unwrap();
        assert_ne!(a, c, "gemalte Zelle spricht anders");
        // Außerhalb der Karte: ehrliche leere Region.
        let (leer, k) =
            karten_region_stempel(&dok, "biom", 9000.0, 9000.0, 9128.0, 9128.0).unwrap();
        assert_eq!(k, 0);
        assert_eq!(leer, hex16(fnv1a("leere region")));
    }

    #[test]
    fn inpaint_wuerfelt_nur_die_lesenden_kapitel_neu() {
        // kante == zelle, Marge 0: genau ein Kapitel liest die gemalte Zelle.
        let dok = biom_karte(vec![1; 16]);
        let beweis = inpaint_beweis(&dok, "streusaat", 0, 128.0, 2, (1, 1), 7).unwrap();
        assert_eq!(beweis["anzahl_geroellt"], json!(1));
        assert_eq!(beweis["geroellt"][0], json!([1, 1]));
        assert_eq!(beweis["anzahl_gleich"], json!(24));
        // Die Welten-ID als Inhaltsadresse wandert immer — Adressierung,
        // nicht Neuberechnung der fernen Kapitel.
        assert_ne!(beweis["welt_id_alt"], beweis["welt_id_neu"]);
    }

    #[test]
    fn inpaint_marge_zieht_die_angrenzenden_kapitel_mit_in_die_pflicht() {
        let mut dok = biom_karte(vec![1; 16]);
        dok["streusaat"]["marge"] = json!(128.0); // eine volle Zellbreite Blendrand
        let beweis = inpaint_beweis(&dok, "streusaat", 0, 128.0, 2, (1, 1), 7).unwrap();
        let geroellt: Vec<(i64, i64)> = beweis["geroellt"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| (k[0].as_i64().unwrap(), k[1].as_i64().unwrap()))
            .collect();
        for nachbar in [(0, 1), (2, 1), (1, 0), (1, 2)] {
            assert!(
                geroellt.contains(&nachbar),
                "Marge-Leser {nachbar:?} muss neu wuerfeln"
            );
        }
        assert_eq!(
            beweis["anzahl_geroellt"],
            json!(9),
            "3x3-Leseblock um die Zelle"
        );
        assert_eq!(beweis["anzahl_gleich"], json!(16));
    }

    #[test]
    fn dichte_rezepte_gaten_die_streuung_nach_kartenwerten() {
        // Wald (3) nur in der Mitte, sonst Ödland (0); gesät wird nur im Wald.
        let mut werte = vec![0i64; 16];
        for i in [5usize, 6, 9, 10] {
            werte[i] = 3;
        }
        let dok = json!({
            "streusaat": { "dichte": 0.02, "okaven": 3, "karte": "biom",
                           "dichte_rezete": [[3, 1.0]], "sonst_faktor": 0.0 },
            "karten": { "biom": { "ursprung": [0.0, 0.0], "zelle": 128.0,
                                  "breite": 4, "hoehe": 4, "werte": werte } },
        });
        let innen = chip(&dok, "streusaat", 0, 1, 1, 128.0).unwrap();
        assert!(
            innen["anzahl"].as_u64().unwrap() > 0,
            "Waldinsel muss Punkte setzen"
        );
        assert_eq!(innen["karte"]["zellen_gelesen"], json!(1));
        let aussen = chip(&dok, "streusaat", 0, 9, 9, 128.0).unwrap();
        assert_eq!(
            aussen["anzahl"],
            json!(0),
            "wo nur Oedland gilt und sonst=0, bleibt es leer"
        );
        assert_eq!(aussen["karte"]["zellen_gelesen"], json!(0));
    }

    #[test]
    fn karten_kappen_wehren_ehrlich() {
        let dok = biom_karte(vec![1; 16]);
        assert!(
            inpaint_beweis(&dok, "streusaat", 0, 64.0, 99, (0, 0), 7).is_err(),
            "Radiuskappe"
        );
        assert!(
            inpaint_beweis(&dok, "streusaat", 0, 64.0, 1, (9, 9), 7).is_err(),
            "Zelle ausserhalb"
        );
        assert!(
            inpaint_beweis(&streusaat(0.004), "streusaat", 0, 64.0, 1, (0, 0), 7).is_err(),
            "ohne Kartenreferenz gibt es nichts zu uebermalen"
        );
        // Feinzellige Riesen-Karte + riesige Marge: Lesestoff über Kappe.
        let gross = json!({
            "streusaat": { "dichte": 0.001, "karte": "fein", "marge": 1024.0 },
            "karten": { "fein": { "ursprung": [0.0, 0.0], "zelle": 0.0625,
                                  "breite": 128, "hoehe": 128, "werte": vec![1i64; 16384] } },
        });
        assert!(
            inpaint_beweis(&gross, "streusaat", 0, 512.0, 1, (0, 0), 7).is_err(),
            "4096+ gelesene Zellen je Kapitel fliegen raus"
        );
    }

    #[test]
    fn karten_und_inpaint_tueren_reichen_den_kernel_durch() {
        let ctx = welt("karten_tueren");
        let dok = biom_karte(vec![1; 16]);
        let k = ctx
            .call("pcg.karte", json!({ "dokument": dok, "karte": "biom" }))
            .unwrap();
        assert_eq!(k["zellen"], json!(16));
        assert_eq!(k["breite"], json!(4));
        let b = ctx
            .call(
                "pcg.inpaint",
                json!({
                    "dokument": dok, "schicht": "streusaat", "zelle": [1, 1],
                    "neuer_wert": 7, "radius": 2, "kante": 128.0
                }),
            )
            .unwrap();
        let kernel = inpaint_beweis(&dok, "streusaat", 0, 128.0, 2, (1, 1), 7).unwrap();
        assert_eq!(b, kernel, "Tuer == Kernel — ein Code, ein Wort");
        let d = ctx
            .call("pcg.describe", json!({ "dokument": dok }))
            .unwrap();
        assert_eq!(d["karten"], json!(["biom"]));
        assert_eq!(d["schichten"], json!(["streusaat"]));
        // Unbekannte Karte: ehrliche Absage durch die Tür.
        assert!(ctx
            .call("pcg.karte", json!({ "dokument": dok, "karte": "nirgends" }))
            .is_err());
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }
}
