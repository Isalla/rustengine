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

use std::collections::HashMap;

use glam::Vec2;
use serde_json::{json, Value};

use re_agent::capability::ToolSpec;
use re_ecs::{Entity, Schedule, System, World};
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_world::{
    CellKey, CellSource, Clipmap, ClipmapConfig, LoadError, PollResult, Priority, StreamConfig,
    Streamer,
};

/// Der Deskriptor der PCG-Stufe: alle Türen unter `pcg.`.
pub fn pcg_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-pcg".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "pcg.".into(),
        summary: "Prozedurale Welten: Parameters-Dokument, abgeleitete \
                  Welten-ID, Schicht-Namespaces, Variationen, \
                  Steuer-Bitmap-Karten mit Inpainting-Beweis, \
                  Laufzeit-Kapitelbildung im Streamer, \
                  PCG-Graphen als ECS-Schedules und \
                  Hand-Edits mit Back-Paritaet"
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
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_pcg_tools(&mut seam);
        // Kiste UE12: die prozeduralen Tueren bekommen eine eigene
        // Werkbank — ein Dokument, vierzehn Tueren, dieselben Tueren wie
        // fuer die Agentin. Nichts ist default-sichtbar: die Flaeche
        // holt sich ihren Platz ueber `editor.panels.sicht`.
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "pcg".into(),
                title: "PCG".into(),
                capabilities: vec![
                    "pcg.describe".into(),
                    "pcg.strom".into(),
                    "pcg.feld".into(),
                    "pcg.chip".into(),
                    "pcg.stream".into(),
                ],
                default_visible: false,
            },
        )?;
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
pub(crate) fn fnv1a(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(crate) fn hex16(wert: u64) -> String {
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

/// Steuerdaten sind keine Schichten: die reservierten Wurzel-Schluessel
/// (Biom-Karten, Graphen, Hand-Edits, Gewaesser) fuehren keine Saat und
/// werden aus der Schichtliste herausgehalten — ein Pruefer fuer alle
/// Tueren und den Kernel.
pub fn ist_stuerdaten(name: &str) -> bool {
    name == KARTEN_SCHLUESSEL
        || name == GRAPHEN_SCHLUESSEL
        || name == UEBER_SCHLUESSEL
        || name == crate::wasser::GEWASSER_SCHLUESSEL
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
    // Die reservierten Schlüssel (Karten, Graphen, Hand-Edits,
    // Gewaesser) sind Steuerdaten, keine Schichten: die Saat-Ableitung
    // der Schichten bleibt unter sich.
    Ok(karten
        .keys()
        .filter(|k| !ist_stuerdaten(k.as_str()))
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
    // Steuerdaten fuehren keine Saat: wer 'karten' oder 'gewaesser' als
    // Schicht anietet, bekommt eine Absage, keinen Strom.
    if ist_stuerdaten(schicht) {
        return Err(format!("'{schicht}' ist Steuerdaten, keine Schicht"));
    }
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

pub(crate) fn quant(wert: f64) -> i64 {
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
#[derive(Clone, Debug)]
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

/// Der Karten-Leser (zweiter Schlag der DAUER-Box „Wetterkarte als
/// Weltbeschreibung"): liest Maße und Werte einer Karte ein einziges
/// Mal und tastet sie an jeder Stelle ab — derselbe Rechenweg wie das
/// Dichte-Rezept der Streusaat (nächste Zelle vom Ursprung, scharfe
/// Grenze, außerhalb ehrlich `None` statt geraten). Eine fehlende oder
/// krumme Karte weist [`KartenLeser::lesen`] ehrlich ab, bevor der
/// erste Punkt gelesen wird; was außerhalb gilt, entscheidet der
/// Aufrufer.
#[derive(Clone, Debug)]
pub struct KartenLeser {
    name: String,
    m: KartenMass,
}

impl KartenLeser {
    /// Liest und prüft eine Karte aus dem Dokument — Form vor Breite,
    /// wie alle Kartenwege der Generateurin.
    pub fn lesen(dok: &Value, name: &str) -> Result<Self, String> {
        let m = karten_auslesen(dok, name)?;
        Ok(Self {
            name: name.to_string(),
            m,
        })
    }
    /// Der Name der Karte.
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Der Zellwert an einer Weltstelle — `None` außerhalb des Umfangs
    /// und bei nicht endlichen Koordinaten.
    pub fn abtast(&self, x: f64, z: f64) -> Option<i64> {
        if !x.is_finite() || !z.is_finite() {
            return None;
        }
        let (ix, iz) = zellen_index(&self.m, x, z);
        let innen =
            ix >= 0 && iz >= 0 && (ix as usize) < self.m.breite && (iz as usize) < self.m.hoehe;
        if innen {
            Some(self.m.werte[iz as usize * self.m.breite + ix as usize])
        } else {
            None
        }
    }
    /// Der Wertevorrat der Karte (kleinster und größter Zellwert) —
    /// die natürliche Normierungs-Spanne für Leser, die Kartenwerte als
    /// Größen benutzen.
    pub fn wertebereich(&self) -> (i64, i64) {
        let lo = *self.m.werte.iter().min().unwrap_or(&0);
        let hi = *self.m.werte.iter().max().unwrap_or(&0);
        (lo, hi)
    }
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
    reg: &Value,
    cx: i64,
    cz: i64,
    kante: f64,
) -> Result<(u64, Option<(String, usize)>), String> {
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
            let alt = kapitel_keim(dok, keim, reg, cx, cz, kante)?.0;
            let jetzt = kapitel_keim(&neu, keim, reg, cx, cz, kante)?.0;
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
    // Hand-Edits (M12 Kasten 5): Formpruefung vor der ersten Arbeit —
    // eine krumme Editliste sagt ehrlich ab, bevor ein Punkt faellt.
    let edite = ueber_lesen(dok, schicht)?;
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
    let (kapitel_keim, regions_report) = kapitel_keim(dok, keim, reg, cx, cz, kante)?;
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
    // Gewaesser-Abzug (M14 Kasten 3): kein generierter Chipt bleibt im
    // Flussbett — dasselbe Mass, mit dem wasser.carve das Relief graebt
    // (exakte Kurvendistanz, Grenze bei halber Uferbreite). Wuerfe und
    // Keime ruhen: der Filter wirkt nach der Sammlung, nicht im Strom.
    // Hand-Edite behalten das Wort — ein Autor darf mitten ins Bett
    // pflanzen. Ohne Gewaesser bleibt die Liste unangetastet.
    let abzug = crate::wasser::abzug_bauen(dok)?;
    let abzug_meldung = match &abzug {
        None => None,
        Some(a) => {
            crate::wasser::abzug_zaehlen(a, punkte.len())?;
            let vorher = punkte.len();
            punkte.retain(|pt| a.haelt(pt.x as f64 / 4096.0, pt.z as f64 / 4096.0));
            Some(json!({
                "kurven": a.kurven_anzahl(),
                "verworfen": vorher - punkte.len(),
            }))
        }
    };
    // Merge an der einen Naht: Grundpunkte, die in keinem Loeschkreis
    // liegen, danach die Hand-Punkte dieses Kapitels. Ohne Edits bleibt
    // die Liste zeichengleich — Goldstempel ruhen.
    let (gemischt, ueber) = if edite.is_empty() {
        (
            punkte.iter().map(|pt| (*pt, None)).collect::<Vec<_>>(),
            None,
        )
    } else {
        let (liste, geloescht, gesetzt) = ueber_mischen(&punkte, &edite, cx, cz, kante);
        (
            liste,
            Some(json!({ "geloescht": geloescht, "gesetzt": gesetzt })),
        )
    };
    let text = gemisch_text(&gemischt);
    let stempel = hex16(fnv1a(&text));
    let mut meldung = json!({
        "kapitel": [cx, cz],
        "kante": kante,
        "schicht": schicht,
        "zaehler": zaehler,
        "keim": hex16(keim),
        "punkte_erwartet": erwartet,
        "anzahl": gemischt.len(),
        "stempel": stempel,
        "punkte": gemisch_punkte(&gemischt),
    });
    if let (Some(name), Some((regions_stempel, anzahl))) = (&karten_referenz, &regions_report) {
        meldung["karte"] = json!({
            "name": name,
            "region_stempel": regions_stempel,
            "zellen_gelesen": anzahl,
        });
    }
    if let Some(w) = abzug_meldung {
        meldung["wasser_abzug"] = w;
    }
    if let Some(u) = ueber {
        meldung["uebermalt"] = u;
    }
    Ok(meldung)
}

// ── Laufzeit-Kapitelbildung: generierte Zellen im Streamer (M12 Kasten 3) ──

/// Basiszellkante für Streamer-Läufe: wie Kapitelkanten gedeckelt.
const MIN_BASIS: f64 = 4.0;
/// Kappe der Teilungen je Zelle — eine Zelle trägt höchstens 4⁶ Kapitel.
const MAX_TEILUNGEN: u32 = 6;
/// Kappen des Stream-Laufs (Schutz vor unendlichen Märschen).
const MAX_ANKER: usize = 16;
const MAX_FRAMES: usize = 8;
const MAX_RADIUS_CLIP: u32 = 8;
const MAX_STUFEN: u8 = 8;
const MAX_INFLIGHT: usize = 8;
const MAX_BUDGET: u64 = 16 * 1024 * 1024;

/// Teilung grober Zellen: die Kante wird halbiert, bis sie in die
/// Kapitel-Kappe passt. Rückgabe: (Halbungen, Teilkante).
fn kapitel_teilung(kante: f64) -> Result<(u32, f64), String> {
    let mut d = 0u32;
    let mut e = kante;
    while e > MAX_KANTE {
        e /= 2.0;
        d += 1;
        if d > MAX_TEILUNGEN {
            return Err(format!(
                "Zellenkante {kante} m brauchte mehr als {} Kapitel — groessere Basis oder grobere Stufe",
                1u64 << (2 * (MAX_TEILUNGEN + 1))
            ));
        }
    }
    Ok((d, e))
}

/// Meldung einer generierten Clipmap-Zelle (Stufe + Zellkoordinaten):
/// grobe Zellen setzen sich aus ihren Unterkapiteln zusammen
/// (kapitelmajor, zeilenmajor), feine sind exakt ein `chip`-Kapitel.
/// Das ist das Versprechen des Kastens: dieselbe Beschreibung,
/// dieselbe Zelle — auf jeder Maschine und in jedem Wiederholungslauf.
pub fn zellen_melden(
    dok: &Value,
    schicht: &str,
    zaehler: u64,
    zelle: (u8, i64, i64),
    basis: f64,
    mit_punkte: bool,
) -> Result<Value, String> {
    let (level, x, y) = zelle;
    if !(MIN_BASIS..=MAX_KANTE).contains(&basis) {
        return Err(format!(
            "Basiszellkante {basis} ausserhalb {MIN_BASIS}..={MAX_KANTE}"
        ));
    }
    if level > MAX_STUFEN - 1 {
        return Err(format!("Stufe {level} uebersteigt {}", MAX_STUFEN - 1));
    }
    let kante = basis * (1u64 << level) as f64;
    let (d, teilkante) = kapitel_teilung(kante)?;
    let seite = (1u64 << d) as i64;
    let mut punkte: Vec<Value> = Vec::new();
    let mut kapitel: Vec<Value> = Vec::new();
    let mut text = String::new();
    let mut anzahl = 0usize;
    for j in 0..seite {
        for i in 0..seite {
            let cx = x * seite + i;
            let cz = y * seite + j;
            let kap = chip(dok, schicht, zaehler, cx, cz, teilkante)?;
            let stempel = kapitel_stempel(&kap);
            text.push_str(&format!("{cx};{cz};{stempel};"));
            anzahl += kap["anzahl"].as_u64().unwrap_or(0) as usize;
            kapitel.push(json!([cx, cz, stempel]));
            if mit_punkte {
                if let Some(liste) = kap["punkte"].as_array() {
                    punkte.extend(liste.iter().cloned());
                }
            }
        }
    }
    // Ehrliche Groessenbuchung: Kopf + Punkte + Kapiteltafel.
    let bytes = 32 + 24 * anzahl as u64 + 16 * kapitel.len() as u64;
    Ok(json!({
        "zelle": [level, x, y],
        "basis": basis,
        "kante": kante,
        "kapitel_kante": teilkante,
        "schicht": schicht,
        "zaehler": zaehler,
        "kapitel_anzahl": kapitel.len(),
        "anzahl": anzahl,
        "stempel": hex16(fnv1a(&text)),
        "bytes": bytes,
        "kapitel": kapitel,
        "punkte": punkte,
    }))
}

fn kapitel_stempel(kap: &Value) -> String {
    kap["stempel"].as_str().unwrap_or_default().to_string()
}

/// Was der Streamer von einer generierten Zelle bucht: Stempel, Punkt-
/// zahl, Größe. Die Punkte selbst bleiben bei der Meldung — der
/// Streamer führt nur Buchführung (wie bei Datei-Zellen auch).
#[derive(Clone, Debug)]
pub struct ZellPayload {
    pub stempel: String,
    pub anzahl: usize,
    pub bytes: u64,
}

/// Generierte Zellen hinter derselben [`CellSource`]-Naht wie Datei-
/// Zellen: kein Thread, keine Latenz, volle Deterministik — berechnet
/// wird im `poll`. Was sich ändert, ist die Beschaffung, nicht das
/// Budget-, Prioritäts- und LRU-Regelwerk des Streamers.
pub struct PcgSource {
    dok: Value,
    schicht: String,
    zaehler: u64,
    basis: f64,
    started: HashMap<CellKey, f64>,
}

impl PcgSource {
    pub fn neu(dok: Value, schicht: &str, zaehler: u64, basis: f64) -> Self {
        Self {
            dok,
            schicht: schicht.to_string(),
            zaehler,
            basis,
            started: HashMap::new(),
        }
    }
}

impl CellSource for PcgSource {
    type Payload = ZellPayload;

    fn start(&mut self, cell: CellKey, now: f64) -> Result<(), LoadError> {
        self.started.insert(cell, now);
        Ok(())
    }

    fn poll(&mut self, cell: CellKey, _now: f64) -> PollResult<ZellPayload> {
        if self.started.remove(&cell).is_none() {
            return PollResult::Failed;
        }
        match zellen_melden(
            &self.dok,
            &self.schicht,
            self.zaehler,
            (cell.level, cell.x, cell.y),
            self.basis,
            false,
        ) {
            Ok(m) => PollResult::Ready {
                bytes: m["bytes"].as_u64().unwrap_or(0),
                payload: ZellPayload {
                    stempel: kapitel_stempel(&m),
                    anzahl: m["anzahl"].as_u64().unwrap_or(0) as usize,
                    bytes: m["bytes"].as_u64().unwrap_or(0),
                },
            },
            Err(_) => PollResult::Failed,
        }
    }

    fn cancel(&mut self, cell: CellKey) {
        self.started.remove(&cell);
    }
}

/// Marschplan: was ein Streamer-Lauf braucht — Zellmaße, Clipmap-
/// Aufbau, Budget. Ein Plan statt zehn Argumente, prüfbar in sich.
#[derive(Clone, Copy, Debug)]
pub struct MarschPlan {
    pub basis: f64,
    pub radius: u32,
    pub stufen: u8,
    pub budget_bytes: u64,
    pub inflight: usize,
    pub frames: usize,
}

impl MarschPlan {
    /// Vorgabe-Plan: 64-m-Basiszelle, drei Stufen, 16 KiB Budget.
    pub fn standard() -> Self {
        Self {
            basis: 64.0,
            radius: 2,
            stufen: 3,
            budget_bytes: 16_384,
            inflight: 2,
            frames: 3,
        }
    }

    /// Kappenprüfung — ehrliche Absage statt wrapender Zahlen.
    pub fn pruefe(&self) -> Result<(), String> {
        if !(MIN_BASIS..=MAX_KANTE).contains(&self.basis) {
            return Err(format!(
                "Basiszellkante {} ausserhalb {MIN_BASIS}..={MAX_KANTE}",
                self.basis
            ));
        }
        if !(1..=MAX_RADIUS_CLIP).contains(&self.radius) {
            return Err(format!(
                "Radius {} ausserhalb 1..={MAX_RADIUS_CLIP}",
                self.radius
            ));
        }
        if !(1..=MAX_STUFEN).contains(&self.stufen) {
            return Err(format!(
                "Stufen {} ausserhalb 1..={MAX_STUFEN}",
                self.stufen
            ));
        }
        if self.budget_bytes == 0 || self.budget_bytes > MAX_BUDGET {
            return Err(format!(
                "Budget {} ausserhalb 1..={MAX_BUDGET} Bytes",
                self.budget_bytes
            ));
        }
        if !(1..=MAX_INFLIGHT).contains(&self.inflight) {
            return Err(format!(
                "Inflight {} ausserhalb 1..={MAX_INFLIGHT}",
                self.inflight
            ));
        }
        if !(1..=MAX_FRAMES).contains(&self.frames) {
            return Err(format!(
                "Frames je Anker {} ausserhalb 1..={MAX_FRAMES}",
                self.frames
            ));
        }
        Ok(())
    }
}

/// Ein Marsch — Clipmap und Streamer Schritt für Schritt, ohne
/// Nebenläufigkeit, also zeichengleich wiederholbar.
fn marsch(
    dok: &Value,
    schicht: &str,
    zaehler: u64,
    plan: &MarschPlan,
    anker: &[(f64, f64)],
) -> (Vec<Vec<String>>, Vec<Value>) {
    let mut clip = Clipmap::new(ClipmapConfig {
        base_cell: plan.basis,
        radius: plan.radius,
        levels: plan.stufen,
    });
    let mut s = Streamer::new(
        PcgSource::neu(dok.clone(), schicht, zaehler, plan.basis),
        StreamConfig {
            budget_bytes: plan.budget_bytes,
            max_inflight: plan.inflight,
        },
    );
    let mut log: Vec<Vec<String>> = Vec::new();
    let mut booked: HashMap<CellKey, (String, usize)> = HashMap::new();
    let mut zeit = 0.0f64;
    for (ax, az) in anker {
        clip.set_center(Vec2::new(*ax as f32, *az as f32));
        for _ in 0..plan.frames {
            zeit += 0.25;
            s.set_now(zeit);
            let demand: Vec<(CellKey, Priority)> = clip
                .cells()
                .iter()
                .map(|c| (c.key, Priority(c.key.level, c.dist_base)))
                .collect();
            s.sync_demand(demand);
            let delta = s.drive();
            let mut frame: Vec<String> = Vec::new();
            for (k, p) in &delta.loaded {
                booked.insert(*k, (p.stempel.clone(), p.anzahl));
                frame.push(format!("L {}/{}/{}", k.level, k.x, k.y));
            }
            for k in &delta.evicted {
                frame.push(format!("E {}/{}/{}", k.level, k.x, k.y));
            }
            for k in &delta.failed {
                frame.push(format!("F {}/{}/{}", k.level, k.x, k.y));
            }
            log.push(frame);
        }
    }
    let resident: Vec<Value> = s
        .resident()
        .iter()
        .map(|(k, b)| {
            let (st, anzahl) = booked.get(k).cloned().unwrap_or_default();
            json!({ "zelle": [k.level, k.x, k.y], "stempel": st, "anzahl": anzahl, "bytes": b })
        })
        .collect();
    (log, resident)
}

/// Der Streamer-Lauf mit Beweisschleife: derselbe Marsch wird sofort
/// ein zweites Mal gegangen — gleiche Ereignisse, gleiche Residenten,
/// das ist die Runtime-Form des Paritätsversprechens.
pub fn stream_gehen(
    dok: &Value,
    schicht: &str,
    zaehler: u64,
    plan: &MarschPlan,
    anker: &[(f64, f64)],
) -> Result<Value, String> {
    if anker.is_empty() || anker.len() > MAX_ANKER {
        return Err(format!("Ankerliste muss 1..={MAX_ANKER} Eintraege haben"));
    }
    for (x, z) in anker {
        if !x.is_finite() || !z.is_finite() {
            return Err("Ankerkoordinaten müssen endlich sein".to_string());
        }
    }
    plan.pruefe()?;
    // Die Schicht muss ausführbar sein — sonst wäre jeder Marsch nur Ärger.
    schicht_keim(dok, schicht, zaehler)?;

    let (log, resident) = marsch(dok, schicht, zaehler, plan, anker);
    let (log2, resident2) = marsch(dok, schicht, zaehler, plan, anker);
    let resident_bytes: u64 = resident
        .iter()
        .map(|r| r["bytes"].as_u64().unwrap_or(0))
        .sum();
    Ok(json!({
        "schicht": schicht,
        "zaehler": zaehler,
        "basis": plan.basis,
        "radius": plan.radius,
        "stufen": plan.stufen,
        "budget_bytes": plan.budget_bytes,
        "inflight": plan.inflight,
        "anker": anker.iter().map(|(x, z)| json!([x, z])).collect::<Vec<_>>(),
        "ereignisse": log,
        "anzahl_ereignisse": log.iter().map(|f| f.len()).sum::<usize>(),
        "resident": resident,
        "resident_bytes": resident_bytes,
        "wiederholung_gleich": log == log2 && resident == resident2,
        "regel": "Generierte Zellen laufen durch dasselbe Budget-, Prioritaets- und LRU-Regelwerk wie Datei-Zellen — und derselbe Marsch faellt zeichengleich wiederholt aus.",
    }))
}

// ── PCG-Graphen als ECS-Schedules (M12 Kasten 4) ─────────────────────
//
// Ein Graph wohnt im reservierten Wurzel-Schluessel `graphen` und ist
// Steuerdaten, keine Schicht — wie die Karten. Er beschreibt eine
// Kette von Generatoren (Streuung, Biom-Regel, Kachelbau), die der
// Kernel zu einem echten `re_ecs::Schedule` compiliert: ein System je
// Knoten, feste Einfuegereihenfolge, eine Welt voller `Prop`-Entitaeten.
// Derselbe Schedule laeuft im Spiel (re-ecs kennt weder Fenster noch
// Editor) und durch die Registry-Tuer — doppelte Adressierbarkeit.

/// Reservierter Wurzel-Schluessel: PCG-Graphen (Steuerdaten, keine
/// Schicht — die Saat-Ableitung der Schichten bleibt unberuehrt).
pub const GRAPHEN_SCHLUESSEL: &str = "graphen";
/// Kappe der Knoten je Graph — Schedules dieser Groesse bleiben ueberschaubar.
const MAX_KNOTEN: usize = 24;
/// Kappen des Kachelbauers: Rasterseite, Kachelarten, Vertraege.
const MAX_RASTER_SEITE: usize = 16;
const MAX_KACHELN: usize = 16;
const MAX_VERTRAEGE: usize = 256;
const MAX_GEWICHT_SUMME: u64 = 4_096;
/// Laengenkappe fuer Namen (Knoten-IDs, Kachelarten).
const MAX_NAME: usize = 64;

/// Ein erzeugter Punkt als ECS-Komponente: quantisiert wie `Punkt`,
/// dazu Herkunfts-Knoten und optionale Art (Biome, Kacheln).
#[derive(Clone, Debug)]
struct Prop {
    x: i64,
    z: i64,
    skala: i64,
    knoten: usize,
    art: Option<String>,
}

/// Sammelbecken fuer Fehler, die erst im System-Lauf sichtbar werden
/// (z. B. eine Schicht, deren Rauschen erst beim Setzen kippt).
#[derive(Default)]
struct FehlerSlot(Option<String>);

/// Ehrliches Widerspruch-Protokoll des Kachelbauers (WFC ohne
/// Backtracking — eine unerfuellbare Stelle wird gemeldet, nicht erraten).
#[derive(Default)]
struct WiderspruchSlot(Option<String>);

/// Ein compilionierter Knoten: Typ und geprüfte Parameter.
#[derive(Clone)]
enum KnotenArt {
    Streuung {
        schicht: String,
    },
    Biom {
        eingang: usize,
        masse: Option<KartenMass>,
        werte: Vec<i64>,
        art: Option<String>,
        arten: Vec<(i64, String)>,
    },
    Kacheln {
        bx: usize,
        bz: usize,
        kacheln: Vec<(String, u64)>,
        /// Vertraege als symmetrische Bool-Matrix [a][b].
        vertraege: Vec<Vec<bool>>,
    },
}

impl KnotenArt {
    fn typ(&self) -> &'static str {
        match self {
            KnotenArt::Streuung { .. } => "streuung",
            KnotenArt::Biom { .. } => "biom",
            KnotenArt::Kacheln { .. } => "kacheln",
        }
    }
}

#[derive(Clone)]
struct KnotenPlan {
    id: String,
    art: KnotenArt,
}

/// Ein compilionierter Graph: Knoten in Laufreihenfolge plus Keim.
struct GraphPlan {
    name: String,
    keim: u64,
    knoten: Vec<KnotenPlan>,
}

/// Der Graph-Keim namespaceiert den eigenen Text (plus Variations-
/// endung) — dieselbe Doktrin wie bei den Schichten: wer den Graphen
/// editiert, wuerfelt nur seine Stroeme.
fn graph_keim(eintrag: &Value, zaehler: u64) -> u64 {
    let text = kanonisch(eintrag);
    if zaehler == 0 {
        fnv1a(&text)
    } else {
        fnv1a(&format!("{text}#{zaehler}"))
    }
}

pub(crate) fn name_pruefen(wert: &Value, was: &str) -> Result<String, String> {
    let s = wert
        .as_str()
        .ok_or_else(|| format!("'{was}' muss eine Zeichenkette sein"))?
        .to_string();
    if s.is_empty() || s.len() > MAX_NAME {
        return Err(format!("'{was}' muss 1..={MAX_NAME} Zeichen haben"));
    }
    Ok(s)
}

/// Liste ganzer Zahlen mit Kappe und Grenzen (werte, Raster).
fn ganzzahl_liste(
    wert: &Value,
    was: &str,
    max_anzahl: usize,
    min: i64,
    max: i64,
) -> Result<Vec<i64>, String> {
    let liste = wert
        .as_array()
        .ok_or_else(|| format!("'{was}' muss eine Liste von Zahlen sein"))?;
    if liste.len() > max_anzahl {
        return Err(format!("'{was}' uebersteigt {max_anzahl} Eintraege"));
    }
    liste
        .iter()
        .map(|v| {
            v.as_i64()
                .filter(|v| *v >= min && *v <= max)
                .ok_or_else(|| format!("'{was}' braucht Zahlen von {min} bis {max}"))
        })
        .collect()
}

/// Compilieren und pruefen: Form, Referenzen, Kappen — alles vor der
/// ersten Wuerfelbewegung. `eingang` darf nur einen frueheren Knoten
/// nennen, also ist ein Zyklus nach Bauart unmöglich.
fn graph_bauen(dok: &Value, name: &str, zaehler: u64) -> Result<GraphPlan, String> {
    let schichten_liste = schichten(dok)?;
    let wurzel = dok
        .as_object()
        .ok_or("Parameter-Dokument muss ein Objekt sein")?;
    let eintrag = wurzel
        .get(GRAPHEN_SCHLUESSEL)
        .and_then(|k| k.get(name))
        .ok_or_else(|| {
            format!("Graph '{name}' fehlt im Dokument (Schluessel {GRAPHEN_SCHLUESSEL})")
        })?;
    let knotenliste = eintrag
        .get("knoten")
        .and_then(|v| v.as_array())
        .filter(|a| !a.is_empty() && a.len() <= MAX_KNOTEN)
        .ok_or(format!("'knoten' muss 1..={MAX_KNOTEN} Eintraege haben"))?;
    let mut plan: Vec<KnotenPlan> = Vec::with_capacity(knotenliste.len());
    for (i, knoten) in knotenliste.iter().enumerate() {
        let reg = knoten
            .as_object()
            .ok_or(format!("Knoten {i} muss ein Objekt sein"))?;
        let id = name_pruefen(
            reg.get("id")
                .ok_or_else(|| format!("Knoten {i} fehlt 'id'"))?,
            "id",
        )?;
        if plan.iter().any(|k| k.id == id) {
            return Err(format!("Knoten-ID '{id}' ist nicht eindeutig"));
        }
        let typ = reg
            .get("typ")
            .and_then(|v| v.as_str())
            .ok_or_else(|| format!("Knoten '{id}' fehlt 'typ'"))?;
        let art = match typ {
            "streuung" => {
                let schicht = name_pruefen(
                    reg.get("schicht")
                        .ok_or_else(|| format!("Knoten '{id}' fehlt 'schicht'"))?,
                    "schicht",
                )?;
                if ist_stuerdaten(&schicht) {
                    return Err(format!(
                        "Knoten '{id}' zeigt auf reservierten Schluessel '{schicht}'"
                    ));
                }
                if !schichten_liste.contains(&schicht) {
                    return Err(format!(
                        "Knoten '{id}' streut aus unbekannter Schicht '{schicht}'"
                    ));
                }
                KnotenArt::Streuung { schicht }
            }
            "biom" => {
                let eingang = name_pruefen(
                    reg.get("eingang")
                        .ok_or_else(|| format!("Knoten '{id}' fehlt 'eingang'"))?,
                    "eingang",
                )?;
                let index = plan.iter().position(|k| k.id == eingang).ok_or_else(|| {
                    format!("Knoten '{id}' fuehrt an unbekannten oder spaeteren Knoten '{eingang}'")
                })?;
                let karte = match reg.get("karte") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(name_pruefen(v, "karte")?),
                };
                let masse = karte
                    .as_deref()
                    .map(|k| karten_auslesen(dok, k))
                    .transpose()?;
                let werte = match reg.get("werte") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(v) => ganzzahl_liste(v, "werte", 64, -MAX_KARTEN_WERT, MAX_KARTEN_WERT)?,
                };
                let arten = match reg.get("arten") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(liste) => {
                        let paare = liste
                            .as_array()
                            .ok_or("'arten' muss eine Liste von [wert, art] sein")?;
                        if paare.len() > 64 {
                            return Err("'arten' uebersteigt 64 Regeln".to_string());
                        }
                        paare
                            .iter()
                            .map(|p| {
                                let a = p
                                    .as_array()
                                    .filter(|a| a.len() == 2)
                                    .ok_or("Art-Regel muss [wert, art] sein")?;
                                let w = a[0]
                                    .as_i64()
                                    .filter(|w| *w >= -MAX_KARTEN_WERT && *w <= MAX_KARTEN_WERT)
                                    .ok_or("Art-Regel braucht eine ganze Zahl als Wert")?;
                                Ok((w, name_pruefen(&a[1], "art")?))
                            })
                            .collect::<Result<Vec<_>, String>>()?
                    }
                };
                if karte.is_none() && (!werte.is_empty() || !arten.is_empty()) {
                    return Err(format!(
                        "Knoten '{id}': 'werte'/'arten' brauchen eine 'karte'"
                    ));
                }
                let art = match reg.get("art") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(name_pruefen(v, "art")?),
                };
                if art.is_none() && werte.is_empty() && arten.is_empty() {
                    return Err(format!(
                        "Knoten '{id}' hat keine Wirkung: 'werte', 'arten' oder 'art' fehlt"
                    ));
                }
                KnotenArt::Biom {
                    eingang: index,
                    masse,
                    werte,
                    art,
                    arten,
                }
            }
            "kacheln" => {
                let raster = reg
                    .get("raster")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 2)
                    .ok_or(format!("Knoten '{id}': 'raster' muss [breit, hoch] sein"))?;
                let seite = |v: &Value, was: &str| -> Result<usize, String> {
                    v.as_i64()
                        .filter(|v| *v >= 1 && *v <= MAX_RASTER_SEITE as i64)
                        .map(|v| v as usize)
                        .ok_or_else(|| format!("Raster-{was} muss 1..={MAX_RASTER_SEITE} sein"))
                };
                let bx = seite(&raster[0], "breite")?;
                let bz = seite(&raster[1], "hoehe")?;
                let vorschlag = reg
                    .get("kacheln")
                    .and_then(|v| v.as_array())
                    .filter(|a| !a.is_empty() && a.len() <= MAX_KACHELN)
                    .ok_or(format!(
                        "Knoten '{id}': 'kacheln' muss 1..={MAX_KACHELN} Arten haben"
                    ))?;
                let mut kacheln: Vec<(String, u64)> = Vec::new();
                let mut summe = 0u64;
                for k in vorschlag {
                    let art =
                        name_pruefen(k.get("art").ok_or("Kachel braucht 'art'")?, "kachel-art")?;
                    if kacheln.iter().any(|(a, _)| a == &art) {
                        return Err(format!("Kachelart '{art}' ist nicht eindeutig"));
                    }
                    let gewicht = match k.get("gewicht") {
                        None | Some(Value::Null) => 1u64,
                        Some(v) => v
                            .as_i64()
                            .filter(|g| *g >= 1 && *g <= 64)
                            .ok_or(format!("Gewicht der Kachel '{art}' muss 1..=64 sein"))?
                            as u64,
                    };
                    summe += gewicht;
                    kacheln.push((art, gewicht));
                }
                if summe > MAX_GEWICHT_SUMME {
                    return Err(format!(
                        "Gewichtssumme {summe} uebersteigt {MAX_GEWICHT_SUMME}"
                    ));
                }
                // Ohne Vertraege: alles vertraglich. Mit Liste: nur die
                // genannten Paare (jeweils symmetrisch) — das ist die
                // schreibfaehige Form der Kachel-Regeln.
                let mut vertraege = vec![vec![true; kacheln.len()]; kacheln.len()];
                if let Some(liste) = reg.get("vertraege").filter(|v| !v.is_null()) {
                    let paare = liste
                        .as_array()
                        .ok_or("'vertraege' muss eine Liste von [art, art] sein")?;
                    if paare.len() > MAX_VERTRAEGE {
                        return Err(format!("'vertraege' uebersteigt {MAX_VERTRAEGE} Eintraege"));
                    }
                    // Genannter Vorrat schliesst aus — nur Paare drin bleiben erlaubt.
                    vertraege = vec![vec![false; kacheln.len()]; kacheln.len()];
                    for paar in paare {
                        let a = paar
                            .as_array()
                            .filter(|a| a.len() == 2)
                            .ok_or("Vertrag muss [art, art] sein")?;
                        let i = kacheln
                            .iter()
                            .position(|(k, _)| Some(k.as_str()) == a[0].as_str())
                            .ok_or("Vertrag nennt unbekannte Kachelart")?;
                        let j = kacheln
                            .iter()
                            .position(|(k, _)| Some(k.as_str()) == a[1].as_str())
                            .ok_or("Vertrag nennt unbekannte Kachelart")?;
                        vertraege[i][j] = true;
                        vertraege[j][i] = true;
                    }
                }
                KnotenArt::Kacheln {
                    bx,
                    bz,
                    kacheln,
                    vertraege,
                }
            }
            other => {
                return Err(format!(
                    "Knoten '{id}': unbekannter Typ '{other}' (erlaubt: streuung, biom, kacheln)"
                ))
            }
        };
        plan.push(KnotenPlan { id, art });
    }
    Ok(GraphPlan {
        name: name.to_string(),
        keim: graph_keim(eintrag, zaehler),
        knoten: plan,
    })
}

/// Ein Knoten als ECS-System: traegt seinen Plan in sich, schreibt nur
/// Props in die Welt und meldet Fehlendes in die Slots. Der
/// `re_ecs::Schedule` faehrt sie in fester Reihenfolge — Determinismus
/// aus der Bauart, nicht aus einem Versprechen.
struct PcgSystem {
    index: usize,
    plan: KnotenPlan,
    dok: Value,
    zaehler: u64,
    keim: u64,
    kapitel: (i64, i64),
    kante: f64,
    fehler: Entity,
    widerspruch: Entity,
}

impl PcgSystem {
    fn knoten_keim(&self) -> u64 {
        fnv1a(&format!("{}#{}", hex16(self.keim), self.plan.id))
    }
}

impl System for PcgSystem {
    fn name(&self) -> &str {
        &self.plan.id
    }

    fn update(&mut self, world: &mut World, _dt: f32) {
        let index = self.index;
        match &self.plan.art {
            KnotenArt::Streuung { schicht } => {
                let ergebnis = chip(
                    &self.dok,
                    schicht,
                    self.zaehler,
                    self.kapitel.0,
                    self.kapitel.1,
                    self.kante,
                );
                match ergebnis {
                    Ok(meldung) => {
                        if let Some(liste) = meldung["punkte"].as_array() {
                            for p in liste {
                                let e = world.spawn();
                                world.insert(
                                    e,
                                    Prop {
                                        x: p[0].as_i64().unwrap_or(0),
                                        z: p[1].as_i64().unwrap_or(0),
                                        skala: p[2].as_i64().unwrap_or(4096),
                                        knoten: index,
                                        // Hand-Taufen (Kasten 5) stecken
                                        // als viertes Feld im Kapitel —
                                        // der Streuknoten erbt sie ehrlich.
                                        art: p.get(3).and_then(|v| v.as_str()).map(String::from),
                                    },
                                );
                            }
                        }
                    }
                    Err(e) => {
                        if let Some(slot) = world.get_mut::<FehlerSlot>(self.fehler) {
                            slot.0 = Some(e);
                        }
                    }
                }
            }
            KnotenArt::Biom {
                eingang,
                masse,
                werte,
                art,
                arten,
            } => {
                let mut ueber: Vec<Prop> = Vec::new();
                world.for_each::<Prop>(|_, p| {
                    if p.knoten == *eingang {
                        ueber.push(p.clone());
                    }
                });
                for p in ueber {
                    let (gehalten, gewaehlt) = match masse {
                        None => (true, art.clone()),
                        Some(m) => {
                            let wx = p.x as f64 / 4096.0;
                            let wz = p.z as f64 / 4096.0;
                            let (ix, iz) = zellen_index(m, wx, wz);
                            if ix < 0 || iz < 0 || ix >= m.breite as i64 || iz >= m.hoehe as i64 {
                                (false, None) // ausserhalb der Karte: ehrlich fallen lassen
                            } else {
                                let wert = m.werte[iz as usize * m.breite + ix as usize];
                                if !werte.is_empty() && !werte.contains(&wert) {
                                    (false, None)
                                } else {
                                    let a = arten
                                        .iter()
                                        .find(|(w, _)| *w == wert)
                                        .map(|(_, s)| s.clone())
                                        .or_else(|| art.clone());
                                    (true, a)
                                }
                            }
                        }
                    };
                    if gehalten {
                        let e = world.spawn();
                        world.insert(
                            e,
                            Prop {
                                x: p.x,
                                z: p.z,
                                skala: p.skala,
                                knoten: index,
                                art: gewaehlt,
                            },
                        );
                    }
                }
            }
            KnotenArt::Kacheln {
                bx,
                bz,
                kacheln,
                vertraege,
            } => {
                let (bx, bz) = (*bx, *bz);
                let zellen = bx * bz;
                let summe: u64 = kacheln.iter().map(|(_, g)| *g).sum();
                let wurfe = strom(self.knoten_keim(), 2 + zellen * 2);
                let mut rollen = 0usize;
                // Superposition: jede Zelle darf anfangs jede Art.
                let mut offen: Vec<Vec<usize>> =
                    (0..zellen).map(|_| (0..kacheln.len()).collect()).collect();
                let mut gesetze: Vec<Option<usize>> = vec![None; zellen];
                loop {
                    // Kandidaten der offenen Zellen gegen die Nachbarschaft
                    // der kollabierten Zellen abschneiden.
                    let mut wider = None;
                    for i in 0..zellen {
                        if gesetze[i].is_some() {
                            continue;
                        }
                        let x = i % bx;
                        let z = i / bx;
                        offen[i].retain(|&k| {
                            // Nachbarn nur dort, wo sie existieren — die
                            // Subtraktion darf nie ins Unterlaufen geraten.
                            [
                                if x > 0 { Some(i - 1) } else { None },
                                if x + 1 < bx { Some(i + 1) } else { None },
                                if z > 0 { Some(i - bx) } else { None },
                                if z + 1 < bz { Some(i + bx) } else { None },
                            ]
                            .into_iter()
                            .flatten()
                            .all(|nb| match gesetze[nb] {
                                Some(g) => vertraege[k][g],
                                None => true,
                            })
                        });
                        if offen[i].is_empty() {
                            wider = Some(format!("Zelle ({x},{z}) hat keine erlaubte Kachel mehr"));
                            break;
                        }
                    }
                    if let Some(meldung) = wider {
                        if let Some(slot) = world.get_mut::<WiderspruchSlot>(self.widerspruch) {
                            if slot.0.is_none() {
                                slot.0 = Some(meldung);
                            }
                        }
                        break;
                    }
                    // Mindestens-Kandidaten-Zelle; Gleichstand entscheidet
                    // die Zeilenmajor-Reihenfolge — kein Rat, kein Glueck.
                    let mut beste: Option<(usize, usize)> = None;
                    for (i, off) in offen.iter().enumerate() {
                        if gesetze[i].is_some() {
                            continue;
                        }
                        if beste.is_none_or(|(_, b)| off.len() < b) {
                            beste = Some((i, off.len()));
                        }
                    }
                    let Some((i, anzahl)) = beste else { break };
                    let waehl = if anzahl == 1 {
                        offen[i][0]
                    } else {
                        let roll = wurfe[rollen % wurfe.len()] % summe;
                        rollen += 1;
                        let mut lauf = 0u64;
                        let mut treffer = offen[i][0];
                        for &k in &offen[i] {
                            lauf += kacheln[k].1;
                            if roll < lauf {
                                treffer = k;
                                break;
                            }
                        }
                        treffer
                    };
                    gesetze[i] = Some(waehl);
                }
                // Ausgabe zeilenmajor — unabhaengig von der Kollaps-Reihenfolge.
                for (i, gesetzt) in gesetze.iter().enumerate() {
                    let Some(k) = gesetzt else { continue };
                    let x = i % bx;
                    let z = i / bx;
                    let wx = (self.kapitel.0 as f64 + (x as f64 + 0.5) / bx as f64) * self.kante;
                    let wz = (self.kapitel.1 as f64 + (z as f64 + 0.5) / bz as f64) * self.kante;
                    let e = world.spawn();
                    world.insert(
                        e,
                        Prop {
                            x: quant(wx),
                            z: quant(wz),
                            skala: quant(1.0),
                            knoten: index,
                            art: Some(kacheln[*k].0.clone()),
                        },
                    );
                }
            }
        }
    }
}

/// Ein Lauf: Schedule und Welt Schritt fuer Schritt, ohne Neben-
/// laeufigkeit — jedes System genau ein Frame.
fn graph_lauf(
    dok: &Value,
    plan: &GraphPlan,
    zaehler: u64,
    kapitel: (i64, i64),
    kante: f64,
) -> (Vec<Prop>, Option<String>, Option<String>) {
    let mut world = World::new();
    let fehler = world.spawn();
    world.insert(fehler, FehlerSlot::default());
    let widerspruch = world.spawn();
    world.insert(widerspruch, WiderspruchSlot::default());
    let mut schedule = Schedule::new();
    for (index, knoten) in plan.knoten.iter().enumerate() {
        schedule.add(PcgSystem {
            index,
            plan: knoten.clone(),
            dok: dok.clone(),
            zaehler,
            keim: plan.keim,
            kapitel,
            kante,
            fehler,
            widerspruch,
        });
    }
    schedule.run(&mut world, 0.0);
    let mut props: Vec<Prop> = Vec::new();
    world.for_each::<Prop>(|_, p| props.push(p.clone()));
    let fehler = world.get::<FehlerSlot>(fehler).and_then(|s| s.0.clone());
    let widerspruch = world
        .get::<WiderspruchSlot>(widerspruch)
        .and_then(|s| s.0.clone());
    (props, fehler, widerspruch)
}

/// Bericht aus einem Lauf — Punkte zeilenreinen Ursprungs nach
/// Knoten und Reihenfolge, Stempel ueber der gesamten Liste.
fn graph_bericht(
    plan: &GraphPlan,
    zaehler: u64,
    kapitel: (i64, i64),
    kante: f64,
    props: &[Prop],
    widerspruch: &Option<String>,
) -> Value {
    let knoten: Vec<Value> = plan
        .knoten
        .iter()
        .enumerate()
        .map(|(index, k)| {
            let eigne: Vec<&Prop> = props.iter().filter(|p| p.knoten == index).collect();
            json!({
                "id": k.id,
                "typ": k.art.typ(),
                "anzahl": eigne.len(),
            })
        })
        .collect();
    let text: String = props
        .iter()
        .map(|p| match &p.art {
            // Ohne Art gilt exakt die Kapitel-Textform — ein nackter
            // Streu-Graph hat damit denselben Stempel wie `chip`.
            None => format!("{},{},{};", p.x, p.z, p.skala),
            Some(a) => format!("{},{},{},{};", p.x, p.z, p.skala, a),
        })
        .collect();
    let punkte: Vec<Value> = props
        .iter()
        .map(|p| match &p.art {
            None => json!([p.x, p.z, p.skala]),
            Some(a) => json!([p.x, p.z, p.skala, a]),
        })
        .collect();
    json!({
        "graph": plan.name,
        "zaehler": zaehler,
        "kapitel": [kapitel.0, kapitel.1],
        "kante": kante,
        "systeme": plan.knoten.iter().map(|k| json!(k.id)).collect::<Vec<_>>(),
        "knoten": knoten,
        "anzahl": props.len(),
        "punkte": punkte,
        "stempel": hex16(fnv1a(&text)),
        "widerspruch": widerspruch.as_ref().map_or(Value::Null, |w| json!(w)),
    })
}

/// Den Graphen fahren: als echter ECS-Schedule, zweimal — das zweite
/// Bein beweist `wiederholung_gleich` (eine Beschreibung, ein Ergebnis).
pub fn graph_erzeugen(
    dok: &Value,
    name: &str,
    zaehler: u64,
    kapitel: (i64, i64),
    kante: f64,
) -> Result<Value, String> {
    if !(4.0..=MAX_KANTE).contains(&kante) {
        return Err(format!("Kapitelkante {kante} ausserhalb 4..={MAX_KANTE}"));
    }
    if kapitel.0.abs() > 1_000_000 || kapitel.1.abs() > 1_000_000 {
        return Err("Kapitelkoordinaten uebersteigen 1e6".to_string());
    }
    let plan = graph_bauen(dok, name, zaehler)?;
    let (props, fehler, widerspruch) = graph_lauf(dok, &plan, zaehler, kapitel, kante);
    if let Some(e) = fehler {
        return Err(format!("Graph '{name}': {e}"));
    }
    let bericht = graph_bericht(&plan, zaehler, kapitel, kante, &props, &widerspruch);
    let (props2, fehler2, widerspruch2) = graph_lauf(dok, &plan, zaehler, kapitel, kante);
    let gleich = fehler2 == fehler
        && widerspruch2 == widerspruch
        && props.len() == props2.len()
        && props
            .iter()
            .zip(props2.iter())
            .all(|(a, b)| a.x == b.x && a.z == b.z && a.skala == b.skala && a.art == b.art);
    let mut meldung = bericht;
    meldung["wiederholung_gleich"] = json!(gleich);
    meldung["regel"] = json!(
        "Der Graph laeuft als re_ecs::Schedule (ein System je Knoten, feste Reihenfolge) — im Spiel wie durch diese Tuer; dieselbe Beschreibung faellt zeichengleich wiederholt aus, WFC-Widersprueche werden ehrlich gemeldet."
    );
    Ok(meldung)
}

/// Graph anlegen oder pruefen (reine Funktion am Dokument): ohne
/// `knoten` wird der vorhandene Graph compiliert und gemeldet, mit
/// `knoten` wandert die Kette in den reservierten Schluessel und
/// kommt als `dokument_neu` zurueck — die Tuer speichert nichts,
/// sie beweist nur die Bauart.
pub fn graph_melden(dok: &Value, name: &str, knoten: Option<&Value>) -> Result<Value, String> {
    let (basis, neu) = match knoten {
        None => (dok.clone(), None),
        Some(liste) => {
            if !liste.is_array() {
                return Err("'knoten' muss eine Liste von Knoten-Objekten sein".to_string());
            }
            if name.is_empty() || name.len() > MAX_NAME {
                return Err(format!("Graph-Name muss 1..={MAX_NAME} Zeichen haben"));
            }
            let mut einwurf = dok.clone();
            let wurzel = einwurf
                .as_object_mut()
                .ok_or("Parameter-Dokument muss ein Objekt sein")?;
            let graphen = wurzel
                .entry(GRAPHEN_SCHLUESSEL.to_string())
                .or_insert_with(|| json!({}));
            let obj = graphen.as_object_mut().ok_or(format!(
                "'{GRAPHEN_SCHLUESSEL}' muss ein Objekt von Graphen sein"
            ))?;
            obj.insert(name.to_string(), json!({ "knoten": liste }));
            (einwurf.clone(), Some(einwurf))
        }
    };
    let plan = graph_bauen(&basis, name, 0)?;
    let meldung = json!({
        "graph": plan.name,
        "keim": hex16(plan.keim),
        "systeme": plan.knoten.iter().map(|k| json!({ "id": k.id, "typ": k.art.typ() })).collect::<Vec<_>>(),
        "laufbereit": true,
        "dokument_neu": neu.unwrap_or(Value::Null),
        "regel": "Ein System je Knoten, Einfuegereihenfolge = Laufreihenfolge; 'eingang' zeigt nur auf fruehere Knoten — Zyklen sind nach Bauart unmöglich.",
    });
    Ok(meldung)
}

// ── Erzeugen → Nachbearbeiten: Hand-Edits und Bake (M12 Kasten 5) ────
//
// Hand-Edits liegen als Delta-Liste im reservierten Wurzel-Schluessel
// `uebermalt` — in Weltkoordinaten, nicht Kapitelindizes, und pro
// Schicht. Der Merge sitzt an genau einer Naht: hinten in `chip`.
// Alles, was Kapitel erzeugt (pcg.chip, die Streamer-Zellen, die
// Graph-Streuung), erbt die Edits automatisch — und die Kapitel-Keime
// bleiben unangetastet: Hand-Edits wuerfeln die generierte Welt nie um.
// Der Bake-Schritt (`pcg.backe`) gefriert jedes Kapitel zu einer
// statischen Zelle nach FileStore-Konvention — gebacken == gestreamt.

/// Reservierter Wurzel-Schluessel: Hand-Ueberschreibungen pro Schicht.
pub const UEBER_SCHLUESSEL: &str = "uebermalt";
/// Kappe der Edits je Schicht.
const MAX_EDITE: usize = 1024;
/// Kappen von Loeschradius und Skala der Hand-Punkte (Meter).
const MAX_LOECHR: f64 = 4096.0;
const MIN_SKALA: f64 = 0.0625;
const MAX_SKALA: f64 = 1024.0;
/// Bake-Fenster: je Seite hoechstens 4 Kapitel (16 Zellen pro Backvorgang).
const MAX_BAKE_SEITE: i64 = 4;
/// Koordinatenkappe aller Hand-Edits (Meter).
const MAX_UEBER_POS: f64 = 1e7;

/// Ein gepruefter Hand-Edit.
#[derive(Clone, Debug)]
enum UberWirken {
    Setzen {
        x: f64,
        z: f64,
        skala: f64,
        art: Option<String>,
    },
    Loeschen {
        x: f64,
        z: f64,
        radius: f64,
    },
}

/// Prueft eine Editliste — derselbe Validator fuers Autorisieren
/// (pcg.ueber) wie fuers Lesen (chip): Tuer == Kernel, ein Gesetz.
fn edite_pruefen(liste: &Value) -> Result<Vec<UberWirken>, String> {
    let eintraege = liste
        .as_array()
        .ok_or("'edite' muss eine Liste von Edit-Objekten sein")?;
    if eintraege.len() > MAX_EDITE {
        return Err(format!("'edite' uebersteigt {MAX_EDITE} Eintraege"));
    }
    eintraege
        .iter()
        .map(|edit| {
            let reg = edit.as_object().ok_or("Edit muss ein Objekt sein")?;
            let position = reg
                .get("position")
                .and_then(|v| v.as_array())
                .filter(|a| a.len() == 2)
                .ok_or("Edit braucht 'position' [x,z]")?;
            let koordinate = |v: &Value| -> Result<f64, String> {
                v.as_f64()
                    .filter(|v| v.is_finite() && v.abs() <= MAX_UEBER_POS)
                    .ok_or(format!(
                        "Positionsangabe muss endlich und |wert| <= {MAX_UEBER_POS} sein"
                    ))
            };
            let x = koordinate(&position[0])?;
            let z = koordinate(&position[1])?;
            match reg.get("wirkung").and_then(|v| v.as_str()) {
                Some("setzen") => {
                    let skala = match reg.get("skala") {
                        None | Some(Value::Null) => 1.0,
                        Some(v) => v
                            .as_f64()
                            .filter(|v| v.is_finite() && *v >= MIN_SKALA && *v <= MAX_SKALA)
                            .ok_or(format!("'skala' muss von {MIN_SKALA} bis {MAX_SKALA} sein"))?,
                    };
                    let art = match reg.get("art") {
                        None | Some(Value::Null) => None,
                        Some(v) => Some(name_pruefen(v, "art")?),
                    };
                    Ok(UberWirken::Setzen { x, z, skala, art })
                }
                Some("loeschen") => {
                    let radius = reg
                        .get("radius")
                        .and_then(|v| v.as_f64())
                        .filter(|r| r.is_finite() && *r > 0.0 && *r <= MAX_LOECHR)
                        .ok_or(format!(
                            "Loesch-Edit braucht 'radius' von 0 bis {MAX_LOECHR}"
                        ))?;
                    Ok(UberWirken::Loeschen { x, z, radius })
                }
                Some(other) => Err(format!(
                    "unbekannte Wirkung '{other}' (erlaubt: setzen, loeschen)"
                )),
                None => Err("Edit fehlt 'wirkung' (setzen oder loeschen)".to_string()),
            }
        })
        .collect()
}

/// Die Edits einer Schicht aus dem Dokument — fehlend ist erlaubt und
/// leer: Wer keine Hand anlegt, bekommt die nackte Generatorenwelt.
/// Krumme Steuerdaten werden ehrlich abgesagt, nie still ignoriert.
fn ueber_lesen(dok: &Value, schicht: &str) -> Result<Vec<UberWirken>, String> {
    let Some(wurzel) = dok.get(UEBER_SCHLUESSEL).filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    if !wurzel.is_object() {
        return Err(format!(
            "'{UEBER_SCHLUESSEL}' muss ein Objekt von Schichten sein"
        ));
    }
    let Some(eintrag) = wurzel.get(schicht).filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    if !eintrag.is_object() {
        return Err(format!(
            "'{UEBER_SCHLUESSEL}.{schicht}' muss ein Objekt sein"
        ));
    }
    match eintrag.get("edite").filter(|v| !v.is_null()) {
        None => Ok(Vec::new()),
        Some(liste) => edite_pruefen(liste),
    }
}

/// Der Merge: Grundpunkte, die in keinem Loeschkreis liegen, danach
/// die Hand-Punkte dieses Kapitels — nach (x,z) sortiert, die
/// Autorenreihenfolge ist Rauschen. Punkt-Koordinaten sind quantisiert
/// (Meter × 4096), die Edit-Positionen sind Meter.
fn ueber_mischen(
    base: &[Punkt],
    edite: &[UberWirken],
    cx: i64,
    cz: i64,
    kante: f64,
) -> (Vec<(Punkt, Option<String>)>, usize, usize) {
    let in_kreis = |wx: f64, wz: f64| -> bool {
        edite.iter().any(|e| match e {
            UberWirken::Loeschen { x, z, radius } => {
                let dx = wx - x;
                let dz = wz - z;
                dx * dx + dz * dz <= radius * radius
            }
            UberWirken::Setzen { .. } => false,
        })
    };
    let ueberlebende: Vec<&Punkt> = base
        .iter()
        .filter(|p| !in_kreis(p.x as f64 / 4096.0, p.z as f64 / 4096.0))
        .collect();
    let geloescht = base.len() - ueberlebende.len();
    let mut gemischt: Vec<(Punkt, Option<String>)> =
        ueberlebende.iter().map(|p| (**p, None)).collect();
    let mut hand: Vec<(Punkt, Option<String>)> = Vec::new();
    for e in edite {
        let UberWirken::Setzen { x, z, skala, art } = e else {
            continue;
        };
        // Kapitelzugehoerigkeit nach Weltkoordinaten: Bodenschwelle
        // inklusive, Obergrenze ausschliessend — wie das Streuen selbst.
        if (*x / kante).floor() as i64 != cx || (*z / kante).floor() as i64 != cz {
            continue;
        }
        hand.push((
            Punkt {
                x: quant(*x),
                z: quant(*z),
                skala: quant(*skala),
            },
            art.clone(),
        ));
    }
    let gesetzt = hand.len();
    hand.sort_by_key(|(p, _)| (p.x, p.z));
    gemischt.extend(hand);
    (gemischt, geloescht, gesetzt)
}

/// Punktliste eines gemischten Kapitels — gleiche Textform wie der
/// Kapitelstempel: ohne Art die alte Dreierform (Gold ruht), mit Art
/// die Viererform.
fn gemisch_text(gemischt: &[(Punkt, Option<String>)]) -> String {
    gemischt
        .iter()
        .map(|(p, art)| match art {
            None => format!("{},{},{};", p.x, p.z, p.skala),
            Some(a) => format!("{},{},{},{};", p.x, p.z, p.skala, a),
        })
        .collect()
}

fn gemisch_punkte(gemischt: &[(Punkt, Option<String>)]) -> Vec<Value> {
    gemischt
        .iter()
        .map(|(p, art)| match art {
            None => json!([p.x, p.z, p.skala]),
            Some(a) => json!([p.x, p.z, p.skala, a]),
        })
        .collect()
}

/// Hand-Edit authorisieren (reine Funktion am Dokument): drei Modi —
/// `edite` ersetzt die Liste, `wirkung` (mit position & Co.) haengt
/// einen Edit an, `wirkung: zuruecknehmen` + `index` entfernt einen.
/// Alles durch denselben Validator; die Tuer speichert nichts, sie
/// meldet `dokument_neu`.
pub fn ueber_melden(dok: &Value, schicht: &str, modus: &Value) -> Result<Value, String> {
    schichten(dok)?;
    if ist_stuerdaten(schicht) {
        return Err(format!("'{schicht}' ist Steuerdaten, keine Schicht"));
    }
    dok.as_object()
        .filter(|k| k.contains_key(schicht))
        .ok_or_else(|| format!("Schicht '{schicht}' fehlt im Dokument"))?;
    let aktuell = ueber_lesen(dok, schicht)?;
    let (neue_edite, betroffen): (Vec<UberWirken>, Option<(f64, f64)>) = if let Some(liste) =
        modus.get("edite").filter(|v| !v.is_null())
    {
        (edite_pruefen(liste)?, None)
    } else {
        let wirkung = modus
            .get("wirkung")
            .and_then(|v| v.as_str())
            .ok_or("Edit braucht 'wirkung' (setzen, loeschen, zuruecknehmen) oder 'edite'")?;
        if wirkung == "zuruecknehmen" {
            let index = modus
                .get("index")
                .and_then(|v| v.as_i64())
                .filter(|i| *i >= 0 && (*i as usize) < aktuell.len())
                .ok_or("'index' liegt ausserhalb der Editliste")? as usize;
            let mut rest = aktuell.clone();
            rest.remove(index);
            (rest, None)
        } else {
            // Einzel-Edit durch denselben Validator wie die Liste.
            let ein_stueck = json!([{
                "wirkung": wirkung,
                "position": modus.get("position").cloned().unwrap_or(Value::Null),
                "radius": modus.get("radius").cloned().unwrap_or(Value::Null),
                "skala": modus.get("skala").cloned().unwrap_or(Value::Null),
                "art": modus.get("art").cloned().unwrap_or(Value::Null),
            }]);
            let pruefstueck = edite_pruefen(&ein_stueck)?;
            let position = match &pruefstueck[0] {
                UberWirken::Setzen { x, z, .. } | UberWirken::Loeschen { x, z, .. } => {
                    Some((*x, *z))
                }
            };
            let alles: Vec<UberWirken> = aktuell.into_iter().chain(pruefstueck).collect();
            if alles.len() > MAX_EDITE {
                return Err(format!("Editliste uebersteigt {MAX_EDITE} Eintraege"));
            }
            (alles, position)
        }
    };
    // Dokument-Kopie mit neuer Liste — kanonisch ausgeschrieben, die
    // Liste selbst bleibt Autorenreihenfolge-Tapete (der Merge sortiert).
    let mut neu = dok.clone();
    neu[UEBER_SCHLUESSEL][schicht]["edite"] = json!(neue_edite
        .iter()
        .map(|e| match e {
            UberWirken::Setzen { x, z, skala, art } => json!({
                "wirkung": "setzen", "position": [x, z], "skala": skala,
                "art": match art { Some(t) => json!(t), None => Value::Null },
            }),
            UberWirken::Loeschen { x, z, radius } => json!({
                "wirkung": "loeschen", "position": [x, z], "radius": radius,
            }),
        })
        .collect::<Vec<_>>());
    let mut meldung = json!({
        "schicht": schicht,
        "anzahl_edite": neue_edite.len(),
        "dokument_neu": neu,
    });
    if let Some((x, z)) = betroffen {
        // Sofortblick aufs betroffene Kapitel (Kante-64-Konvention wie
        // pcg.erzeuge): zeigt, was der Edit am Grundriss aendert.
        let cx = (x / 64.0).floor() as i64;
        let cz = (z / 64.0).floor() as i64;
        let kap = chip(&neu, schicht, 0, cx, cz, 64.0)?;
        meldung["kapitel"] = json!([cx, cz]);
        meldung["kapitel_bericht"] = json!({
            "anzahl": kap["anzahl"],
            "uebermalt": kap.get("uebermalt").cloned().unwrap_or(Value::Null),
            "stempel": kap["stempel"],
        });
    }
    Ok(meldung)
}

/// Backen: Kapitel-Fenster zu statischen Zellen gefrieren. Der Block
/// ist exakt die Kapitel-Meldung im kanonischen Textformat — das
/// Gegenstueck zum Streamer-Payload — und der Dateiname folgt der
/// FileStore-Konvention `l0_x{x}_y{y}.bin`. Paritaetsbeweis: jede
/// Zelle wird gegen denselben Umweg durch die Streamer-Naht gehalten
/// (`stromgleich`) — gebacken == gestreamt, Hand-Edits eingearbeitet.
pub fn backen(
    dok: &Value,
    schicht: &str,
    zaehler: u64,
    von: (i64, i64),
    bis: (i64, i64),
    kante: f64,
    mit_punkte: bool,
) -> Result<Value, String> {
    if !(4.0..=MAX_KANTE).contains(&kante) {
        return Err(format!("Kapitelkante {kante} ausserhalb 4..={MAX_KANTE}"));
    }
    if von.0 > bis.0 || von.1 > bis.1 {
        return Err("'von' muss vor oder gleich 'bis' liegen".to_string());
    }
    if bis.0 - von.0 + 1 > MAX_BAKE_SEITE || bis.1 - von.1 + 1 > MAX_BAKE_SEITE {
        return Err(format!(
            "Backfenster uebersteigt {MAX_BAKE_SEITE} x {MAX_BAKE_SEITE} Kapitel"
        ));
    }
    // Form der Edits und Ausfuehrbarkeit der Schicht vor dem ersten Back.
    ueber_lesen(dok, schicht)?;
    schicht_keim(dok, schicht, zaehler)?;
    let mut kapitel: Vec<Value> = Vec::new();
    let mut summe_bytes = 0u64;
    let mut stromgleich = true;
    for cz in von.1..=bis.1 {
        for cx in von.0..=bis.0 {
            let block = chip(dok, schicht, zaehler, cx, cz, kante)?;
            let text = kanonisch(&block);
            // Umweg durch die Streamer-Naht: eine Stufe-0-Zelle ist
            // genau dieses Kapitel — Punktliste, Anzahl und
            // Kapiteltafel-Stempel muessen wortgleich fallen.
            let zelle = zellen_melden(dok, schicht, zaehler, (0, cx, cz), kante, true)?;
            if zelle["punkte"] != block["punkte"]
                || zelle["anzahl"] != block["anzahl"]
                || zelle["kapitel"][0][2] != block["stempel"]
                || zelle["kapitel"][0][0] != json!(cx)
                || zelle["kapitel"][0][1] != json!(cz)
            {
                stromgleich = false;
            }
            summe_bytes += text.len() as u64;
            let mut eintrag = json!({
                "kapitel": [cx, cz],
                "dateiname": format!("l0_x{cx}_y{cz}.bin"),
                "stempel": block["stempel"],
                "anzahl": block["anzahl"],
                "bytes": text.len(),
            });
            if let Some(u) = block.get("uebermalt") {
                eintrag["uebermalt"] = u.clone();
            }
            if mit_punkte {
                eintrag["block"] = block;
            }
            kapitel.push(eintrag);
        }
    }
    Ok(json!({
        "schicht": schicht,
        "zaehler": zaehler,
        "kante": kante,
        "von": [von.0, von.1],
        "bis": [bis.0, bis.1],
        "anzahl_kapitel": kapitel.len(),
        "summe_bytes": summe_bytes,
        "stromgleich": stromgleich,
        "kapitel": kapitel,
        "regel": "Gebackene Zelle == gestreamte Zelle: jeder Block ist dieselbe kanonische Kapitel-Meldung, die der Streamer liefert — Hand-Edits sind eingearbeitet, die Generateur-Keime ruhen.",
    }))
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
            "Ein Kapitel Streuung deterministisch erzeugen: 'dokument', 'schicht', 'cx', 'cz', optional 'kante' (4..=512 m) und 'zaehler' — die Schicht traegt die Regel (dichte, okaven, skala_min, skala_max) und darf eine Karte referenzieren ('karte', 'marge', 'dichte_rezete', 'sonst_faktor'): dann haengt ihr Kapitel-Keim am Regions-Stempel der Karte, und die Punkte werden nach den Dichte-Rezepten der ueberstrichenen Zellen gewichtet; Punkte sind auf Viertelmillimeter gequantelt, der Inhaltsstempel beweist: gleiche Beschreibung, gleiche Punkte, auf jeder Maschine; Gewaesser des Dokuments ('gewaesser') raumen generierte Punkte aus Flussbetten — Hand-Edite bleiben verschont, der Abzug meldet sich als 'wasser_abzug'",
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
    seam.register(
        ToolSpec::new(
            "pcg.zelle",
            "Eine generierte Clipmap-Zelle melden: 'dokument', 'schicht', 'stufe', 'x', 'y', optional 'basis' (Vorgabe 64 m) und 'zaehler' — grobe Zellen fuegen ihre Unterkapitel kapitelmajor zusammen, feine sind exakt ein 'pcg.chip': gleiche Beschreibung, gleiche Punkte, auf jeder Maschine",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "stufe": { "typ": "number" },
                "x": { "typ": "number" },
                "y": { "typ": "number" },
                "basis": { "typ": "number" },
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
            let ganzzahl = |name: &str| -> Result<i64, String> {
                args.get(name)
                    .and_then(|v| v.as_i64())
                    .filter(|v| v.abs() <= 1_000_000)
                    .ok_or(format!("'{name}' muss eine ganze Zahl sein"))
            };
            let stufe = ganzzahl("stufe")?;
            if !(0..=7).contains(&stufe) {
                return Err(format!("Stufe {stufe} ausserhalb 0..=7"));
            }
            let basis = args.get("basis").and_then(|v| v.as_f64()).unwrap_or(64.0);
            let zaehler = args
                .get("zaehler")
                .and_then(|v| v.as_f64())
                .filter(|z| z.is_finite() && *z >= 0.0)
                .map(|z| z as u64)
                .unwrap_or(0);
            zellen_melden(
                dok,
                schicht,
                zaehler,
                (stufe as u8, ganzzahl("x")?, ganzzahl("y")?),
                basis,
                true,
            )
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.stream",
            "Generierte Zellen durch den echten Streamer gehen lassen: 'dokument', 'schicht', optional 'anker' [[x,z],…], 'frames' (1..=8 je Anker), 'basis', 'radius', 'stufen', 'budget_bytes', 'inflight', 'zaehler' — Clipmap und Streamer Schritt fuer Schritt, meldet Ereignisse und Residenten samt Stempeln; der zweite Marsch beweist mit 'wiederholung_gleich': der Lauf ist zeichengleich wiederholbar",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "anker": {},
                "frames": { "typ": "number" },
                "basis": { "typ": "number" },
                "radius": { "typ": "number" },
                "stufen": { "typ": "number" },
                "budget_bytes": { "typ": "number" },
                "inflight": { "typ": "number" },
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
            let anker: Vec<(f64, f64)> = match args.get("anker") {
                None | Some(Value::Null) => vec![(0.0, 0.0)],
                Some(liste) => {
                    let eintraege = liste
                        .as_array()
                        .ok_or("'anker' muss eine Liste von [x,z] sein")?;
                    eintraege
                        .iter()
                        .map(|e| {
                            let a = e.as_array().filter(|a| a.len() == 2).ok_or("Anker muss [x,z] sein")?;
                            let x = a[0].as_f64().ok_or("Anker-x muss eine Zahl sein")?;
                            let z = a[1].as_f64().ok_or("Anker-z muss eine Zahl sein")?;
                            Ok((x, z))
                        })
                        .collect::<Result<_, String>>()?
                }
            };
            let frames = args.get("frames").and_then(|v| v.as_i64()).unwrap_or(3);
            let radius = args.get("radius").and_then(|v| v.as_i64()).unwrap_or(2);
            let stufen = args.get("stufen").and_then(|v| v.as_i64()).unwrap_or(3);
            let inflight = args.get("inflight").and_then(|v| v.as_i64()).unwrap_or(2);
            // Vor dem Engpass-Stretch ehrlich pruefen — sonst wanderen
            // krumme Zahlen als wrapende Werte in den Kernel.
            for (name, wert, hoch) in
                [("frames", frames, MAX_FRAMES as i64), ("radius", radius, MAX_RADIUS_CLIP as i64),
                 ("stufen", stufen, MAX_STUFEN as i64), ("inflight", inflight, MAX_INFLIGHT as i64)]
            {
                if !(1..=hoch).contains(&wert) {
                    return Err(format!("'{name}' muss eine ganze Zahl von 1 bis {hoch} sein"));
                }
            }
            let budget = args
                .get("budget_bytes")
                .and_then(|v| v.as_f64())
                .filter(|b| b.is_finite() && *b >= 1.0)
                .map(|b| b as u64)
                .unwrap_or(16_384);
            let basis = args.get("basis").and_then(|v| v.as_f64()).unwrap_or(64.0);
            let zaehler = args
                .get("zaehler")
                .and_then(|v| v.as_f64())
                .filter(|z| z.is_finite() && *z >= 0.0)
                .map(|z| z as u64)
                .unwrap_or(0);
            stream_gehen(
                dok,
                schicht,
                zaehler,
                &MarschPlan {
                    basis,
                    radius: radius as u32,
                    stufen: stufen as u8,
                    budget_bytes: budget,
                    inflight: inflight as usize,
                    frames: frames as usize,
                },
                &anker,
            )
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.graph",
            "PCG-Graphen anlegen und pruefen (Wurzel-Schluessel 'graphen', keine Schicht): 'dokument', 'graph', optional 'knoten' [{id, typ: streuung|biom|kacheln, ...}] — ohne 'knoten' wird der vorhandene Graph compiliert gemeldet, mit 'knoten' wandert die Kette ins Dokument und kommt als 'dokument_neu' zurueck; 'eingang' zeigt nur auf fruehere Knoten, Zyklen sind nach Bauart unmöglich",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "graph": { "typ": "string" },
                "knoten": {}
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("graph")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'graph' fehlt")?;
            graph_melden(dok, name, args.get("knoten").filter(|v| !v.is_null()))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.erzeuge",
            "Einen Graphen als echten ECS-Schedule ueber ein Kapitel fahren: 'dokument', 'graph', 'zelle' [cx,cz], optional 'kante' (Vorgabe 64 m) und 'zaehler' — ein System je Knoten in fester Reihenfolge (Streuung, Biom-Regel, Kachelbau ohne Backtracking), meldet Punkte mit Herkunfts-Knoten und Art samt Stempel; das Wiederholungsbein beweist 'wiederholung_gleich' — im Spiel laeuft derselbe Schedule durch dieselbe Tuer",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "graph": { "typ": "string" },
                "zelle": {},
                "kante": { "typ": "number" },
                "zaehler": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("graph")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'graph' fehlt")?;
            let zelle = args
                .get("zelle")
                .and_then(|v| v.as_array())
                .filter(|a| a.len() == 2)
                .ok_or("'zelle' muss [cx, cz] sein")?;
            let ganzzahl = |v: &Value, name: &str| -> Result<i64, String> {
                v.as_i64()
                    .ok_or_else(|| format!("'{name}' muss eine ganze Zahl sein"))
            };
            let kante = args.get("kante").and_then(|v| v.as_f64()).unwrap_or(64.0);
            let zaehler = args
                .get("zaehler")
                .and_then(|v| v.as_f64())
                .filter(|z| z.is_finite() && *z >= 0.0)
                .map(|z| z as u64)
                .unwrap_or(0);
            graph_erzeugen(
                dok,
                name,
                zaehler,
                (ganzzahl(&zelle[0], "zelle[0]")?, ganzzahl(&zelle[1], "zelle[1]")?),
                kante,
            )
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.ueber",
            "Hand-Edits authorisieren (Wurzel-Schluessel 'uebermalt', keine Schicht): 'dokument', 'schicht' und ein Modus — 'edite' [..] ersetzt die Liste, 'wirkung' 'setzen' ('position' [x,z], optional 'skala', 'art') oder 'loeschen' ('position', 'radius') haengt einen Edit an, 'wirkung' 'zuruecknehmen' mit 'index' entfernt einen; die Tuer speichert nichts, sie meldet 'dokument_neu' samt Sofortblick aufs betroffene Kapitel — der Merge wirkt hinten in jedem Kapitel (pcg.chip, Streamer, Graph-Streuung), die Generateur-Keime ruhen",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "edite": {},
                "wirkung": { "typ": "string" },
                "position": {},
                "radius": { "typ": "number" },
                "skala": { "typ": "number" },
                "art": { "typ": "string" },
                "index": { "typ": "number" }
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
            let mut modus = serde_json::Map::new();
            for feld in ["edite", "wirkung", "position", "radius", "skala", "art", "index"] {
                if let Some(w) = args.get(feld) {
                    modus.insert(feld.to_string(), w.clone());
                }
            }
            ueber_melden(dok, schicht, &Value::Object(modus))
        },
    );
    seam.register(
        ToolSpec::new(
            "pcg.backe",
            "Ein Kapitel-Fenster zu statischen Zellen backen: 'dokument', 'schicht', 'von' [cx,cz], 'bis' [cx,cz], optional 'kante' (Vorgabe 64 m), 'zaehler' und 'punkte' (bool) — je Kapitel Dateiname nach FileStore-Konvention (l0_x.._y..bin), Stempel, Groesse und auf Wunsch der kanonische Block; das Paritaetsbein haelt jede Zelle gegen denselben Umweg durch die Streamer-Naht ('stromgleich') — gebacken == gestreamt, Hand-Edits eingearbeitet",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "schicht": { "typ": "string" },
                "von": {},
                "bis": {},
                "kante": { "typ": "number" },
                "zaehler": { "typ": "number" },
                "punkte": { "typ": "boolean" }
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
            let ecke = |name: &str| -> Result<(i64, i64), String> {
                let a = args
                    .get(name)
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 2)
                    .ok_or(format!("'{name}' muss [cx, cz] sein"))?;
                let g = |v: &Value| -> Result<i64, String> {
                    v.as_i64().ok_or(format!("'{name}' braucht ganze Zahlen"))
                };
                Ok((g(&a[0])?, g(&a[1])?))
            };
            let von = ecke("von")?;
            let bis = ecke("bis")?;
            let kante = args.get("kante").and_then(|v| v.as_f64()).unwrap_or(64.0);
            let zaehler = args
                .get("zaehler")
                .and_then(|v| v.as_f64())
                .filter(|z| z.is_finite() && *z >= 0.0)
                .map(|z| z as u64)
                .unwrap_or(0);
            let mit_punkte = args
                .get("punkte")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            backen(dok, schicht, zaehler, von, bis, kante, mit_punkte)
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
    fn karten_leser_stichproben_und_wertebereich() {
        // Der Leser (Schlag zwei „Wetterkarte als Weltbeschreibung"):
        // Stichproben wie die Abtast-Tuer, Wertevorrat ehrlich abgelesen,
        // krumme Karte abgesagt — alles vor der ersten Klima-Zelle.
        let werte: Vec<i64> = (0..16).map(|i| (i % 3) + 1).collect();
        let dok = biom_karte(werte.clone());
        let leser = KartenLeser::lesen(&dok, "biom").unwrap();
        assert_eq!(leser.name(), "biom");
        assert_eq!(leser.abtast(130.0, 5.0), Some(werte[1]));
        assert_eq!(leser.abtast(0.0, 0.0), Some(werte[0]));
        assert_eq!(leser.abtast(511.9, 511.9), Some(werte[15]));
        assert_eq!(
            leser.abtast(-1.0, 5.0),
            None,
            "ausserhalb raet der Leser nicht"
        );
        assert_eq!(leser.abtast(512.0, 5.0), None, "scharfe Grenze");
        assert_eq!(leser.abtast(f64::NAN, 0.0), None);
        assert_eq!(leser.wertebereich(), (1, 3));
        // Flache Karte: Bereich oben == unten.
        let flach = biom_karte(vec![5; 16]);
        assert_eq!(
            KartenLeser::lesen(&flach, "biom").unwrap().wertebereich(),
            (5, 5)
        );
        // Krumme oder fehlende Karte: ehrliche Absage.
        assert!(KartenLeser::lesen(&dok, "fehlend").is_err());
        let mut krumm = dok.clone();
        krumm["karten"]["biom"]["werte"] = json!([1, 2]);
        assert!(KartenLeser::lesen(&krumm, "biom").is_err());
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

    // ── Laufzeit-Kapitelbildung im Streamer (M12 Kasten 3) ───────────

    #[test]
    fn pcgzelle_fein_ist_chip_wortgleich() {
        let dok = streusaat(0.004);
        let z = zellen_melden(&dok, "streusaat", 0, (0, 2, 5), 64.0, true).unwrap();
        let k = chip(&dok, "streusaat", 0, 2, 5, 64.0).unwrap();
        assert_eq!(
            z["kapitel_anzahl"],
            json!(1),
            "eine Basiszelle ist ein Kapitel"
        );
        assert_eq!(z["punkte"], k["punkte"], "Punktliste wie beim Kapitel");
        assert_eq!(z["anzahl"], k["anzahl"]);
        assert_eq!(z["kapitel"][0], json!([2, 5, k["stempel"]]));
    }

    #[test]
    fn pcgzelle_grob_fuegt_kapitel_zusammen() {
        let dok = streusaat(0.004);
        // basis 256, Stufe 2 → Kante 1024 m → vier Unterkapitel à 512 m.
        let z = zellen_melden(&dok, "streusaat", 0, (2, 1, 1), 256.0, true).unwrap();
        assert_eq!(z["kapitel_anzahl"], json!(4));
        assert_eq!(z["kapitel_kante"], json!(512.0));
        let mut summe = 0u64;
        let mut punkte: Vec<Value> = Vec::new();
        for (j, i) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            let kap = chip(&dok, "streusaat", 0, 2 + i, 2 + j, 512.0).unwrap();
            summe += kap["anzahl"].as_u64().unwrap();
            punkte.extend(kap["punkte"].as_array().unwrap().iter().cloned());
        }
        assert_eq!(z["anzahl"], json!(summe), "Zellzahl = Summe der Kapitel");
        assert_eq!(z["punkte"], json!(punkte), "kapitelmajor, zeilenmajor");
        // Zweiter Aufruf: zeichengleich — Determinismus ohne Ausrede.
        assert_eq!(
            z,
            zellen_melden(&dok, "streusaat", 0, (2, 1, 1), 256.0, true).unwrap()
        );
    }

    #[test]
    fn strom_marsch_ist_wiederholbar_und_budget_treu() {
        let dok = streusaat(0.004);
        let m = stream_gehen(
            &dok,
            "streusaat",
            0,
            &MarschPlan {
                basis: 64.0,
                radius: 2,
                stufen: 3,
                budget_bytes: 16_384,
                inflight: 2,
                frames: 4,
            },
            &[(0.0, 0.0), (300.0, 0.0)],
        )
        .unwrap();
        assert_eq!(
            m["wiederholung_gleich"],
            json!(true),
            "derselbe Marsch, gleiches Protokoll"
        );
        assert!(
            m["anzahl_ereignisse"].as_u64().unwrap() > 0,
            "es muss Bewegung geben"
        );
        let geladen = m["ereignisse"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|frame| frame.as_array().unwrap().iter())
            .filter(|e| e.as_str().unwrap_or_default().starts_with('L'))
            .count();
        assert!(geladen > 0, "generierte Zellen werden geladen");
        assert!(
            m["resident_bytes"].as_u64().unwrap() <= 16_384,
            "das Budget gilt — auch hier"
        );
        // Jede Residentin trägt ihren Kapitelstempel — Inhalt ist adressierbar.
        for r in m["resident"].as_array().unwrap() {
            assert!(r["stempel"].as_str().unwrap().len() == 16);
        }
    }

    #[test]
    fn grobe_zelle_reagiert_nur_ihrer_region() {
        // 256-m-Zelle (vier 128-m-Kartenfelder) an der Karte (0,0).
        let dok = biom_karte(vec![1; 16]);
        let vorher = zellen_melden(&dok, "streusaat", 0, (1, 0, 0), 128.0, false).unwrap();
        // Ferne Farbe (Zelle 3,3): die Zelle liest sie nicht — Stempel bleibt.
        let mut malt = dok.clone();
        malt["karten"]["biom"]["werte"][15] = json!(9);
        let danach = zellen_melden(&malt, "streusaat", 0, (1, 0, 0), 128.0, false).unwrap();
        assert_eq!(
            vorher["stempel"], danach["stempel"],
            "fern gemalt, hier ruhig"
        );
        // Farbe in der Lesezone (Zelle 1,1): die Zelle würfelt.
        let mut naechster = dok.clone();
        naechster["karten"]["biom"]["werte"][5] = json!(9);
        let gerollt = zellen_melden(&naechster, "streusaat", 0, (1, 0, 0), 128.0, false).unwrap();
        assert_ne!(vorher["stempel"], gerollt["stempel"], "gelesen, gewuerfelt");
    }

    #[test]
    fn zelle_und_stream_tueren_melden_was_der_kernel_weiss() {
        let ctx = welt("laufzeit_zellen");
        let dok = streusaat(0.004);
        let tuer = ctx
            .call(
                "pcg.zelle",
                json!({ "dokument": dok, "schicht": "streusaat", "stufe": 1, "x": 2, "y": 3 }),
            )
            .unwrap();
        let kernel = zellen_melden(&dok, "streusaat", 0, (1, 2, 3), 64.0, true).unwrap();
        assert_eq!(tuer, kernel, "Tuer == Kernel — ein Code, ein Wort");
        let s = ctx
            .call(
                "pcg.stream",
                json!({ "dokument": dok, "schicht": "streusaat",
                        "anker": [[0.0, 0.0]], "frames": 3 }),
            )
            .unwrap();
        assert_eq!(s["wiederholung_gleich"], json!(true));
        // Kappen und Form: ehrliche Absagen durch die Türen.
        assert!(
            ctx.call(
                "pcg.zelle",
                json!({ "dokument": dok, "schicht": "streusaat", "stufe": 9, "x": 0, "y": 0 })
            )
            .is_err(),
            "Stufenkappe"
        );
        assert!(ctx
            .call("pcg.zelle", json!({ "dokument": dok, "schicht": "streusaat", "stufe": 0, "x": 0, "y": 0, "basis": 1.0 }))
            .is_err(), "Basis unter der Kante");
        assert!(
            ctx.call(
                "pcg.stream",
                json!({ "dokument": dok, "schicht": "streusaat", "radius": 99 })
            )
            .is_err(),
            "Radienkappe"
        );
        assert!(
            ctx.call(
                "pcg.stream",
                json!({ "dokument": dok, "schicht": "streusaat", "frames": -1 })
            )
            .is_err(),
            "keine rueckwaerts laufende Maelche"
        );
        assert!(
            ctx.call(
                "pcg.stream",
                json!({ "dokument": dok, "schicht": "nirgends" })
            )
            .is_err(),
            "unbekannte Schicht"
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    // ── PCG-Graphen als ECS-Schedules (M12 Kasten 4) ─────────────────

    fn graph_dok(knoten: Value) -> Value {
        json!({
            "gelaende": { "okaven": 4, "hoehe": 12.0 },
            "streusaat": { "dichte": 0.004, "okaven": 3, "skala_min": 0.8, "skala_max": 1.2 },
            "karten": { "biom": {
                "ursprung": [0.0, 0.0], "zelle": 128.0,
                "breite": 4, "hoehe": 4, "werte": [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1]
            } },
            "graphen": { "test": { "knoten": knoten } },
        })
    }

    #[test]
    fn graph_streuung_ist_chip_wortgleich() {
        let dok = graph_dok(json!([
            { "id": "streu", "typ": "streuung", "schicht": "streusaat" }
        ]));
        let g = graph_erzeugen(&dok, "test", 0, (2, 3), 64.0).unwrap();
        let k = chip(&dok, "streusaat", 0, 2, 3, 64.0).unwrap();
        assert!(
            k["anzahl"].as_u64().unwrap() > 0,
            "Nullpunkte waeren ein Feind"
        );
        assert_eq!(
            g["punkte"], k["punkte"],
            "ein Streu-Knoten ist genau ein Kapitel"
        );
        assert_eq!(g["stempel"], k["stempel"]);
        assert_eq!(g["anzahl"], k["anzahl"]);
        assert_eq!(g["systeme"], json!(["streu"]), "ein System je Knoten");
        assert_eq!(g["wiederholung_gleich"], json!(true));
        assert_eq!(g["knoten"][0]["typ"], json!("streuung"));
    }

    #[test]
    fn graph_bau_wehrt_unfug_ab() {
        // Spaeterer Eingang: Zyklen sind nach Bauart unmöglich.
        assert!(graph_bauen(
            &graph_dok(json!([
                { "id": "a", "typ": "biom", "eingang": "b", "art": "tanne" },
                { "id": "b", "typ": "streuung", "schicht": "streusaat" }
            ])),
            "test",
            0
        )
        .is_err());
        // Unbekannte Schicht, unbekannter Typ, doppelte ID.
        assert!(graph_bauen(
            &graph_dok(json!([{ "id": "s", "typ": "streuung", "schicht": "nirgends" }])),
            "test",
            0
        )
        .is_err());
        assert!(graph_bauen(
            &graph_dok(json!([{ "id": "s", "typ": "wunderland" }])),
            "test",
            0
        )
        .is_err());
        assert!(graph_bauen(
            &graph_dok(json!([
                { "id": "s", "typ": "streuung", "schicht": "streusaat" },
                { "id": "s", "typ": "streuung", "schicht": "streusaat" }
            ])),
            "test",
            0
        )
        .is_err());
        // Biom ohne Wirkung und Werte ohne Karte.
        assert!(graph_bauen(
            &graph_dok(json!([
                { "id": "s", "typ": "streuung", "schicht": "streusaat" },
                { "id": "n", "typ": "biom", "eingang": "s" }
            ])),
            "test",
            0
        )
        .is_err());
        assert!(graph_bauen(
            &graph_dok(json!([
                { "id": "s", "typ": "streuung", "schicht": "streusaat" },
                { "id": "n", "typ": "biom", "eingang": "s", "werte": [1] }
            ])),
            "test",
            0
        )
        .is_err());
        // Vertrag nennt eine unbekannte Kachelart.
        assert!(graph_bauen(
            &graph_dok(json!([
                { "id": "m", "typ": "kacheln", "raster": [2, 2],
                  "kacheln": [{ "art": "w" }], "vertraege": [["w", "z"]] }
            ])),
            "test",
            0
        )
        .is_err());
        // Ohne graphen-Schluessel gibt es nichts zu melden.
        assert!(graph_bauen(&streusaat(0.004), "test", 0).is_err());
    }

    #[test]
    fn graph_biom_filtert_und_taufen() {
        let knoten = json!([
            { "id": "streu", "typ": "streuung", "schicht": "streusaat" },
            { "id": "taufe", "typ": "biom", "eingang": "streu", "karte": "biom",
              "werte": [1], "art": "tanne" }
        ]);
        let dok = graph_dok(knoten.clone());
        let g = graph_erzeugen(&dok, "test", 0, (0, 0), 128.0).unwrap();
        let c = chip(&dok, "streusaat", 0, 0, 0, 128.0).unwrap();
        let gesetzt = c["anzahl"].as_u64().unwrap();
        assert!(gesetzt > 0);
        assert_eq!(
            g["anzahl"],
            json!(2 * gesetzt),
            "Streu- und Tauf-Knoten zaehlen zusammen"
        );
        assert_eq!(g["knoten"][1]["anzahl"], json!(gesetzt));
        // Jeder getaufte Punkt traegt seine Art — Punkte des Streuknotens nicht.
        let arten: Vec<Option<&str>> = g["punkte"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_array().unwrap().get(3).and_then(|v| v.as_str()))
            .collect();
        assert!(arten[..gesetzt as usize].iter().all(|a| a.is_none()));
        assert!(arten[gesetzt as usize..]
            .iter()
            .all(|a| *a == Some("tanne")));
        // Fremde Werte filtern alles weg — ehrliche Null, kein Rat.
        let fremd = graph_dok(json!([
            { "id": "streu", "typ": "streuung", "schicht": "streusaat" },
            { "id": "taufe", "typ": "biom", "eingang": "streu", "karte": "biom",
              "werte": [9], "art": "tanne" }
        ]));
        let aus = graph_erzeugen(&fremd, "test", 0, (0, 0), 128.0).unwrap();
        assert_eq!(aus["knoten"][1]["anzahl"], json!(0));
        assert_eq!(aus["anzahl"], json!(gesetzt));
        assert_eq!(aus["wiederholung_gleich"], json!(true));
    }

    #[test]
    fn graph_kacheln_bauen_wiederholbar_nach_vertrag() {
        // Nur kreuzweise Vertraege: das Brett muss schachbrettartig fallen.
        let dok = graph_dok(json!([
            { "id": "mosaik", "typ": "kacheln", "raster": [3, 3],
              "kacheln": [{ "art": "w", "gewicht": 1 }, { "art": "l", "gewicht": 3 }],
              "vertraege": [["w", "l"]] }
        ]));
        let g = graph_erzeugen(&dok, "test", 0, (0, 0), 64.0).unwrap();
        assert_eq!(g["anzahl"], json!(9), "jede Zelle bekommt eine Kachel");
        assert_eq!(
            g["widerspruch"],
            Value::Null,
            "erfuellbar — kein Widerspruch"
        );
        assert_eq!(g["wiederholung_gleich"], json!(true));
        let arten: Vec<&str> = g["punkte"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p[3].as_str().unwrap())
            .collect();
        assert!(arten.contains(&"w") && arten.contains(&"l"));
        for z in 0..3usize {
            for x in 0..3usize {
                let a = arten[z * 3 + x];
                if x > 0 {
                    assert_ne!(a, arten[z * 3 + x - 1], "waagrechter Nachbar");
                }
                if z > 0 {
                    assert_ne!(a, arten[(z - 1) * 3 + x], "senkrechter Nachbar");
                }
            }
        }
    }

    #[test]
    fn graph_kacheln_melden_widerspruch_ehrlich() {
        // Einzelne Art, aber keine Vertraege — nach der ersten Zelle ist Engpass.
        let dok = graph_dok(json!([
            { "id": "eng", "typ": "kacheln", "raster": [2, 2],
              "kacheln": [{ "art": "x" }], "vertraege": [] }
        ]));
        let g = graph_erzeugen(&dok, "test", 0, (0, 0), 64.0).unwrap();
        assert!(
            g["widerspruch"].is_string(),
            "unerfuellbar wird gemeldet, nicht erraten"
        );
        assert_eq!(
            g["anzahl"],
            json!(1),
            "nur die erste Zelle ueberlebt den Engpass"
        );
        assert_eq!(
            g["wiederholung_gleich"],
            json!(true),
            "auch der Fehler ist deterministisch"
        );
    }

    #[test]
    fn graph_tueren_und_kernel_sprechen_ein_wort() {
        let ctx = welt("laufzeit_graphen");
        let basis = streusaat(0.004);
        let knoten = json!([{ "id": "streu", "typ": "streuung", "schicht": "streusaat" }]);
        let aut = ctx
            .call(
                "pcg.graph",
                json!({ "dokument": basis, "graph": "einfach", "knoten": knoten }),
            )
            .unwrap();
        assert_eq!(aut["laufbereit"], json!(true));
        assert_eq!(
            aut["systeme"],
            json!([{ "id": "streu", "typ": "streuung" }])
        );
        let dok = aut["dokument_neu"].clone();
        assert!(dok.get(GRAPHEN_SCHLUESSEL).is_some());
        // Pruefen ohne Einfuegen: dieselbe Antwort, kein neues Dokument.
        let prüf = ctx
            .call("pcg.graph", json!({ "dokument": dok, "graph": "einfach" }))
            .unwrap();
        assert_eq!(prüf["systeme"], aut["systeme"]);
        assert!(prüf["dokument_neu"].is_null());
        // Tuer == Kernel.
        let tuer = ctx
            .call(
                "pcg.erzeuge",
                json!({ "dokument": dok, "graph": "einfach", "zelle": [2, 3] }),
            )
            .unwrap();
        let kernel = graph_erzeugen(&dok, "einfach", 0, (2, 3), 64.0).unwrap();
        assert_eq!(tuer, kernel, "Tuer == Kernel — ein Code, ein Wort");
        // Graphen sind Steuerdaten, keine Schichten — und sie verschieben
        // keine Saat: der Schichtkeim bleibt zeichengleich.
        assert_eq!(schichten(&basis).unwrap(), schichten(&dok).unwrap());
        assert_eq!(
            schicht_keim(&basis, "streusaat", 0).unwrap(),
            schicht_keim(&dok, "streusaat", 0).unwrap()
        );
        assert_ne!(
            welt_id(&basis, 0).unwrap(),
            welt_id(&dok, 0).unwrap(),
            "der Graph aendert die Inhaltsadresse"
        );
        // Kappen und Form: ehrliche Absagen durch die Tueren.
        let viel = Value::Array(
            (0..(MAX_KNOTEN + 6))
                .map(
                    |i| json!({ "id": format!("k{i}"), "typ": "streuung", "schicht": "streusaat" }),
                )
                .collect(),
        );
        assert!(
            ctx.call(
                "pcg.graph",
                json!({ "dokument": basis, "graph": "riesig", "knoten": viel })
            )
            .is_err(),
            "Knotenkappe"
        );
        assert!(ctx
            .call(
                "pcg.graph",
                json!({ "dokument": basis, "graph": "eng", "knoten":
                    [{ "id": "m", "typ": "kacheln", "raster": [99, 1], "kacheln": [{ "art": "x" }] }] })
            )
            .is_err(),
            "Rasterkappe");
        assert!(
            ctx.call(
                "pcg.erzeuge",
                json!({ "dokument": dok, "graph": "nirgends", "zelle": [0, 0] })
            )
            .is_err(),
            "fehlender Graph"
        );
        assert!(
            ctx.call(
                "pcg.erzeuge",
                json!({ "dokument": dok, "graph": "einfach", "zelle": [0, 0], "kante": 2.0 })
            )
            .is_err(),
            "Kanten unter der Untergrenze"
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    // ── Erzeugen → Nachbearbeiten: Hand-Edits und Bake (M12 Kasten 5) ──

    fn ueber_dok(edite: Value) -> Value {
        let mut dok = streusaat(0.004);
        dok["uebermalt"]["streusaat"]["edite"] = edite;
        dok
    }

    #[test]
    fn ohne_edite_oder_leere_liste_ruht_der_goldstempel() {
        let basis = streusaat(0.004);
        let leer = ueber_dok(json!([]));
        let a = chip(&basis, "streusaat", 0, 3, -2, 64.0).unwrap();
        let b = chip(&leer, "streusaat", 0, 3, -2, 64.0).unwrap();
        assert_eq!(a, b, "eine leere Handliste ist keine Hand");
        assert_eq!(a["stempel"], json!("44654470aed6b910"), "Gold ruht");
        assert!(b.get("uebermalt").is_none());
        // uebermalt ist Steuerdaten, keine Schicht — und es verschiebt
        // keine Saat, aber die Inhaltsadresse des Dokuments wandert.
        assert_eq!(schichten(&basis).unwrap(), schichten(&leer).unwrap());
        assert_eq!(
            schicht_keim(&basis, "streusaat", 0).unwrap(),
            schicht_keim(&leer, "streusaat", 0).unwrap()
        );
        assert_ne!(welt_id(&basis, 0).unwrap(), welt_id(&leer, 0).unwrap());
    }

    #[test]
    fn loeschkreis_tilgt_nur_die_punkte_in_seinem_kreis() {
        let basis = streusaat(0.004);
        let kap = chip(&basis, "streusaat", 0, 0, 0, 64.0).unwrap();
        let punkte = kap["punkte"].as_array().unwrap();
        assert!(!punkte.is_empty());
        let ziel = &punkte[0];
        let wx = ziel[0].as_i64().unwrap() as f64 / 4096.0;
        let wz = ziel[1].as_i64().unwrap() as f64 / 4096.0;
        let dok = ueber_dok(json!([
            { "wirkung": "loeschen", "position": [wx, wz], "radius": 1e-6 }
        ]));
        let gemischt = chip(&dok, "streusaat", 0, 0, 0, 64.0).unwrap();
        assert_eq!(gemischt["anzahl"], json!(punkte.len() - 1));
        assert_eq!(
            gemischt["uebermalt"],
            json!({ "geloescht": 1, "gesetzt": 0 })
        );
        assert_ne!(
            gemischt["stempel"], kap["stempel"],
            "Getilgtes aendert den Stempel"
        );
        // Der Rest haelt Reihenfolge und Inhalt — der gewählte Punkt fehlt.
        let rest: Vec<&Value> = punkte.iter().skip(1).collect();
        assert_eq!(gemischt["punkte"], json!(rest));
        // Deterministik: der Wiederholungslauf fällt wortgleich.
        assert_eq!(gemischt, chip(&dok, "streusaat", 0, 0, 0, 64.0).unwrap());
        // Andere Kapitel bleiben unberührt: ihr Stempel gleicht der nackten Welt.
        assert_eq!(
            chip(&dok, "streusaat", 0, 7, 9, 64.0).unwrap()["stempel"],
            chip(&basis, "streusaat", 0, 7, 9, 64.0).unwrap()["stempel"]
        );
    }

    #[test]
    fn handpunkte_setzen_taufen_und_sortieren() {
        let basis = streusaat(0.004);
        let dok = ueber_dok(json!([
            { "wirkung": "setzen", "position": [10.5, 20.25], "skala": 2.0, "art": "tanne" },
            { "wirkung": "setzen", "position": [5.0, 3.0] },
            { "wirkung": "setzen", "position": [10.5, 84.25] }
        ]));
        let kap = chip(&basis, "streusaat", 0, 0, 0, 64.0).unwrap();
        let gemischt = chip(&dok, "streusaat", 0, 0, 0, 64.0).unwrap();
        assert_eq!(
            gemischt["anzahl"],
            json!(kap["anzahl"].as_u64().unwrap() + 2)
        );
        assert_eq!(
            gemischt["uebermalt"],
            json!({ "geloescht": 0, "gesetzt": 2 })
        );
        let punkte = gemischt["punkte"].as_array().unwrap();
        let vierer = |liste: &Value| -> usize {
            liste
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p.as_array().unwrap().len() == 4)
                .count()
        };
        assert_eq!(
            vierer(&gemischt["punkte"]),
            1,
            "nur der getaufte Punkt hat vier Felder"
        );
        // Sortiert nach (x,z), nicht nach Autorenreihenfolge: 5,0 m vor 10,5 m.
        assert_eq!(punkte[punkte.len() - 2], json!([20480, 12288, 4096]));
        assert_eq!(
            punkte[punkte.len() - 1],
            json!([43008, 82944, 8192, "tanne"])
        );
        // Der dritte Handpunkt gehoert zu Kapitel (0,1) — nicht hierher.
        let daneben = chip(&dok, "streusaat", 0, 0, 1, 64.0).unwrap();
        assert_eq!(
            daneben["uebermalt"],
            json!({ "geloescht": 0, "gesetzt": 1 })
        );
        assert_eq!(vierer(&daneben["punkte"]), 0);
        assert_eq!(
            daneben["punkte"].as_array().unwrap().last().unwrap(),
            &json!([43008, 345088, 4096])
        );
    }

    #[test]
    fn graph_und_streamer_erben_die_hand() {
        let knoten = json!([{ "id": "streu", "typ": "streuung", "schicht": "streusaat" }]);
        let mut dok = graph_dok(knoten);
        dok["uebermalt"]["streusaat"]["edite"] =
            json!([{ "wirkung": "setzen", "position": [10.5, 20.25], "art": "tanne" }]);
        let g = graph_erzeugen(&dok, "test", 0, (0, 0), 128.0).unwrap();
        let k = chip(&dok, "streusaat", 0, 0, 0, 128.0).unwrap();
        assert_eq!(
            g["punkte"], k["punkte"],
            "der Graph erbt die Hand — gleiche Naht"
        );
        assert_eq!(g["stempel"], k["stempel"]);
        assert_eq!(g["wiederholung_gleich"], json!(true));
        // Streamer-Naht: die Stufe-0-Zelle traegt den Handpunkt wortgleich.
        let zelle = zellen_melden(&dok, "streusaat", 0, (0, 0, 0), 128.0, true).unwrap();
        assert_eq!(zelle["kapitel"][0][2], k["stempel"]);
        assert_eq!(zelle["punkte"], k["punkte"]);
        assert!(zelle["punkte"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p[3] == json!("tanne")));
    }

    #[test]
    fn backen_liefert_statische_zellen_mit_parietaetsbeweis() {
        let dok = ueber_dok(json!([
            { "wirkung": "setzen", "position": [10.5, 20.25], "skala": 2.0, "art": "tanne" }
        ]));
        let b = backen(&dok, "streusaat", 0, (0, 0), (1, 1), 64.0, true).unwrap();
        assert_eq!(b["anzahl_kapitel"], json!(4));
        assert_eq!(b["stromgleich"], json!(true), "gebacken == gestreamt");
        assert!(b["summe_bytes"].as_u64().unwrap() > 0);
        let nix = backen(&dok, "streusaat", 0, (0, 0), (1, 1), 64.0, false).unwrap();
        assert_eq!(
            nix["kapitel"][0].get("block"),
            None,
            "ohne 'punkte' kein Block"
        );
        let namen: Vec<&str> = b["kapitel"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["dateiname"].as_str().unwrap())
            .collect();
        assert_eq!(
            namen,
            vec![
                "l0_x0_y0.bin",
                "l0_x1_y0.bin",
                "l0_x0_y1.bin",
                "l0_x1_y1.bin"
            ]
        );
        assert_eq!(
            b["kapitel"][0]["uebermalt"],
            json!({ "geloescht": 0, "gesetzt": 1 })
        );
        // Kapitelstempel == aktuelle Grundwelt — gebacken, nicht geraten.
        let kap = chip(&dok, "streusaat", 0, 1, 1, 64.0).unwrap();
        assert_eq!(b["kapitel"][3]["stempel"], kap["stempel"]);
        assert_eq!(b["kapitel"][3]["block"], kap);
        // Wiederholung: dasselbe Fenster, dieselben Bytes.
        assert_eq!(
            b,
            backen(&dok, "streusaat", 0, (0, 0), (1, 1), 64.0, true).unwrap()
        );
        // Ehrliche Absagen: Fenster, Kante, Schicht, Form.
        assert!(backen(&dok, "streusaat", 0, (1, 0), (0, 0), 64.0, false).is_err());
        assert!(backen(&dok, "streusaat", 0, (0, 0), (4, 4), 64.0, false).is_err());
        assert!(backen(&dok, "streusaat", 0, (0, 0), (1, 1), 2.0, false).is_err());
        assert!(backen(&dok, "nirgends", 0, (0, 0), (0, 0), 64.0, false).is_err());
        let krumm = ueber_dok(json!([{ "wirkung": "loeschen", "position": [1.0, 1.0] }]));
        assert!(
            backen(&krumm, "streusaat", 0, (0, 0), (0, 0), 64.0, false).is_err(),
            "krumme Editliste sagt ab, bevor der erste Block gebacken wird"
        );
    }

    #[test]
    fn ueber_und_backe_tueren_sprechen_kernel_wort() {
        let ctx = welt("hand_edits");
        let basis = streusaat(0.004);
        let aut = ctx
            .call(
                "pcg.ueber",
                json!({
                    "dokument": basis, "schicht": "streusaat",
                    "wirkung": "setzen", "position": [10.5, 20.25], "skala": 2.0, "art": "tanne",
                }),
            )
            .unwrap();
        assert_eq!(aut["anzahl_edite"], json!(1));
        assert_eq!(
            aut["kapitel"],
            json!([0, 0]),
            "Sofortblick folgt der 64-m-Konvention"
        );
        assert_eq!(
            aut["kapitel_bericht"]["uebermalt"],
            json!({ "geloescht": 0, "gesetzt": 1 })
        );
        let dok = aut["dokument_neu"].clone();
        // Kernel == Tuer: derselbe Ruf ohne die Tuer faellt wortgleich.
        let kernel = ueber_melden(
            &basis,
            "streusaat",
            &json!({ "wirkung": "setzen", "position": [10.5, 20.25], "skala": 2.0, "art": "tanne" }),
        )
        .unwrap();
        assert_eq!(aut, kernel, "Tuer == Kernel — ein Code, ein Wort");
        // Anhaengen, Ersetzen, Zuruecknehmen — immer durch denselben Validator.
        let zweiter = ctx
            .call(
                "pcg.ueber",
                json!({
                    "dokument": dok, "schicht": "streusaat",
                    "wirkung": "loeschen", "position": [300.0, 400.0], "radius": 12.0,
                }),
            )
            .unwrap();
        assert_eq!(zweiter["anzahl_edite"], json!(2));
        let ersetzt = ctx
            .call(
                "pcg.ueber",
                json!({
                    "dokument": zweiter["dokument_neu"], "schicht": "streusaat",
                    "edite": [{ "wirkung": "setzen", "position": [1.0, 2.0] }],
                }),
            )
            .unwrap();
        assert_eq!(ersetzt["anzahl_edite"], json!(1));
        let zurueck = ctx
            .call(
                "pcg.ueber",
                json!({
                    "dokument": ersetzt["dokument_neu"], "schicht": "streusaat",
                    "wirkung": "zuruecknehmen", "index": 0,
                }),
            )
            .unwrap();
        assert_eq!(zurueck["anzahl_edite"], json!(0));
        // Die Hand schlaeft: ohne Edits ist die Welt wortgleich der nackten.
        assert_eq!(
            chip(&zurueck["dokument_neu"], "streusaat", 0, 3, -2, 64.0).unwrap(),
            chip(&basis, "streusaat", 0, 3, -2, 64.0).unwrap()
        );
        // Ehrliche Absagen durch die Tuer.
        assert!(
            ctx.call(
                "pcg.ueber",
                json!({ "dokument": basis, "schicht": "karten",
                        "wirkung": "setzen", "position": [1.0, 2.0] })
            )
            .is_err(),
            "Steuerdaten sind keine Schicht"
        );
        assert!(ctx
            .call(
                "pcg.ueber",
                json!({ "dokument": basis, "schicht": "streusaat",
                        "wirkung": "zaubern", "position": [1.0, 2.0] })
            )
            .is_err());
        assert!(
            ctx.call(
                "pcg.ueber",
                json!({ "dokument": basis, "schicht": "streusaat",
                        "wirkung": "loeschen", "position": [1.0, 2.0] })
            )
            .is_err(),
            "loeschen ohne Radius"
        );
        assert!(ctx
            .call(
                "pcg.ueber",
                json!({ "dokument": basis, "schicht": "streusaat" })
            )
            .is_err());
        assert!(
            ctx.call(
                "pcg.ueber",
                json!({ "dokument": basis, "schicht": "streusaat",
                        "wirkung": "zuruecknehmen", "index": 0 })
            )
            .is_err(),
            "nichts zurueckzunehmen"
        );
        let viel = Value::Array(
            (0..(MAX_EDITE + 1))
                .map(|i| json!({ "wirkung": "setzen", "position": [i as f64, 0.0] }))
                .collect(),
        );
        assert!(
            ctx.call(
                "pcg.ueber",
                json!({ "dokument": basis, "schicht": "streusaat", "edite": viel })
            )
            .is_err(),
            "Editkappe"
        );
        // Krumme Steuerdaten werden ehrlich abgesagt, nie still ignoriert.
        let muell = json!({
            "gelaende": { "okaven": 4, "hoehe": 12.0 },
            "streusaat": { "dichte": 0.004 },
            "uebermalt": "blabla",
        });
        assert!(
            chip(&muell, "streusaat", 0, 0, 0, 64.0).is_err(),
            "krummer 'uebermalt'-Root"
        );
        assert!(ueber_melden(&muell, "streusaat", &json!({ "edite": [] })).is_err());
        let mut eintrag_krumm = streusaat(0.004);
        eintrag_krumm["uebermalt"]["streusaat"] = json!(7);
        assert!(
            chip(&eintrag_krumm, "streusaat", 0, 0, 0, 64.0).is_err(),
            "krummer Schicht-Eintrag"
        );
        // Backen durch die Tuer: dasselbe Wort wie der Kernel.
        let tuer = ctx
            .call(
                "pcg.backe",
                json!({ "dokument": dok, "schicht": "streusaat", "von": [0, 0], "bis": [0, 1] }),
            )
            .unwrap();
        let kernel = backen(&dok, "streusaat", 0, (0, 0), (0, 1), 64.0, false).unwrap();
        assert_eq!(tuer, kernel);
        assert_eq!(tuer["stromgleich"], json!(true));
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }
}
