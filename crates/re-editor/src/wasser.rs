//! M14 — Gewaesser, Kasten 1: Fluss-Splines als Weltmerkmale.
//!
//! Der Kurvensockel: eine authored Mittellinie (Catmull-Rom über
//! Stützpunkte, nach Bogenlage gleichmäßig neu gesetzt) plus
//! Uferquerschnitt (breite, tiefe) und Fliessgeschwindigkeit.
//!
//! Zwei Zusagen, die dieser Kasten hält:
//!
//! * **Carven ohne Treppe.** Der Abgrund einer Rinne hängt an der
//!   *exakten* Distanz zur Kurvenpolyline, nicht an Rasterdistanz:
//!   wer um eine Biegung fliesst, trägt die Böschung mit — keine
//!   90-Grad-Stufen am Innenknick. Das Profil `tiefe * (1 - u^2)^2`
//!   gleitet mit Ableitung null ins Trockene, der Uferrand ist also
//!   auch noch stetig im Gefälle.
//! * **Beschreibung zuerst (M12-Doktrin).** Kurvenparameter sind
//!   Autoreneingabe, der Keim wird aus dem kanonischen Eintragstext
//!   abgeleitet; gemeldete Größen sind auf Viertelmillimeter
//!   gequantelt, der Stempel entscheidet, die Einfügereihenfolge nie.
//!
//! Determinismus heißt hier wörtlich: nur `+ - * /` und `sqrt`.
//! `hypot`, `powf` und die trigonometrische Familie sind
//! libmpfadabhängig und fliegen deshalb raus — was zählt, ist auf
//! jeder Maschine bitgleich nachrechenbar.
//!
//! Kasten 2 legt die Nutzung drauf: `wasser.band` meldet dasselbe
//! Mass als Bandgeometrie (Schienen in Uferbreite, UV in
//! Fliessrichtung), `wasser.carve` senkt das live Relief über das
//! Aetzprofil — durch die Historie, undo-sicher, selben Weg wie der
//! Pinsel des Terrain-Panels.
//!
//! Kasten 3 macht die Kurven zum Weltmerkmal im generativen Sinn:
//! der Abzug ([`abzug_bauen`]) räumt Gewässer aus der PCG-Streuung —
//! kein generierter Chipt bleibt im Flussbett, gemessen mit demselben
//! Abstand wie das Carve-Profil. Hand-Edite behalten das Wort, die
//! Keime ruhen immer; ohne Gewässer geht die Punktliste zeichengleich
//! durch, alle Goldstempel ruhen.

use serde_json::{json, Value};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};

use crate::pcg::{fnv1a, hex16, kanonisch, name_pruefen, quant};
use crate::terrain::{SharedTerrainDoc, TerrainDoc};
use crate::undo::{Command, SharedCommandStack};
use crate::{EditorState, SharedEditorState};
use std::sync::MutexGuard;

/// Gewässer sind Steuerdaten, keine Schichten: dieser Schlüssel wird
/// aus der Schichtliste herausgefiltert, damit Layer-Keime ruhen.
pub const GEWASSER_SCHLUESSEL: &str = "gewaesser";

/// Kappen — vor der ersten Arbeit geprüft, nie mitten im Rechenwerk.
const MAX_GEWAESSER: usize = 32;
const MIN_STUETZ: usize = 2;
const MAX_STUETZ: usize = 256;
/// Kürzeste erlaubte Spannweite (Meter): kürzere Segmente machen die
/// centripetale Knotung instabil, also sagt sie der Validator ab.
const MIN_CHORD: f64 = 0.0001;
const MIN_BREITE: f64 = 0.0625;
const MAX_BREITE: f64 = 4096.0;
const MAX_TIEFE: f64 = 512.0;
const MAX_FLIESSEN: f64 = 64.0;
const SCHRITT_MIN: f64 = 0.25;
const SCHRITT_MAX: f64 = 64.0;
/// Resampling-Kappe: längere Flüsse müssen den Schritt erhöhen.
const MAX_SCHRITTE: usize = 8192;
/// Feste Feinproben je Spanne — dieselbe Eingabe, dieselbe Polyline.
const ABTAST: usize = 16;
const MIN_KANTE: f64 = 4.0;
const MAX_KANTE: f64 = 512.0;
const MAX_ZELLEN: usize = 4096;
/// Kappe der mitgemeldeten Punkte — lange Fluesse melden den Rest nur
/// als Zahl und sagen es mit `vollstaendig` ehrlich.
const MAX_GEMELDET: usize = 4096;
const MAX_POS: f64 = 1e7;
/// Carbe-Kappe: Proben mal betroffenes Rasterfenster — schützt vor
/// dem worst case (langer Fluss x grosses Relief) und wird VOR der
/// ersten Distanzrechnung geprueft.
const MAX_CARBEIT: u64 = 4_000_000;
/// Abzug-Kappe (Kasten 3): Chipts mal Kurvenproben — konservativ
/// ueber alle Kurven zusammen geschaetzt, vor der ersten Wurzel.
const MAX_ABZUG: u64 = 8_000_000;

/// Der Deskriptor der Gewässer-Stufe: alle Türen unter `wasser.`.
pub fn wasser_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-wasser".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "wasser.".into(),
        summary: "Gewaesser als Weltmerkmal: authorte Fluss-Splines \
                  (Catmull-Rom, bogenlaenglich neu gesetzt) mit \
                  Uferquerschnitt, carven ueber exakte Kurvendistanz \
                  ohne Rastertreppe und der Zell-Index als reiner \
                  Streaming-Index"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `wasser.*`-Werkzeuge über die
/// Naht. Der Kernel ist rein — nur `wasser.carve` schreibt durch die
/// Historie ins Relief, genau wie der Pinsel des Terrain-Panels.
pub struct WasserPlugin {
    desc: PluginDescriptor,
    terrain: crate::terrain::SharedTerrainDoc,
    state: SharedEditorState,
    undo: SharedCommandStack<EditorState>,
}

impl WasserPlugin {
    pub fn new(
        terrain: crate::terrain::SharedTerrainDoc,
        state: SharedEditorState,
        undo: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: wasser_descriptor(),
            terrain,
            state,
            undo,
        }
    }
}

impl EnginePlugin for WasserPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_wasser_tools(&mut seam);
        register_carve_tools(
            &mut seam,
            self.terrain.clone(),
            self.state.clone(),
            self.undo.clone(),
        );
        register_krater_tools(
            &mut seam,
            self.terrain.clone(),
            self.state.clone(),
            self.undo.clone(),
        );
        Ok(())
    }
}

// ── Die authorte Kurve ───────────────────────────────────────────────

/// Eine Fluss-Mittellinie, so wie der Autor sie gemeint hat.
#[derive(Clone, Debug)]
pub struct Kurve {
    pub name: String,
    /// Stützpunkte in Weltmetern — die Beschreibung, nicht die Geometrie.
    pub stuetz: Vec<(f64, f64)>,
    /// Volle Uferbreite (Meter); die halbe Breite ist derwirkt.
    pub breite: f64,
    /// Sohlentiefe unter der Landschaft (Meter).
    pub tiefe: f64,
    /// Fliessgeschwindigkeit (m/s) — für später: Transport und UV-Drift.
    pub fliessen: f64,
    /// Catmull-Rom-Spannung: 0 = volle Spline, 1 = Polylinie.
    pub spannung: f64,
    /// Fliessrichtung entlang oder gegen die wachsende Bogenlage.
    pub umgekehrt: bool,
}

impl Kurve {
    fn halbe_breite(&self) -> f64 {
        self.breite / 2.0
    }
}

/// Ein Kurvenfund: was die exakte Distanz über einen Punkt weiß.
struct Fund {
    abstand: f64,
    bogen: f64,
    richtung: (f64, f64),
    segment: usize,
}

/// Längenmaß — bewusst `sqrt(dx*dx + dy*dy)` und nicht `hypot`:
/// nur die Grundrechenarten plus Wurzel sind über alle Backends
/// bitgleich zugesichert.
fn chord(a: (f64, f64), b: (f64, f64)) -> f64 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    (dx * dx + dy * dy).sqrt()
}

fn misch(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn punkt_misch(a: (f64, f64), b: (f64, f64), t: f64) -> (f64, f64) {
    (misch(a.0, b.0, t), misch(a.1, b.1, t))
}

/// Gespiegelter Nachbar an den Kurvenenden: er hält die centripetale
/// Knotung positiv, ohne einen Stützpunkt zu erfinden.
fn spiegel(fern: (f64, f64), nahe: (f64, f64)) -> (f64, f64) {
    (2.0 * nahe.0 - fern.0, 2.0 * nahe.1 - fern.1)
}

/// Eine centripetale Catmull-Rom-Spanne zwischen `p1` und `p2`
/// (alpha = 1/2, daher nur Wurzeln). `spannung` mischt die Sehne
/// hinein: 0 = reine Spline, 1 = Polylinienzug.
fn spanne(
    p0: (f64, f64),
    p1: (f64, f64),
    p2: (f64, f64),
    p3: (f64, f64),
    s: f64,
    spannung: f64,
) -> (f64, f64) {
    let t0 = 0.0_f64;
    let t1 = t0 + chord(p0, p1);
    let t2 = t1 + chord(p1, p2);
    let t3 = t2 + chord(p2, p3);
    let t = t1 + (t2 - t1) * s;
    let a1 = punkt_misch(p0, p1, (t - t0) / (t1 - t0));
    let b1 = punkt_misch(p1, p2, (t - t1) / (t2 - t1));
    let c1 = punkt_misch(p2, p3, (t - t2) / (t3 - t2));
    let a2 = punkt_misch(a1, b1, (t - t0) / (t2 - t0));
    let b2 = punkt_misch(b1, c1, (t - t1) / (t3 - t1));
    let spline = punkt_misch(a2, b2, (t - t1) / (t2 - t1));
    let gerade = punkt_misch(p1, p2, s);
    punkt_misch(spline, gerade, spannung)
}

/// Stützpunkte → feine Polyline mit fester Probenzahl je Spanne.
/// Die Enden werden gespiegelt, damit die Knotung überall positiv ist.
fn abtasten(k: &Kurve) -> Vec<(f64, f64)> {
    let p = &k.stuetz;
    let n = p.len();
    let mut pfad = Vec::with_capacity((n - 1) * ABTAST + 1);
    for i in 0..n - 1 {
        let prev = if i == 0 {
            spiegel(p[1], p[0])
        } else {
            p[i - 1]
        };
        let next = if i + 2 == n {
            spiegel(p[i], p[i + 1])
        } else {
            p[i + 2]
        };
        for s in 0..ABTAST {
            let t = s as f64 / ABTAST as f64;
            pfad.push(spanne(prev, p[i], p[i + 1], next, t, k.spannung));
        }
    }
    if let Some(&letzter) = p.last() {
        pfad.push(letzter);
    }
    pfad
}

/// Ein Kurvenweg: die Punkte, ihre Bogenlagen und die Sehnenlaenge.
type Pfad = (Vec<(f64, f64)>, Vec<f64>, f64);

/// Polyline → nach Bogenlage gleichmäßig neu gesetzt. Liefert die
/// neuen Punkte, ihre Bogenlagen und die Sehnenlänge der Kurve.
/// Lineare Interpolation entlang der Feinpolyline — keine
/// Transzendenten außer der Wurzel im Maß selbst.
///
/// `gestecke` nennt die Indizes der authorten Stützpunkte in der
/// Feinpolyline: ihre Bogenlage bleibt als Ziel im Raster stehen und
/// ihr Punkt wird exakt übernommen. Sonst schnitte der gleichmäßige
/// Schritt eine scharfe Biegung ab, und die authorte Kurve wäre nicht
/// mehr die gemeldete.
fn umsetzen(pfade: &[(f64, f64)], schritt: f64, gestecke: &[usize]) -> Result<Pfad, String> {
    if pfade.len() < 2 {
        return Err("Kurve hat keine Spannen".to_string());
    }
    let mut lagen: Vec<f64> = Vec::with_capacity(pfade.len());
    let mut bogen = 0.0_f64;
    lagen.push(0.0);
    for w in pfade.windows(2) {
        bogen += chord(w[0], w[1]);
        lagen.push(bogen);
    }
    if !(bogen.is_finite() && bogen > 0.0) {
        return Err("Kurve hat keine Laenge".to_string());
    }
    let stück = (bogen / schritt).floor();
    if stück > MAX_SCHRITTE as f64 {
        return Err(format!(
            "Kurve braucht {} Schritte ueber der Kappe {MAX_SCHRITTE} — 'schritt' erhoehen",
            stück as u64
        ));
    }
    let stück = stück as usize;
    // Gesteckte Bogenlagen, aufsteigend: die Ecken der Beschreibung.
    let mut gesteckt: Vec<(f64, usize)> = gestecke
        .iter()
        .filter_map(|&i| lagen.get(i).map(|&w| (w, i)))
        .collect();
    gesteckt.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Zielboegen: gleichmaessiger Schritt, gesteckte Ecken, echtes Ende.
    let mut ziele: Vec<f64> = (0..=stück).map(|i| i as f64 * schritt).collect();
    ziele.extend(gesteckt.iter().map(|&(w, _)| w));
    ziele.push(bogen);
    ziele.sort_by(|a, b| a.total_cmp(b));
    ziele.dedup_by(|a, b| (*a - *b).abs() <= 1e-9);
    let mut punkte = Vec::with_capacity(ziele.len());
    let mut neue: Vec<f64> = Vec::with_capacity(ziele.len());
    let mut lauf = 0usize;
    let mut zeiger = 0usize;
    for &ziel in &ziele {
        while lauf + 2 < lagen.len() && lagen[lauf + 1] < ziel {
            lauf += 1;
        }
        while zeiger < gesteckt.len() && gesteckt[zeiger].0 < ziel {
            zeiger += 1;
        }
        let a = lagen[lauf];
        let b = lagen[lauf + 1];
        let s = if b > a { (ziel - a) / (b - a) } else { 0.0 };
        let punkt = if zeiger < gesteckt.len() && (gesteckt[zeiger].0 - ziel).abs() <= 1e-12 {
            pfade[gesteckt[zeiger].1]
        } else {
            punkt_misch(pfade[lauf], pfade[lauf + 1], s)
        };
        punkte.push(punkt);
        neue.push(ziel);
    }
    if punkte.len() < 2 {
        // Kuerzer als die Dedup-Toleranz: aus 0 und Ende bleibt ein
        // Punkt. Kein Pfad, keine Sohle, kein Band — ehrliche Absage,
        // ehe eine Geometrietuer mit einem einsamen Punkt rechnet.
        return Err("Kurve hat keine brauchbare Laenge".to_string());
    }
    Ok((punkte, neue, bogen))
}

/// Der Weg einer Kurve: feine Polyline, dann bogenlänglich neu gesetzt
/// — die authorten Ecken bleiben gesteckt.
fn kurve_pfad(k: &Kurve, schritt: f64) -> Result<Pfad, String> {
    let fein = abtasten(k);
    let mut gestecke: Vec<usize> = (0..k.stuetz.len() - 1).map(|i| i * ABTAST).collect();
    // Der letzte Stuetzpunkt ist der letzte Feinprobenindex.
    gestecke.push(fein.len() - 1);
    umsetzen(&fein, schritt, &gestecke)
}

/// Exakte Distanz eines Punktes zur Kurvenpolyline samt Bogenlage und
/// Fliessrichtung — der Kern des durchgehenden Carvens. Bei Gleichstand
/// gewinnt das frühere Segment, damit die Wahl nie von der Laufzeit
/// oder Vektorisierung abhaengt.
fn fund(pfade: &[(f64, f64)], lagen: &[f64], punkt: (f64, f64), umgekehrt: bool) -> Fund {
    let mut best = Fund {
        abstand: f64::MAX,
        bogen: 0.0,
        richtung: (1.0, 0.0),
        segment: 0,
    };
    if pfade.len() < 2 {
        return best;
    }
    for i in 0..pfade.len() - 1 {
        let a = pfade[i];
        let b = pfade[i + 1];
        let dx = b.0 - a.0;
        let dy = b.1 - a.1;
        let flaeche = dx * dx + dy * dy;
        let s = if flaeche > 0.0 {
            let rohe = ((punkt.0 - a.0) * dx + (punkt.1 - a.1) * dy) / flaeche;
            if rohe.is_finite() {
                rohe.clamp(0.0, 1.0)
            } else {
                0.0
            }
        } else {
            0.0
        };
        let qx = punkt.0 - (a.0 + dx * s);
        let qy = punkt.1 - (a.1 + dy * s);
        let abstand = (qx * qx + qy * qy).sqrt();
        if abstand < best.abstand {
            let betrag = flaeche.sqrt();
            let richtung = if betrag > 0.0 {
                let v = (dx / betrag, dy / betrag);
                if umgekehrt {
                    (-v.0, -v.1)
                } else {
                    v
                }
            } else {
                best.richtung
            };
            best = Fund {
                abstand,
                bogen: lagen[i] + s * (lagen[i + 1] - lagen[i]),
                richtung,
                segment: i,
            };
        }
    }
    best
}

/// Ätzprofil: `tiefe * (1 - u^2)^2` mit `u = abstand / halbe Breite`.
/// Bei u = 1 ist auch die Ableitung null — der Uferrand hat keinen
/// Knick, und außerhalb wirkt gar nichts mehr.
fn aetzend(abstand: f64, halbe_breite: f64, tiefe: f64) -> f64 {
    if halbe_breite <= 0.0 || abstand >= halbe_breite {
        return 0.0;
    }
    let u = abstand / halbe_breite;
    let r = 1.0 - u * u;
    tiefe * r * r
}

/// Kanonischer Kurventext: gequantelte Punkte plus Bogenlaenge.
/// Gleiche Beschreibung, gleiche Bytes — der Stempel haengt daran.
fn kurven_text(punkte: &[(f64, f64)], bogen: f64) -> String {
    let mut text = String::new();
    for p in punkte {
        text.push_str(&format!("{},{};", quant(p.0), quant(p.1)));
    }
    text.push_str(&format!("l{}", quant(bogen)));
    text
}

fn kurven_stempel(punkte: &[(f64, f64)], bogen: f64) -> String {
    hex16(fnv1a(&kurven_text(punkte, bogen)))
}

/// Der Kurven-Keim namespaceiert den eigenen Eintragstext — dieselbe
/// Doktrin wie bei Schichten, Graphen und Hand-Edits: wer die Kurve
/// editiert, wuerfelt nur ihre Stroeme, nie die Nachbarn.
fn kurve_keim(eintrag: &Value) -> String {
    hex16(fnv1a(&kanonisch(eintrag)))
}

// ── Validator: eine Tuer und ein Kernel, ein Prüfer ─────────────────

/// Prüft einen Kurventext und baut die Kurve. Tuer und Kernel rufen
/// denselben Prüfer — was die Tuer durchlaesst, rechnet der Kernel
/// exakt so, und umgekehrt.
fn eintrag_pruefen(name: &str, eintrag: &Value) -> Result<Kurve, String> {
    let karten = eintrag
        .as_object()
        .ok_or_else(|| format!("Gewaesser '{name}' muss ein Objekt sein"))?;
    let rohe = karten
        .get("punkte")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("Gewaesser '{name}' fehlt 'punkte' als Liste von [x,z]"))?;
    if rohe.len() < MIN_STUETZ || rohe.len() > MAX_STUETZ {
        return Err(format!(
            "Gewaesser '{name}' braucht {MIN_STUETZ}..={MAX_STUETZ} Stuetzpunkte (sind {})",
            rohe.len()
        ));
    }
    let masse = |wert: &Value, was: &str| -> Result<f64, String> {
        wert.as_f64()
            .filter(|v| v.is_finite() && v.abs() <= MAX_POS)
            .ok_or_else(|| {
                format!("Gewaesser '{name}': {was} muss eine endliche Zahl bis {MAX_POS} sein")
            })
    };
    let mut stuetz = Vec::with_capacity(rohe.len());
    for (i, stuck) in rohe.iter().enumerate() {
        let paar = stuck
            .as_array()
            .filter(|v| v.len() == 2)
            .ok_or_else(|| format!("Gewaesser '{name}': Stuetzpunkt {i} muss [x,z] sein"))?;
        let x = masse(&paar[0], &format!("Stuetzpunkt {i} x"))?;
        let z = masse(&paar[1], &format!("Stuetzpunkt {i} z"))?;
        if let Some(&(ax, az)) = stuetz.last() {
            let weit = chord((ax, az), (x, z));
            if !(weit.is_finite() && weit >= MIN_CHORD) {
                return Err(format!(
                    "Gewaesser '{name}': Stuetzpunkt {i} haengt am Vorgaenger (Abstand {weit} < {MIN_CHORD} m)"
                ));
            }
        }
        stuetz.push((x, z));
    }
    let breite = karten
        .get("breite")
        .ok_or_else(|| format!("Gewaesser '{name}' fehlt 'breite'"))
        .and_then(|v| masse(v, "'breite'"))?;
    if !(MIN_BREITE..=MAX_BREITE).contains(&breite) {
        return Err(format!(
            "Gewaesser '{name}': 'breite' {breite} ausserhalb {MIN_BREITE}..={MAX_BREITE}"
        ));
    }
    let tiefe = karten
        .get("tiefe")
        .ok_or_else(|| format!("Gewaesser '{name}' fehlt 'tiefe'"))
        .and_then(|v| masse(v, "'tiefe'"))?;
    if !(0.0..=MAX_TIEFE).contains(&tiefe) {
        return Err(format!(
            "Gewaesser '{name}': 'tiefe' {tiefe} ausserhalb 0..={MAX_TIEFE}"
        ));
    }
    let fliessen = match karten.get("fliessen") {
        None | Some(Value::Null) => 1.0,
        Some(v) => {
            let w = masse(v, "'fliessen'")?;
            if !(0.0..=MAX_FLIESSEN).contains(&w) {
                return Err(format!(
                    "Gewaesser '{name}': 'fliessen' {w} ausserhalb 0..={MAX_FLIESSEN}"
                ));
            }
            w
        }
    };
    let spannung = match karten.get("spannung") {
        None | Some(Value::Null) => 0.0,
        Some(v) => {
            let w = masse(v, "'spannung'")?;
            if !(0.0..=1.0).contains(&w) {
                return Err(format!(
                    "Gewaesser '{name}': 'spannung' {w} ausserhalb 0..=1"
                ));
            }
            w
        }
    };
    let umgekehrt = match karten.get("richtung") {
        None | Some(Value::Null) => false,
        Some(v) => match v.as_str() {
            Some("abfliessend") => false,
            Some("umgekehrt") => true,
            _ => {
                return Err(format!(
                    "Gewaesser '{name}': 'richtung' muss 'abfliessend' oder 'umgekehrt' sein"
                ))
            }
        },
    };
    Ok(Kurve {
        name: name.to_string(),
        stuetz,
        breite,
        tiefe,
        fliessen,
        spannung,
        umgekehrt,
    })
}

/// Wurzelobjekt der Gewaesser — fehlend ist erlaubt (leere Liste),
/// krumm wird ehrlich abgesagt.
fn wurzel(dok: &Value) -> Result<Option<&serde_json::Map<String, Value>>, String> {
    let Some(wurzel) = dok.get(GEWASSER_SCHLUESSEL).filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    wurzel
        .as_object()
        .map(Some)
        .ok_or_else(|| format!("'{GEWASSER_SCHLUESSEL}' muss ein Objekt von Gewaessern sein"))
}

/// Liste aller Gewaessernamen (sortiert — Autorenreihenfolge decides nie).
pub fn gewaesser_namen(dok: &Value) -> Vec<String> {
    let mut namen: Vec<String> = wurzel(dok)
        .ok()
        .flatten()
        .map(|k| k.keys().cloned().collect())
        .unwrap_or_default();
    namen.sort();
    namen
}

/// Liest eine Kurve aus dem Dokument und prüft sie.
pub fn kurve_lesen(dok: &Value, name: &str) -> Result<Kurve, String> {
    let namen = name_pruefen(&json!(name), "kurve")?;
    let karten = wurzel(dok)?.ok_or_else(|| {
        format!("Dokument fuehrt keine Gewaesser (Schluessel {GEWASSER_SCHLUESSEL})")
    })?;
    if karten.len() > MAX_GEWAESSER {
        return Err(format!(
            "Dokument fuehrt {} Gewaesser ueber der Kappe {MAX_GEWAESSER}",
            karten.len()
        ));
    }
    let eintrag = karten.get(&namen).filter(|v| !v.is_null()).ok_or_else(|| {
        format!("Gewaesser '{namen}' fehlt im Dokument (Schluessel {GEWASSER_SCHLUESSEL})")
    })?;
    eintrag_pruefen(&namen, eintrag)
}

/// Vorgabe fuer den Resampling-Schritt: halbe Uferbreite, in die
/// erlaubten Grenzen gezwungen. Haengt nur an der Beschreibung, also
/// ist auch die Vorgabe deterministisch.
fn schritt_vorgabe(k: &Kurve) -> f64 {
    k.halbe_breite().clamp(SCHRITT_MIN, SCHRITT_MAX)
}

fn schritt_waehlen(k: &Kurve, gewuenscht: Option<f64>) -> Result<f64, String> {
    match gewuenscht {
        None => Ok(schritt_vorgabe(k)),
        Some(w) => {
            if !w.is_finite() || !(SCHRITT_MIN..=SCHRITT_MAX).contains(&w) {
                return Err(format!(
                    "'schritt' {w} ausserhalb {SCHRITT_MIN}..={SCHRITT_MAX}"
                ));
            }
            Ok(w)
        }
    }
}

// ── Meldungen (Tuer == Kernel) ───────────────────────────────────────

/// Autor-Wache: geschrieben wird nur in ein echtes Objekt. Sonst
/// baute die Index-Zuweisung aus Muell stillschweigend eine neue
/// Wurzel, und die eigene Meldung beschoenigte den kaputten Input.
fn wurzel_wache(dok: &Value) -> Result<(), String> {
    if !dok.is_object() {
        return Err("Dokument muss ein Objekt sein — Schichten sind seine Schluessel".to_string());
    }
    Ok(())
}

/// Meldestück: eine Kurve neu setzen und sofort melden. Die Tuer
/// speichert nichts — sie antwortet `dokument_neu`.
pub fn kurve_aendern(
    dok: &Value,
    name: &str,
    eintrag: &Value,
    schritt: Option<f64>,
    mit_punkte: bool,
) -> Result<Value, String> {
    let kurve = eintrag_pruefen(name, eintrag)?;
    wurzel_wache(dok)?;
    let karten = match dok.get(GEWASSER_SCHLUESSEL) {
        None | Some(Value::Null) => Vec::new(),
        Some(w) => {
            let objekt = w.as_object().ok_or_else(|| {
                format!("'{GEWASSER_SCHLUESSEL}' muss ein Objekt von Gewaessern sein")
            })?;
            objekt.keys().cloned().collect::<Vec<_>>()
        }
    };
    if !karten.contains(&kurve.name) && karten.len() + 1 > MAX_GEWAESSER {
        return Err(format!(
            "Gewaesser-Kappe {MAX_GEWAESSER} erreicht ({} gesetzt)",
            karten.len()
        ));
    }
    let mut neu = dok.clone();
    let name = kurve.name.clone();
    neu[GEWASSER_SCHLUESSEL][&name] = eintrag.clone();
    let mut meldung = kurve_melden(&neu, &name, schritt, mit_punkte)?;
    meldung["dokument_neu"] = json!(neu);
    Ok(meldung)
}

/// Ein Gewaesser aus dem Dokument entfernen — ehrlich, auch bei
/// fehlendem Namen (dann bleibt die Kopie unveraendert).
pub fn kurve_entfernen(dok: &Value, name: &str) -> Result<Value, String> {
    let namen = name_pruefen(&json!(name), "kurve")?;
    let mut neu = dok.clone();
    let mut entfernt = false;
    if let Some(karten) = neu
        .get_mut(GEWASSER_SCHLUESSEL)
        .and_then(|w| w.as_object_mut())
    {
        entfernt = karten.remove(&namen).is_some();
        if karten.is_empty() {
            if let Some(wurzel) = neu.as_object_mut() {
                wurzel.remove(GEWASSER_SCHLUESSEL);
            }
        }
    }
    Ok(json!({
        "kurve": namen,
        "entfernt": entfernt,
        "gewaesser": gewaesser_namen(&neu),
        "dokument_neu": neu,
        "regel": "Entfernen nimmt den Kurventext aus der Kopie — die uebrigen Gewaesser und alle Schicht-Keime bleiben, wie sie waren.",
    }))
}

/// Meldet eine Kurve: Resampling, Laenge, Stempel, Keim und — auf
/// Wunsch — die gequantelten Punkte. Das Wiederholungsbein faehrt
/// dieselbe Rechnung ein zweites Mal.
pub fn kurve_melden(
    dok: &Value,
    name: &str,
    schritt: Option<f64>,
    mit_punkte: bool,
) -> Result<Value, String> {
    let k = kurve_lesen(dok, name)?;
    let schritt = schritt_waehlen(&k, schritt)?;
    let (punkte, _, bogen) = kurve_pfad(&k, schritt)?;
    let zweiter = kurve_pfad(&k, schritt)?;
    let stempel = kurven_stempel(&punkte, bogen);
    let wiederholung_gleich =
        stempel == kurven_stempel(&zweiter.0, zweiter.2) && zweiter.0.len() == punkte.len();
    let eintrag = wurzel(dok)?.and_then(|karten| karten.get(&k.name).cloned());
    let gemeldet = punkte.len().min(MAX_GEMELDET);
    let mut meldung = json!({
        "kurve": k.name,
        "stuetzpunkte": k.stuetz.len(),
        "proben": punkte.len(),
        "schritt_quant": quant(schritt),
        "laenge_quant": quant(bogen),
        "halbe_breite_quant": quant(k.halbe_breite()),
        "breite": k.breite,
        "tiefe": k.tiefe,
        "fliessen": k.fliessen,
        "spannung": k.spannung,
        "richtung": if k.umgekehrt { "umgekehrt" } else { "abfliessend" },
        "keim": eintrag.as_ref().map(kurve_keim).unwrap_or_default(),
        "stempel": stempel,
        "wiederholung_gleich": wiederholung_gleich,
        "gemeldete_punkte": gemeldet,
        "vollstaendig": punkte.len() <= MAX_GEMELDET,
        "regel": "Beschreibung zuerst: die Kurve wandert als Text, Keim und Stempel folgen ihr. Punkte sind auf Viertelmillimeter gequantelt, das Resampling haengt nur an der Bogenlaenge.",
    });
    if mit_punkte {
        meldung["punkte"] = json!(punkte
            .iter()
            .take(MAX_GEMELDET)
            .map(|p| json!([quant(p.0), quant(p.1)]))
            .collect::<Vec<_>>());
    }
    Ok(meldung)
}

/// Was die Rinne an einem Punkt anrichtet — die Carve-Primitive.
pub fn tiefe_melden(
    dok: &Value,
    name: &str,
    position: (f64, f64),
    schritt: Option<f64>,
) -> Result<Value, String> {
    let k = kurve_lesen(dok, name)?;
    if !position.0.is_finite()
        || !position.1.is_finite()
        || position.0.abs() > MAX_POS
        || position.1.abs() > MAX_POS
    {
        return Err(format!(
            "'position' muss ein endliches [x,z] bis {MAX_POS} sein"
        ));
    }
    let schritt = schritt_waehlen(&k, schritt)?;
    let (punkte, lagen, bogen) = kurve_pfad(&k, schritt)?;
    let fund = fund(&punkte, &lagen, position, k.umgekehrt);
    let aetzt = aetzend(fund.abstand, k.halbe_breite(), k.tiefe);
    Ok(json!({
        "kurve": k.name,
        "position": [quant(position.0), quant(position.1)],
        "abstand_quant": quant(fund.abstand),
        "aetzend_quant": quant(aetzt),
        "sohle_quant": -quant(aetzt),
        "nass": fund.abstand < k.halbe_breite(),
        "richtung": [quant(fund.richtung.0), quant(fund.richtung.1)],
        "bogen_quant": quant(fund.bogen),
        "laenge_quant": quant(bogen),
        "segment": fund.segment,
        "stempel": kurven_stempel(&punkte, bogen),
        "regel": "Aetzprofil tiefe*(1-u^2)^2 ueber der EXAKTEN Distanz zur Kurvenpolyline — wer um die Biegung fliesst, traegt Boeschung mit, keine 90-Grad-Treppe.",
    }))
}

/// Zell-Index: welche Clipmap-Kapitel das Gewaesser streift. Der Index
/// ist ein ehrlicher Obersatz (Zelle drin, wenn ihre Mitte nass sein
/// kann), nie ein Untersatz — Streaming darf kein Wasser verfehlen.
pub fn zellen_index(
    dok: &Value,
    name: &str,
    kante: f64,
    schritt: Option<f64>,
) -> Result<Value, String> {
    if !kante.is_finite() || !(MIN_KANTE..=MAX_KANTE).contains(&kante) {
        return Err(format!(
            "Zellkante {kante} ausserhalb {MIN_KANTE}..={MAX_KANTE}"
        ));
    }
    let k = kurve_lesen(dok, name)?;
    let schritt = schritt_waehlen(&k, schritt)?;
    let (punkte, lagen, bogen) = kurve_pfad(&k, schritt)?;
    let halb = k.halbe_breite();
    let spuren = (halb / kante).ceil() as i64;
    // Kappe VOR der Arbeit: Schaetzung ueber den Rand des Pfades.
    let mut min_x = f64::MAX;
    let mut max_x = f64::MIN;
    let mut min_z = f64::MAX;
    let mut max_z = f64::MIN;
    for p in &punkte {
        min_x = min_x.min(p.0);
        max_x = max_x.max(p.0);
        min_z = min_z.min(p.1);
        max_z = max_z.max(p.1);
    }
    let seite_x = ((max_x - min_x) / kante).floor() as i64 + 1 + 2 * spuren;
    let seite_z = ((max_z - min_z) / kante).floor() as i64 + 1 + 2 * spuren;
    if seite_x.max(1) as u64 * seite_z.max(1) as u64 > MAX_ZELLEN as u64 {
        return Err(format!(
            "Index-Fenster {} x {} Zellen uebersteigt die Kappe {MAX_ZELLEN} — 'kante' erhoehen",
            seite_x.max(1),
            seite_z.max(1)
        ));
    }
    let index = zellen_build(&punkte, &lagen, &k, kante);
    let zweiter = kurve_pfad(&k, schritt)?;
    let wiederholung_gleich = index == zellen_build(&zweiter.0, &zweiter.1, &k, kante);
    let mut nass = 0usize;
    let mut liste: Vec<Value> = Vec::with_capacity(index.len());
    for (cx, cz, abstand) in &index {
        if *abstand < halb {
            nass += 1;
        }
        liste.push(json!([cx, cz, quant(*abstand)]));
    }
    Ok(json!({
        "kurve": k.name,
        "kante": kante,
        "spuren": spuren,
        "zellen": liste,
        "anzahl": index.len(),
        "anzahl_nass": nass,
        "rand": [[quant(min_x), quant(min_z)], [quant(max_x), quant(max_z)]],
        "laenge_quant": quant(bogen),
        "stempel": kurven_stempel(&punkte, bogen),
        "wiederholung_gleich": wiederholung_gleich,
        "regel": "Der Raster ist nur der Streaming-Index: konservativer Obersatz der nassen Zellen (eine zu viel ist erlaubt, eine zu wenig nicht), je Zelle die exakte Distanz ihrer Mitte.",
    }))
}

/// Hilfsweg: Zellenmenge (Obersatz) samt exakter Mitten-Distanz, in
/// fest sortierter Reihenfolge — das Wiederholungsbein faehrt ihn
/// ein zweites Mal und vergleicht Punkt fuer Punkt.
fn zellen_build(
    punkte: &[(f64, f64)],
    lagen: &[f64],
    k: &Kurve,
    kante: f64,
) -> Vec<(i64, i64, f64)> {
    let spuren = (k.halbe_breite() / kante).ceil() as i64;
    let mut zellen = std::collections::BTreeSet::new();
    for p in punkte {
        let cx = (p.0 / kante).floor() as i64;
        let cz = (p.1 / kante).floor() as i64;
        for dz in -spuren..=spuren {
            for dx in -spuren..=spuren {
                zellen.insert((cx + dx, cz + dz));
            }
        }
    }
    zellen
        .into_iter()
        .map(|(cx, cz)| {
            let mitte = ((cx as f64 + 0.5) * kante, (cz as f64 + 0.5) * kante);
            (cx, cz, fund(punkte, lagen, mitte, k.umgekehrt).abstand)
        })
        .collect()
}

// ── Kasten 2: Bandgeometrie und Carven ──────────────────────────────

/// Tangente je Pfadpunkt: Vorwaertsdifferenz, am letzten Punkt
/// rueckwaerts. Ein entarteter Rest (Laenge null) erbt die letzte
/// brauchbare Richtung — das Resampling liefert sie nur in der
/// theoretischen Ausnahme.
fn tangenten(pfade: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let n = pfade.len();
    let mut tg: Vec<(f64, f64)> = Vec::with_capacity(n);
    for i in 0..n {
        let a = if i + 1 < n { pfade[i] } else { pfade[i - 1] };
        let b = if i + 1 < n {
            pfade[i + 1]
        } else {
            pfade[i - 1]
        };
        let dx = b.0 - a.0;
        let dz = b.1 - a.1;
        let len = (dx * dx + dz * dz).sqrt();
        if len > 0.0 {
            tg.push((dx / len, dz / len));
        } else {
            tg.push(*tg.last().unwrap_or(&(1.0, 0.0)));
        }
    }
    tg
}

/// Die Folge in Fliessrichtung: bei 'umgekehrt' laeuft sie von der
/// anderen Endseite an, u = 0 liegt an der Quelle des Stroms.
fn fliess_folge(
    punkte: &[(f64, f64)],
    lagen: &[f64],
    bogen: f64,
    umgekehrt: bool,
) -> (Vec<(f64, f64)>, Vec<f64>) {
    if umgekehrt {
        (
            punkte.iter().rev().copied().collect(),
            lagen.iter().rev().map(|&w| bogen - w).collect(),
        )
    } else {
        (punkte.to_vec(), lagen.to_vec())
    }
}

/// Zwei Schienen: links und rechts als Punktfolgen.
type Schienen = (Vec<(f64, f64)>, Vec<(f64, f64)>);

/// Schienen links und rechts der Mittellinie in halber Uferbreite;
/// 'links' ist die Tangente um 90 Grad gegen den Uhrzeigersinn
/// gedreht, also der Blickrichtung den Strom hinunter folgend.
fn schienen(pfade: &[(f64, f64)], halb: f64) -> Schienen {
    let tg = tangenten(pfade);
    let links = pfade
        .iter()
        .zip(&tg)
        .map(|(p, t)| (p.0 - t.1 * halb, p.1 + t.0 * halb))
        .collect();
    let rechts = pfade
        .iter()
        .zip(&tg)
        .map(|(p, t)| (p.0 + t.1 * halb, p.1 - t.0 * halb))
        .collect();
    (links, rechts)
}

/// Stempel des Bandes: ueber den gequantelten Schienenpunkten und der
/// Bogenlaenge — nicht ueber der Mittellinie. Gleiches Band, gleicher
/// Stempel; eine andere Schienenlage ist ein anderes Band.
fn band_stempel(links: &[(f64, f64)], rechts: &[(f64, f64)], bogen: f64) -> String {
    let mut text = format!("{}", quant(bogen));
    for (l, r) in links.iter().zip(rechts) {
        text.push(';');
        text.push_str(&format!(
            "{}:{}:{}:{}",
            quant(l.0),
            quant(l.1),
            quant(r.0),
            quant(r.1)
        ));
    }
    hex16(fnv1a(&text))
}

/// Das Wasserband: zwei Schienen in Uferbreite um die Mittellinie,
/// UV in Fliessrichtung. Derselbe Pfad, aus dem `wasser.tief` die
/// Sohle holt — hier als Geometrie gemeldet, die das spaetere
/// Rendering nur noch vernetzen muss.
pub fn band_melden(
    dok: &Value,
    name: &str,
    schritt: Option<f64>,
    mit_scheitel: bool,
) -> Result<Value, String> {
    let k = kurve_lesen(dok, name)?;
    let schritt = schritt_waehlen(&k, schritt)?;
    let (punkte, lagen, bogen) = kurve_pfad(&k, schritt)?;
    let (reih, ufer_u) = fliess_folge(&punkte, &lagen, bogen, k.umgekehrt);
    let halb = k.halbe_breite();
    let (links, rechts) = schienen(&reih, halb);
    let zweiter = kurve_pfad(&k, schritt)?;
    let (zr, _) = fliess_folge(&zweiter.0, &zweiter.1, zweiter.2, k.umgekehrt);
    let (zl, zr_s) = schienen(&zr, halb);
    let stempel = band_stempel(&links, &rechts, bogen);
    let wiederholung_gleich =
        stempel == band_stempel(&zl, &zr_s, zweiter.2) && zr.len() == reih.len();
    let paare = reih.len();
    let gemeldet = paare.min(MAX_GEMELDET);
    let mut meldung = json!({
        "kurve": k.name,
        "proben": paare,
        "scheitel": 2 * paare,
        "dreiecke": 2 * paare.saturating_sub(1),
        "schritt_quant": quant(schritt),
        "laenge_quant": quant(bogen),
        "breite_quant": quant(k.breite),
        "halbe_breite_quant": quant(halb),
        "richtung": if k.umgekehrt { "umgekehrt" } else { "abfliessend" },
        "uv": "u = Bogenlage in Fliessrichtung (Meter, gequantelt), v = 0 links / 1 rechts",
        "stempel": stempel,
        "wiederholung_gleich": wiederholung_gleich,
        "gemeldete_scheitel": 2 * gemeldet,
        "vollstaendig": paare <= MAX_GEMELDET,
        "regel": "Band aus derselben Kurve wie Rinne und Index: Schienen bei exakt halber Uferbreite, u wachst mit der Fliessrichtung — dasselbe Mass, aus dem wasser.tief die Sohle holt.",
    });
    if mit_scheitel {
        let mut scheitel: Vec<Value> = Vec::with_capacity(2 * gemeldet);
        for i in 0..gemeldet {
            scheitel.push(json!([
                quant(links[i].0),
                quant(links[i].1),
                quant(ufer_u[i]),
                0
            ]));
            scheitel.push(json!([
                quant(rechts[i].0),
                quant(rechts[i].1),
                quant(ufer_u[i]),
                1
            ]));
        }
        meldung["scheitel_punkte"] = json!(scheitel);
    }
    Ok(meldung)
}

/// Der Carve-Plan: welche Stuetzpunkte des Reliefs wie tief
/// eingesenkt werden. Indizes sind zeilenmajor (erst x, dann z) —
/// dieselbe Ordnung, die TerrainDoc pflegt.
pub struct CarvePlan {
    pub stellen: Vec<(usize, f64)>,
    pub sohle: f64,
    pub schritt: f64,
    pub stempel: String,
    pub laenge: f64,
}

/// Planen ohne zu schreiben: exakte Distanz je Stuetzpunkt im
/// nassen Fenster, Aetzprofil wie in `wasser.tief`. Die
/// Arbeitskappe sitzt VOR der ersten Wurzel.
pub fn carve_plan(
    dok: &Value,
    name: &str,
    gelaende: &TerrainDoc,
    schritt: Option<f64>,
) -> Result<CarvePlan, String> {
    if gelaende.seiten == 0
        || !(gelaende.masche.is_finite() && gelaende.masche > 0.0)
        || gelaende.stoetzpunkte.len() != (gelaende.seiten * gelaende.seiten) as usize
    {
        return Err("kein Relief — erst terrain.new oder terrain.demo".to_string());
    }
    let k = kurve_lesen(dok, name)?;
    let schritt = schritt_waehlen(&k, schritt)?;
    let (punkte, lagen, bogen) = kurve_pfad(&k, schritt)?;
    let halb = k.halbe_breite();
    let mut min_x = f64::MAX;
    let mut max_x = f64::MIN;
    let mut min_z = f64::MAX;
    let mut max_z = f64::MIN;
    for p in &punkte {
        min_x = min_x.min(p.0);
        max_x = max_x.max(p.0);
        min_z = min_z.min(p.1);
        max_z = max_z.max(p.1);
    }
    let masche = gelaende.masche as f64;
    let seiten = gelaende.seiten as i64;
    // Das Fenster reicht bis zum nassen Rand: Pfad-Rand plus halbe
    // Breite, eine Masche Sicherung gegen Rundung an der Kante.
    let sicherung = halb + masche;
    let ix0 = ((min_x - sicherung) / masche).floor().max(0.0) as i64;
    let ix1 = ((max_x + sicherung) / masche)
        .ceil()
        .min(seiten as f64 - 1.0) as i64;
    let iz0 = ((min_z - sicherung) / masche).floor().max(0.0) as i64;
    let iz1 = ((max_z + sicherung) / masche)
        .ceil()
        .min(seiten as f64 - 1.0) as i64;
    if ix0 > ix1 || iz0 > iz1 {
        // Das Gewaesser liegt weit ausserhalb des Reliefs: ehrliche
        // leere Arbeit, keine Wurzel.
        return Ok(CarvePlan {
            stellen: Vec::new(),
            sohle: 0.0,
            schritt,
            stempel: kurven_stempel(&punkte, bogen),
            laenge: bogen,
        });
    }
    let flaeche = (ix1 - ix0 + 1) as u64 * (iz1 - iz0 + 1) as u64;
    if flaeche.saturating_mul(punkte.len() as u64) > MAX_CARBEIT {
        return Err(format!(
            "Carve-Arbeit {} Wurzeln uebersteigt die Kappe {MAX_CARBEIT} — 'schritt' erhoehen",
            flaeche * punkte.len() as u64
        ));
    }
    let mut stellen: Vec<(usize, f64)> = Vec::new();
    let mut sohle = 0.0_f64;
    for iz in iz0..=iz1 {
        for ix in ix0..=ix1 {
            // Weltlage des Stuetzpunkts — dieselbe Adresse, die
            // terrain.height nimmt (Index mal Masche).
            let punkt = (
                (ix as f32 * gelaende.masche) as f64,
                (iz as f32 * gelaende.masche) as f64,
            );
            let abstand = fund(&punkte, &lagen, punkt, k.umgekehrt).abstand;
            let tief = aetzend(abstand, halb, k.tiefe);
            if tief > 0.0 {
                stellen.push(((iz * seiten + ix) as usize, tief));
                if tief > sohle {
                    sohle = tief;
                }
            }
        }
    }
    Ok(CarvePlan {
        stellen,
        sohle,
        schritt,
        stempel: kurven_stempel(&punkte, bogen),
        laenge: bogen,
    })
}

/// Plan in die Tabelle schreiben. f64-Tiefe, f32-Tabelle — wie der
/// Pinsel: die Rundung ist IEEE und damit auf jeder Maschine gleich.
fn carve_anwenden(doc: &mut TerrainDoc, plan: &CarvePlan) {
    for (i, tief) in &plan.stellen {
        doc.stoetzpunkte[*i] -= *tief as f32;
    }
}

fn lock_relief(d: &SharedTerrainDoc) -> Result<MutexGuard<'_, TerrainDoc>, String> {
    d.lock().map_err(|_| "Terrain-Sperre vergiftet".to_string())
}

/// Historien-Befehl der Rinne: Vorher- und Nachbau der Tabelle,
/// anwenden und rueckgaengig wie im Terrain-Panel.
pub struct CarveBefehl {
    doc: SharedTerrainDoc,
    vorher: Box<TerrainDoc>,
    nachher: Box<TerrainDoc>,
    beschreibung: String,
}

impl Command<EditorState> for CarveBefehl {
    fn apply(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_relief(&self.doc)? = (*self.nachher).clone();
        Ok(())
    }
    fn undo(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_relief(&self.doc)? = (*self.vorher).clone();
        Ok(())
    }
    fn description(&self) -> &str {
        &self.beschreibung
    }
}

/// Carven durch die Tuer: planen, Nachbau in die Historie, melden.
/// Ein trockener Plan (kein Punkt nass) schreibt keine Historie —
/// es gibt nichts Rueckgaengig zu machen.
pub fn carve_aendern(
    dok: &Value,
    name: &str,
    terrain: &SharedTerrainDoc,
    state: &SharedEditorState,
    undo: &SharedCommandStack<EditorState>,
    schritt: Option<f64>,
) -> Result<Value, String> {
    let vorher = lock_relief(terrain)?.clone();
    let plan = carve_plan(dok, name, &vorher, schritt)?;
    let meldung = |nachher: &TerrainDoc, geaendert: bool| -> Result<Value, String> {
        let (min, max, mittel) = nachher.statistiken();
        Ok(json!({
            "kurve": name,
            "beruehrte_punkte": plan.stellen.len(),
            "sohle_quant": quant(plan.sohle),
            "schritt_quant": quant(plan.schritt),
            "laenge_quant": quant(plan.laenge),
            "stempel": plan.stempel,
            "geaendert": geaendert,
            "min": min,
            "max": max,
            "mittel": mittel,
            "relief_stempel": hex16(crate::terrain::dokumente_stempel(nachher)),
            "hinweis": "Carven graebt wie der Pinsel: wer zweimal carvt, graebt tiefer — editor.undo gleicht wieder aus.",
        }))
    };
    if plan.stellen.is_empty() {
        return meldung(&vorher, false);
    }
    let mut nachher = vorher.clone();
    carve_anwenden(&mut nachher, &plan);
    {
        let mut kette = undo
            .lock()
            .map_err(|_| "Historien-Sperre vergiftet".to_string())?;
        let mut zustand = crate::lock(state)?;
        kette.execute(
            Box::new(CarveBefehl {
                doc: terrain.clone(),
                vorher: Box::new(vorher),
                nachher: Box::new(nachher.clone()),
                beschreibung: format!("Gewaesser '{name}' carven"),
            }),
            &mut zustand,
        )?;
    }
    meldung(&nachher, true)
}

// ── Die Krater-Tür: Sprengung carvt durch dieselbe Schnitz-Maschine ──

/// Kanonischer Kratertext: Ort, Radius, Tiefe — gequantelt. Gleiche
/// Beschreibung, gleiche Bytes; der Stempel hängt daran.
fn krater_text(x: f64, z: f64, radius: f64, tiefe: f64) -> String {
    format!(
        "x{};z{};r{};t{}",
        quant(x),
        quant(z),
        quant(radius),
        quant(tiefe)
    )
}

/// Der Krater-Plan: ein Knall im Gelände — dieselbe Aetzprofil-Tür
/// wie die Rinne, nur über die Entfernung zum Einschlag statt zur
/// Kurve. `radius` ist die volle Wurfweite, `tiefe` die Mitte.
pub fn krater_plan(
    gelaende: &TerrainDoc,
    x: f64,
    z: f64,
    radius: f64,
    tiefe: f64,
) -> Result<CarvePlan, String> {
    if gelaende.seiten == 0
        || !(gelaende.masche.is_finite() && gelaende.masche > 0.0)
        || gelaende.stoetzpunkte.len() != (gelaende.seiten * gelaende.seiten) as usize
    {
        return Err("kein Relief — erst terrain.new oder terrain.demo".to_string());
    }
    if !x.is_finite()
        || !z.is_finite()
        || !radius.is_finite()
        || radius <= 0.0
        || !tiefe.is_finite()
        || tiefe <= 0.0
    {
        return Err("Krater braucht endliche 'x', 'z', 'radius' > 0 und 'tiefe' > 0".to_string());
    }
    let masche = gelaende.masche as f64;
    let seiten = gelaende.seiten as i64;
    let sicherung = radius + masche;
    let ix0 = ((x - sicherung) / masche).floor().max(0.0) as i64;
    let ix1 = ((x + sicherung) / masche).ceil().min(seiten as f64 - 1.0) as i64;
    let iz0 = ((z - sicherung) / masche).floor().max(0.0) as i64;
    let iz1 = ((z + sicherung) / masche).ceil().min(seiten as f64 - 1.0) as i64;
    if ix0 > ix1 || iz0 > iz1 {
        // Der Knall liegt weit ausserhalb des Reliefs: ehrliche
        // leere Arbeit, keine Wurzel.
        return Ok(CarvePlan {
            stellen: Vec::new(),
            sohle: 0.0,
            schritt: 0.0,
            stempel: hex16(fnv1a(&krater_text(x, z, radius, tiefe))),
            laenge: radius,
        });
    }
    let flaeche = (ix1 - ix0 + 1) as u64 * (iz1 - iz0 + 1) as u64;
    if flaeche > MAX_CARBEIT {
        return Err(format!(
            "Krater-Arbeit {flaeche} Wurzeln uebersteigt die Kappe {MAX_CARBEIT} — 'radius' verkleinern"
        ));
    }
    let mut stellen: Vec<(usize, f64)> = Vec::new();
    let mut sohle = 0.0_f64;
    for iz in iz0..=iz1 {
        for ix in ix0..=ix1 {
            // Weltlage — dieselbe Adresse wie beim Fluss-Carve.
            let px = (ix as f32 * gelaende.masche) as f64;
            let pz = (iz as f32 * gelaende.masche) as f64;
            let dx = px - x;
            let dz = pz - z;
            let abstand = (dx * dx + dz * dz).sqrt();
            let tief = aetzend(abstand, radius, tiefe);
            if tief > 0.0 {
                stellen.push(((iz * seiten + ix) as usize, tief));
                if tief > sohle {
                    sohle = tief;
                }
            }
        }
    }
    Ok(CarvePlan {
        stellen,
        sohle,
        schritt: 0.0,
        stempel: hex16(fnv1a(&krater_text(x, z, radius, tiefe))),
        laenge: radius,
    })
}

/// Kraten durch die Tür: planen, Nachbau in die Historie, melden —
/// dieselbe Schnitz-Maschine wie `carve_aendern`, inklusive des
/// trockenen Plans ohne Historie.
pub fn krater_aendern(
    x: f64,
    z: f64,
    radius: f64,
    tiefe: f64,
    terrain: &SharedTerrainDoc,
    state: &SharedEditorState,
    undo: &SharedCommandStack<EditorState>,
) -> Result<Value, String> {
    let vorher = lock_relief(terrain)?.clone();
    let plan = krater_plan(&vorher, x, z, radius, tiefe)?;
    let meldung = |nachher: &TerrainDoc, geaendert: bool| -> Result<Value, String> {
        let (min, max, mittel) = nachher.statistiken();
        Ok(json!({
            "krater": krater_text(x, z, radius, tiefe),
            "beruehrte_punkte": plan.stellen.len(),
            "sohle_quant": quant(plan.sohle),
            "stempel": plan.stempel,
            "geaendert": geaendert,
            "min": min,
            "max": max,
            "mittel": mittel,
            "relief_stempel": hex16(crate::terrain::dokumente_stempel(nachher)),
            "hinweis": "Sprengung graebt durch dieselbe Schnitz-Tuer wie die Fuesse: wer zweimal sprengt, graebt tiefer — editor.undo gleicht wieder aus.",
        }))
    };
    if plan.stellen.is_empty() {
        return meldung(&vorher, false);
    }
    let mut nachher = vorher.clone();
    carve_anwenden(&mut nachher, &plan);
    {
        let mut kette = undo
            .lock()
            .map_err(|_| "Historien-Sperre vergiftet".to_string())?;
        let mut zustand = crate::lock(state)?;
        kette.execute(
            Box::new(CarveBefehl {
                doc: terrain.clone(),
                vorher: Box::new(vorher),
                nachher: Box::new(nachher.clone()),
                beschreibung: format!("Krater bei ({},{}) sprengen", quant(x), quant(z)),
            }),
            &mut zustand,
        )?;
    }
    meldung(&nachher, true)
}

// ── Kasten 3: Gewaesser-Abzug der Streuung ──────────────────────────

/// Eine Kurve im Abzug: ihr Pfad mit Schutz-Zaun. Der bbox-Test
/// erspart die volle Distanzrechnung fuer entfernte Chipts.
struct AbzugKurve {
    punkte: Vec<(f64, f64)>,
    lagen: Vec<f64>,
    halb: f64,
    min_x: f64,
    max_x: f64,
    min_z: f64,
    max_z: f64,
}

/// Der Abzugsplan: alle Gewaesser des Dokuments, ein Mal gelesen.
/// Ein Dokument ohne Gewaesser baut keinen Plan — die Punktliste geht
/// dann zeichengleich durch, alle Goldstempel ruhen.
pub struct Abzug {
    kurven: Vec<AbzugKurve>,
    proben: u64,
}

impl Abzug {
    /// Proben ueber alle Kurven — fuer die Kostenrechnung mit der
    /// Chiptzahl (Kappe vor der ersten Wurzel).
    pub fn proben(&self) -> u64 {
        self.proben
    }

    pub fn kurven_anzahl(&self) -> usize {
        self.kurven.len()
    }

    /// Haelt der Abzug diesen Welt Punkt? true = ausserhalb jedes
    /// Flussbetts. Das Mass ist exakt das, mit dem die Rinne das
    /// Relief graebt: Distanz zur neu gesetzten Polyline, Grenze bei
    /// halber Uferbreite (strikt innen ist nass, Ränder bleiben
    /// trocken — Paritaet mit dem Aetzprofil, das an der Kante
    /// mit Ableitung null auslaeuft).
    pub fn haelt(&self, x: f64, z: f64) -> bool {
        for k in &self.kurven {
            if x < k.min_x - k.halb
                || x > k.max_x + k.halb
                || z < k.min_z - k.halb
                || z > k.max_z + k.halb
            {
                continue;
            }
            // Distanz ist richtungsunabhaengig — die Fliessrichtung
            // spielt fuer die Benetzung keine Rolle.
            if fund(&k.punkte, &k.lagen, (x, z), false).abstand < k.halb {
                return false;
            }
        }
        true
    }
}

/// Den Abzugsplan bauen — Formpruefung vor dem ersten Chipt: ein
/// krummer Gewaessereintrag wird hier schon abgesagt, wie in jeder
/// Wassertuer. Vorgabe-Schritt wie in `wasser.tief`: das Resampling
/// haengt nur an der Beschreibung.
pub fn abzug_bauen(dok: &Value) -> Result<Option<Abzug>, String> {
    let Some(_wurzel) = wurzel(dok)? else {
        return Ok(None);
    };
    let mut kurven: Vec<AbzugKurve> = Vec::new();
    let mut proben = 0u64;
    for name in gewaesser_namen(dok) {
        let k = kurve_lesen(dok, &name)?;
        let (punkte, lagen, _bogen) = kurve_pfad(&k, schritt_vorgabe(&k))?;
        let (mut min_x, mut max_x) = (f64::MAX, f64::MIN);
        let (mut min_z, mut max_z) = (f64::MAX, f64::MIN);
        for p in &punkte {
            min_x = min_x.min(p.0);
            max_x = max_x.max(p.0);
            min_z = min_z.min(p.1);
            max_z = max_z.max(p.1);
        }
        proben += punkte.len() as u64;
        kurven.push(AbzugKurve {
            punkte,
            lagen,
            halb: k.halbe_breite(),
            min_x,
            max_x,
            min_z,
            max_z,
        });
    }
    if kurven.is_empty() {
        return Ok(None);
    }
    Ok(Some(Abzug { kurven, proben }))
}

/// Arbeitskappe des Abzugs: Chipts mal Proben, vor der ersten
/// Distanzrechnung geprueft — die Absage nennt Grund und Rat.
pub fn abzug_zaehlen(abzug: &Abzug, chipts: usize) -> Result<(), String> {
    let arbeit = chipts as u64 * abzug.proben();
    if arbeit > MAX_ABZUG {
        return Err(format!(
            "Gewaesser-Abzug: {} Pruefungen uebersteigen die Kappe {MAX_ABZUG} — Dichte senken oder Gewaesserzahl verringern",
            arbeit
        ));
    }
    Ok(())
}

// ── Die Tueren ───────────────────────────────────────────────────────

/// Hängt die Gewässer-Werkzeuge an die Naht — reine Adressaten des
/// Dokuments, kein eigener Zustand.
pub fn register_wasser_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "wasser.kurve",
            "Eine Fluss-Mittellinie melden oder authorn: 'dokument', 'kurve' (Name), optional 'schritt' (Resampling in Meter, 0.25..=64 — Vorgabe: halbe Uferbreite), optional 'mit_punkte' und optional 'eintrag' ({'punkte': [[x,z],…], 'breite', 'tiefe', 'fliessen'?, 'spannung'?, 'richtung'?}) oder 'wirkung': 'entfernen' — Catmull-Rom ueber den Stuetzpunkten, bogenlaenglich neu gesetzt; meldet Laenge, Stempel, Keim und das Wiederholungsbein, die Tuer selbst speichert nichts ('dokument_neu')",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "kurve": { "typ": "string" },
                "schritt": { "typ": "number" },
                "mit_punkte": { "typ": "boolean" },
                "eintrag": {},
                "wirkung": { "typ": "string" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("kurve")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'kurve' fehlt")?;
            let schritt = args.get("schritt").and_then(|v| v.as_f64());
            let mit_punkte = args
                .get("mit_punkte")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(wirkung) = args.get("wirkung").and_then(|v| v.as_str()) {
                if wirkung != "entfernen" {
                    return Err(format!("'wirkung' muss 'entfernen' sein (ist '{wirkung}')"));
                }
                return kurve_entfernen(dok, name);
            }
            if let Some(eintrag) = args.get("eintrag").filter(|v| !v.is_null()) {
                return kurve_aendern(dok, name, eintrag, schritt, mit_punkte);
            }
            kurve_melden(dok, name, schritt, mit_punkte)
        },
    );
    seam.register(
        ToolSpec::new(
            "wasser.tief",
            "Was die Rinne unter einem Punkt anrichtet: 'dokument', 'kurve', 'position' [x,z] (Weltmeter), optional 'schritt' — meldet exakte Distanz zur Kurvenpolyline, Aetzentiefe, Sohlenhoehe relativ, nass, Fliessrichtung (Tangente, bei 'richtung': 'umgekehrt' gegen die Bogenlage) und Bogenlage; durchgehende Distanz, keine Rasternaeherung",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "kurve": { "typ": "string" },
                "position": {},
                "schritt": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("kurve")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'kurve' fehlt")?;
            let paar = args
                .get("position")
                .and_then(|v| v.as_array())
                .filter(|v| v.len() == 2)
                .ok_or("'position' muss [x,z] sein")?;
            let x = paar[0]
                .as_f64()
                .ok_or("'position' braucht endliche Zahlen")?;
            let z = paar[1]
                .as_f64()
                .ok_or("'position' braucht endliche Zahlen")?;
            let schritt = args.get("schritt").and_then(|v| v.as_f64());
            tiefe_melden(dok, name, (x, z), schritt)
        },
    );
    seam.register(
        ToolSpec::new(
            "wasser.zellen",
            "Welche Clipmap-Kapitel ein Gewaesser streift: 'dokument', 'kurve', optional 'kante' (4..=512 m, Vorgabe 64) und 'schritt' — der Raster ist reiner Streaming-Index: konservativer Obersatz der nassen Zellen mit je der exakten Distanz ihrer Mitte, plus nasser Kern und Rand; wiederholung_gleich beweist: eine Beschreibung, ein Index",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "kurve": { "typ": "string" },
                "kante": { "typ": "number" },
                "schritt": { "typ": "number" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("kurve")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'kurve' fehlt")?;
            let kante = args.get("kante").and_then(|v| v.as_f64()).unwrap_or(64.0);
            let schritt = args.get("schritt").and_then(|v| v.as_f64());
            zellen_index(dok, name, kante, schritt)
        },
    );
    seam.register(
        ToolSpec::new(
            "wasser.band",
            "Das Wasserband als Geometrie: 'dokument', 'kurve', optional 'schritt' und 'mit_scheitel' — zwei Schienen in Uferbreite um die Mittellinie, UV u in Fliessrichtung (Bogenlage in Metern), v 0 links / 1 rechts; meldet Scheitel- und Dreieckszahlen, Laenge, Stempel und Wiederholungsbeweis — demselben Pfad entsprungen, aus dem wasser.tief die Sohle holt",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "kurve": { "typ": "string" },
                "schritt": { "typ": "number" },
                "mit_scheitel": { "typ": "boolean" }
            } }),
        ),
        |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("kurve")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'kurve' fehlt")?;
            let schritt = args.get("schritt").and_then(|v| v.as_f64());
            let mit_scheitel = args
                .get("mit_scheitel")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            band_melden(dok, name, schritt, mit_scheitel)
        },
    );
}

/// Die Zustandstueren: Carven schreibt durch die Historie ins Relief —
/// derselbe Weg, den der Pinsel des Terrain-Panels geht.
fn register_carve_tools(
    seam: &mut Seam,
    terrain: SharedTerrainDoc,
    state: SharedEditorState,
    undo: SharedCommandStack<EditorState>,
) {
    seam.register(
        ToolSpec::new(
            "wasser.carve",
            "Ein Gewaesser in das live Relief carven: 'dokument', 'kurve', optional 'schritt' — senkt jeden Stuetzpunkt im nassen Fenster um das Aetzprofil tiefe*(1-u^2)^2 ueber der EXAKTEN Kurvendistanz (wie wasser.tief), durch die Historie, undo-sicher; meldet beruehrte Punkte, tiefste Sohle, Statistik und Relief-Stempel. Wer zweimal carvt, graebt tiefer — wie der Pinsel",
            json!({ "typ": "object", "felder": {
                "dokument": {},
                "kurve": { "typ": "string" },
                "schritt": { "typ": "number" }
            } }),
        ),
        move |args| {
            let dok = args
                .get("dokument")
                .filter(|v| !v.is_null())
                .ok_or("Parameter 'dokument' fehlt")?;
            let name = args
                .get("kurve")
                .and_then(|v| v.as_str())
                .ok_or("Parameter 'kurve' fehlt")?;
            let schritt = args.get("schritt").and_then(|v| v.as_f64());
            carve_aendern(dok, name, &terrain, &state, &undo, schritt)
        },
    );
}

/// Die Sprengungs-Tür: der Krater gräbt sich durch dieselbe
/// Schnitz-Maschine ins Relief, die auch die Flüsse benutzen.
fn register_krater_tools(
    seam: &mut Seam,
    terrain: SharedTerrainDoc,
    state: SharedEditorState,
    undo: SharedCommandStack<EditorState>,
) {
    seam.register(
        ToolSpec::new(
            "sprengen.krater",
            "Eine Sprengung im Gelaende: 'x', 'z', 'radius', 'tiefe' — senkt jeden Stuetzpunkt in Wurfweite um das Aetzprofil tiefe*(1-u^2)^2 ueber der Entfernung zum Einschlag, durch dieselbe Schnitz-Maschine wie wasser.carve, durch die Historie, undo-sicher; meldet beruehrte Punkte, tiefste Sohle und Relief-Stempel. Wer zweimal sprengt, graebt tiefer",
            json!({ "typ": "object", "felder": {
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "radius": { "typ": "number" },
                "tiefe": { "typ": "number" }
            } }),
        ),
        move |args| {
            let reel = |f: &str| -> Result<f64, String> {
                args.get(f)
                    .and_then(|v| v.as_f64())
                    .ok_or(format!("Parameter '{f}' fehlt"))
            };
            krater_aendern(
                reel("x")?,
                reel("z")?,
                reel("radius")?,
                reel("tiefe")?,
                &terrain,
                &state,
                &undo,
            )
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcg::{chip, schicht_keim, schichten, welt_id};
    use crate::EditorContext;
    use std::sync::Arc;

    fn welt(name: &str) -> EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-wasser-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    /// Nackte Schichtwelt ohne jedes Gewaesser.
    fn see() -> Value {
        json!({
            "gelaende": { "okaven": 4, "hoehe": 12.0 },
            "streusaat": { "dichte": 0.004 },
        })
    }

    fn eintrag(breite: f64) -> Value {
        json!({
            "punkte": [[-200.0, -60.0], [-40.0, -60.0], [60.0, 20.0], [60.0, 240.0]],
            "breite": breite,
            "tiefe": 3.5,
            "fliessen": 1.25,
        })
    }

    /// Goldstempel des Bandes (Fixture kanal, Schritt 10): gemessen,
    /// nie erfunden.
    const GOLD_BAND: &str = "55696a713ea5e377";

    fn nordfluess() -> Value {
        json!({ "gewaesser": { "nordfluess": eintrag(24.0) } })
    }

    /// Rechtwinkliger Knick als pure Polylinie (spannung 1) — damit die
    /// Analytik exakt aufgeht.
    fn knick() -> Value {
        json!({
            "gewaesser": { "knick": {
                "punkte": [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0]],
                "breite": 24.0, "tiefe": 4.0, "spannung": 1.0,
            } }
        })
    }

    #[test]
    fn gerade_strecke_resampelt_gleichmaedig() {
        let dok = json!({ "gewaesser": { "kanal": {
            "punkte": [[0.0, 0.0], [0.0, 400.0]], "breite": 8.0, "tiefe": 2.0 } } });
        let ctx = welt("gerade");
        let meldung = ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": dok, "kurve": "kanal", "schritt": 10.0, "mit_punkte": true }),
            )
            .unwrap();
        assert_eq!(
            meldung["proben"],
            json!(41),
            "400 m durch 10 m = 41 Pfosten"
        );
        assert!(
            (meldung["laenge_quant"].as_i64().unwrap() - quant(400.0)).abs() <= 4,
            "Sehnenmass: {}",
            meldung["laenge_quant"]
        );
        let punkte = meldung["punkte"].as_array().unwrap();
        let soll = quant(10.0);
        for w in punkte.windows(2) {
            let schritt = (w[1][1].as_i64().unwrap() - w[0][1].as_i64().unwrap()).abs();
            assert!(
                (schritt - soll).abs() <= 2,
                "gleichmaessig nach Bogenlage: {schritt} vs {soll}"
            );
            assert_eq!(w[0][0], w[1][0], "gerade Strecke, kein Drift in x");
        }
        assert_eq!(meldung["wiederholung_gleich"], json!(true));
        // Fliessrichtung steht in Laufichtung, 5 m neben 8 m Breite ist Ufer.
        let tief = ctx
            .call(
                "wasser.tief",
                json!({ "dokument": dok, "kurve": "kanal", "position": [5.0, 200.0], "schritt": 10.0 }),
            )
            .unwrap();
        assert_eq!(tief["nass"], json!(false));
        assert_eq!(tief["richtung"], json!([0, quant(1.0)]));
        assert_eq!(tief["abstand_quant"], json!(quant(5.0)));
        assert_eq!(tief["aetzend_quant"], json!(0));
        // Umgekehrte Richtung kehrt die Tangente.
        let dok_um = json!({ "gewaesser": { "kanal": {
            "punkte": [[0.0, 0.0], [0.0, 400.0]], "breite": 8.0, "tiefe": 2.0, "richtung": "umgekehrt" } } });
        let zurueck = ctx
            .call(
                "wasser.tief",
                json!({ "dokument": dok_um, "kurve": "kanal", "position": [0.0, 200.0], "schritt": 10.0 }),
            )
            .unwrap();
        assert_eq!(zurueck["richtung"], json!([0, -quant(1.0)]));
        assert_eq!(zurueck["nass"], json!(true));
        assert_eq!(
            zurueck["aetzend_quant"],
            json!(quant(2.0)),
            "mittig die ganze Sohle"
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn biegung_carvt_rund_und_nicht_als_treppe() {
        let ctx = welt("biegung");
        let dok = knick();
        // 11 m oestlich und 11 m suedlich vom Eck sind 15,556 m Luftlinie.
        // Die Vereinigung zweier Achsenbanden (was ein Raster naehe) waere
        // bei 11 m beidesmal drin und wuerde hier ueberfluten: Treppe.
        let aussen = ctx
            .call(
                "wasser.tief",
                json!({ "dokument": dok, "kurve": "knick", "position": [111.0, -11.0] }),
            )
            .unwrap();
        assert_eq!(
            aussen["nass"],
            json!(false),
            "diagonal ums Eck bleibt trocken"
        );
        assert!(aussen["abstand_quant"].as_i64().unwrap() > quant(15.0));
        assert!(aussen["abstand_quant"].as_i64().unwrap() < quant(15.6));
        assert_eq!(aussen["aetzend_quant"], json!(0));
        // Wer closer am Eck hockt, wird nass — die Boeschung folgt der Diagonale.
        let innen = ctx
            .call(
                "wasser.tief",
                json!({ "dokument": dok, "kurve": "knick", "position": [108.0, -5.0] }),
            )
            .unwrap();
        assert_eq!(innen["nass"], json!(true));
        assert!(innen["aetzend_quant"].as_i64().unwrap() > 0);
        // Auf der Diagonalen faellt die Aetzentiefe monoton — keine Stufen.
        let mut tiefer = Vec::new();
        for mess in [2.0, 6.0, 10.0, 14.0] {
            let seit = mess / 2.0_f64.sqrt();
            let p = ctx
                .call(
                    "wasser.tief",
                    json!({ "dokument": dok, "kurve": "knick", "position": [100.0 + seit, -seit] }),
                )
                .unwrap();
            tiefer.push(p["aetzend_quant"].as_i64().unwrap());
        }
        for w in tiefer.windows(2) {
            assert!(w[0] >= w[1], "monoton fallend: {tiefer:?}");
        }
        assert!(tiefer[0] > 0, "direkt am Eck ist Sohle");
        assert_eq!(*tiefer.last().unwrap(), 0, "14 m diagonal sind ausserhalb");
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn aetzprofil_gleitet_ohne_knick_ins_ufer() {
        let halb = 12.0;
        let tiefe = 3.5;
        assert_eq!(
            quant(aetzend(0.0, halb, tiefe)),
            quant(tiefe),
            "mittig volle Sohle"
        );
        assert_eq!(aetzend(halb, halb, tiefe), 0.0);
        assert_eq!(aetzend(5000.0, halb, tiefe), 0.0);
        let mut letztes = f64::MAX;
        let mut d = 0.0;
        while d <= halb {
            let wert = aetzend(d, halb, tiefe);
            assert!(wert <= letztes + 1e-12, "monoton fallend bei {d} m");
            letztes = wert;
            d += 0.25;
        }
        // C1 am Ufer: die Haenge dort ist ein Zehntel der Haenge in der Mitte.
        let rand = (aetzend(11.9, halb, tiefe) - aetzend(12.0, halb, tiefe)).abs() / 0.1;
        let mitte = (aetzend(6.25, halb, tiefe) - aetzend(5.75, halb, tiefe)).abs() / 0.5;
        assert!(
            rand < mitte / 10.0,
            "Uferrand gleitet aus: rand {rand}, mitte {mitte}"
        );
    }

    #[test]
    fn gewaesser_ruht_unter_den_schichten() {
        let ohne = see();
        let mut mit = see();
        mit[GEWASSER_SCHLUESSEL]["nordfluess"] = eintrag(24.0);
        // Die Schichtliste ignoriert das Gewaesser: es ist Steuerdaten.
        assert_eq!(schichten(&ohne).unwrap(), schichten(&mit).unwrap());
        assert!(schichten(&mit)
            .unwrap()
            .iter()
            .all(|s| s != GEWASSER_SCHLUESSEL));
        // Layer-Keime ruhen bytegleich, die Welten-ID wandert (Inhaltsadresse).
        assert_eq!(
            schicht_keim(&ohne, "gelaende", 0).unwrap(),
            schicht_keim(&mit, "gelaende", 0).unwrap()
        );
        // Kapitel, die kein Gewaesser streift, bleiben punktgleich — der
        // Abzug (Kasten 3) wuerfelt nie um, er raeumt nur Betten leer.
        // Das Beweismeld "wasser_abzug" darf dazukommen, die Inhalte nicht.
        let ohne_chip = chip(&ohne, "streusaat", 0, 3, -2, 64.0).unwrap();
        let mit_chip = chip(&mit, "streusaat", 0, 3, -2, 64.0).unwrap();
        assert_eq!(
            ohne_chip["stempel"], mit_chip["stempel"],
            "ein Gewaesser wuerfelt keine Streusaat um"
        );
        assert_eq!(ohne_chip["punkte"], mit_chip["punkte"]);
        assert_eq!(mit_chip["wasser_abzug"]["verworfen"], json!(0));
        assert_ne!(welt_id(&ohne, 0).unwrap(), welt_id(&mit, 0).unwrap());
        // Und keine PCG-Tuer laesst sich das Gewaesser als Schicht andrehen.
        assert!(chip(&mit, GEWASSER_SCHLUESSEL, 0, 0, 0, 64.0).is_err());
        let ctx = welt("ruht");
        assert!(ctx
            .call(
                "pcg.ueber",
                json!({ "dokument": mit, "schicht": GEWASSER_SCHLUESSEL, "edite": [] })
            )
            .is_err());
        assert_eq!(gewaesser_namen(&mit), vec!["nordfluess".to_string()]);
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn kappen_und_kruemmel_sagen_ehrlich_ab() {
        let ctx = welt("kappen");
        let basis = see();
        let felde = [("breite", json!(0.0)), ("tiefe", json!(-1.0))];
        let mut kaputte: Vec<Value> = vec![
            json!({ "punkte": [[0.0, 0.0]], "breite": 4.0, "tiefe": 1.0 }),
            json!({ "punkte": [[0.0, 0.0], [0.0, 0.0]], "breite": 4.0, "tiefe": 1.0 }),
            json!({ "punkte": [[0.0, 0.0], [null, 1.0]], "breite": 4.0, "tiefe": 1.0 }),
            json!({ "punkte": [[0.0, 0.0], [1.0, 0.0]], "tiefe": 1.0 }),
            json!({ "punkte": [[0.0, 0.0], [1.0, 0.0]], "breite": 5000.0, "tiefe": 1.0 }),
            json!({ "punkte": [[0.0, 0.0], [1.0, 0.0]], "breite": 4.0, "fliessen": 65.0 }),
            json!({ "punkte": [[0.0, 0.0], [1.0, 0.0]], "breite": 4.0, "tiefe": 1.0, "spannung": 2.0 }),
            json!({ "punkte": [[0.0, 0.0], [1.0, 0.0]], "breite": 4.0, "tiefe": 1.0, "richtung": "sidwaerts" }),
        ];
        for (schluessel, wert) in felde {
            let mut stuck = eintrag(4.0);
            stuck[schluessel] = wert;
            kaputte.push(stuck);
        }
        for krumm in kaputte {
            assert!(
                ctx.call(
                    "wasser.kurve",
                    json!({ "dokument": basis, "kurve": "probek", "eintrag": krumm })
                )
                .is_err(),
                "die Tuer liesse Kram durch"
            );
        }
        // 256 Stuetzpunkte sind die Kappe.
        {
            let punkte: Vec<Value> = (0..=MAX_STUETZ)
                .map(|i| json!([i as f64, (i % 7) as f64 * 3.0]))
                .collect();
            assert!(ctx
                .call(
                    "wasser.kurve",
                    json!({ "dokument": basis, "kurve": "lange", "eintrag": { "punkte": punkte, "breite": 4.0, "tiefe": 1.0 } })
                )
                .is_err());
        }
        // Kurve ueber der Schritt-Kappe: Absage mit Rat.
        let weit = json!({ "gewaesser": { "strom": {
            "punkte": [[0.0, 0.0], [100000.0, 0.0]], "breite": 24.0, "tiefe": 2.0 } } });
        let klage = ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": weit, "kurve": "strom", "schritt": 0.25 }),
            )
            .unwrap_err();
        assert!(klage.contains("Kappe"), "Absage nennt den Grund: {klage}");
        // Gewaesser-Kappe: die 33. Kurve kommt nicht mehr hinein.
        let rand = {
            let mut d = see();
            for i in 0..MAX_GEWAESSER {
                d[GEWASSER_SCHLUESSEL][format!("bach{i}")] = json!({
                    "punkte": [[i as f64 * 10.0, 0.0], [i as f64 * 10.0 + 5.0, 8.0]],
                    "breite": 4.0, "tiefe": 1.0,
                });
            }
            d
        };
        assert!(ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": rand, "kurve": "neuner", "eintrag": { "punkte": [[0.0, 0.0], [9.0, 9.0]], "breite": 4.0, "tiefe": 1.0 } })
            )
            .is_err());
        // Krumme Steuerdaten.
        let muell = json!({ "gelaende": { "okaven": 4, "hoehe": 12.0 }, "gewaesser": "blabla" });
        assert!(kurve_lesen(&muell, "irgendwas").is_err());
        assert!(ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": muell, "kurve": "irgendwas" })
            )
            .is_err());
        // Keine Wurzel, kein Objekt: Authorn in Muell wird abgewiesen,
        // bevor die Index-Zuweisung daraus still ein Objekt baut.
        assert!(ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": 5, "kurve": "bach", "eintrag": eintrag(4.0) })
            )
            .is_err());
        assert!(kurve_aendern(&json!("text"), "bach", &eintrag(4.0), None, false).is_err());
        // Unbekannter Name und Kante ausserhalb.
        assert!(ctx
            .call(
                "wasser.tief",
                json!({ "dokument": see(), "kurve": "nix", "position": [0.0, 0.0] })
            )
            .is_err());
        assert!(ctx
            .call(
                "wasser.zellen",
                json!({ "dokument": nordfluess(), "kurve": "nordfluess", "kante": 2.0 })
            )
            .is_err());
        assert!(ctx
            .call("wasser.kurve", json!({ "kurve": "nordfluess" }))
            .is_err());
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn autorn_meldet_dasselbe_wie_pruefen_und_der_stempel_ruht() {
        let ctx = welt("gold");
        let basis = see();
        let text = eintrag(24.0);
        let beim_autorn = ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": basis, "kurve": "nordfluess", "eintrag": text, "schritt": 4.0 }),
            )
            .unwrap();
        assert_eq!(
            beim_autorn["dokument_neu"][GEWASSER_SCHLUESSEL]["nordfluess"],
            text
        );
        let nachher = beim_autorn["dokument_neu"].clone();
        let beim_pruefen = ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": nachher, "kurve": "nordfluess", "schritt": 4.0 }),
            )
            .unwrap();
        let nackt = |mut m: Value| {
            m.as_object_mut().unwrap().remove("dokument_neu");
            m
        };
        assert_eq!(nackt(beim_autorn), beim_pruefen, "Tuer == Kernel");
        // Goldstempel: gemessen, nicht erfunden — er haelt auf jeder Maschine.
        assert_eq!(beim_pruefen["stempel"], json!("1ccafd70354ebddc"));
        assert_eq!(beim_pruefen["wiederholung_gleich"], json!(true));
        assert!(beim_pruefen["proben"].as_u64().unwrap() > 20);
        // Andere Schrittweite, anderer Stempel; gleicher Text, gleicher Keim.
        let grober = ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": nachher.clone(), "kurve": "nordfluess", "schritt": 8.0 }),
            )
            .unwrap();
        assert_ne!(grober["stempel"], beim_pruefen["stempel"]);
        let zweiter_weg = ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": basis, "kurve": "nordfluess", "eintrag": text, "schritt": 4.0 }),
            )
            .unwrap();
        assert_eq!(
            zweiter_weg["keim"], beim_pruefen["keim"],
            "Keim am Text, nicht an der Einfuere"
        );
        assert_eq!(zweiter_weg["stempel"], beim_pruefen["stempel"]);
        // Entfernen nimmt den Text wieder raus — die Wurzel verschwindet mit ihm.
        let fort = ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": nachher, "kurve": "nordfluess", "wirkung": "entfernen" }),
            )
            .unwrap();
        assert_eq!(fort["entfernt"], json!(true));
        assert_eq!(fort["gewaesser"], json!([]));
        assert!(fort["dokument_neu"].get(GEWASSER_SCHLUESSEL).is_none());
        assert!(ctx
            .call(
                "wasser.kurve",
                json!({ "dokument": fort["dokument_neu"].clone(), "kurve": "nordfluess" })
            )
            .is_err());
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn zell_index_ist_konservativ_und_treu() {
        let ctx = welt("zellen");
        let dok = nordfluess();
        let index = ctx
            .call(
                "wasser.zellen",
                json!({ "dokument": dok, "kurve": "nordfluess", "kante": 32.0, "schritt": 4.0 }),
            )
            .unwrap();
        assert_eq!(index["wiederholung_gleich"], json!(true));
        let zellen = index["zellen"].as_array().unwrap();
        assert!(
            index["anzahl_nass"].as_u64().unwrap() > 0,
            "ein Fluss muss nasse Zellen finden"
        );
        assert!(index["anzahl_nass"].as_u64().unwrap() <= index["anzahl"].as_u64().unwrap());
        assert_eq!(zellen.len() as u64, index["anzahl"].as_u64().unwrap());
        // Tuer und Index messen dieselbe Distanz: je gemeldeter Zelle der
        // Weg durch wasser.tief an ihrer Mitte.
        for z in zellen {
            let cx = z[0].as_i64().unwrap();
            let cz = z[1].as_i64().unwrap();
            let mitte = [(cx as f64 + 0.5) * 32.0, (cz as f64 + 0.5) * 32.0];
            let einzeln = ctx
                .call(
                    "wasser.tief",
                    json!({ "dokument": dok, "kurve": "nordfluess", "position": mitte, "schritt": 4.0 }),
                )
                .unwrap();
            assert_eq!(einzeln["abstand_quant"], z[2], "ein Mass fuer alle Wege");
        }
        // Ordnung und Eindeutigkeit: sortiert, jede Zelle einmal.
        let paare: Vec<(i64, i64)> = zellen
            .iter()
            .map(|z| (z[0].as_i64().unwrap(), z[1].as_i64().unwrap()))
            .collect();
        let mut sortiert = paare.clone();
        sortiert.sort();
        assert_eq!(paare, sortiert);
        assert_eq!(
            paare.len(),
            paare.iter().collect::<std::collections::HashSet<_>>().len()
        );
        // Ferne Zellen fehlen: 20 km abseits hat hier nichts zu suchen.
        assert!(!paare.contains(&(-600, -600)));
        // Zu feiner Raster ueber der Kappe: ehrliche Absage mit Rat.
        let klage = ctx
            .call(
                "wasser.zellen",
                json!({ "dokument": dok, "kurve": "nordfluess", "kante": 4.0, "schritt": 0.25 }),
            )
            .unwrap_err();
        assert!(klage.contains("Kappe"), "{klage}");
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn staubkurve_sagt_ueber_allen_tueren_ab_ohne_zu_panik() {
        // 0 < Laenge <= Dedup-Toleranz: frueher blieb nach dem
        // Resampling ein einzelner Punkt uebrig — eine Panik-Falle.
        let dok = json!({ "gewaesser": { "staub": {
            "punkte": [[0.0, 0.0], [1e-10, 0.0]], "breite": 4.0, "tiefe": 1.0 } } });
        let ctx = welt("staub");
        for tuer in [
            "wasser.kurve",
            "wasser.band",
            "wasser.tief",
            "wasser.zellen",
        ] {
            let probe = if tuer == "wasser.tief" {
                json!({ "dokument": dok, "kurve": "staub", "position": [0.0, 0.0] })
            } else {
                json!({ "dokument": dok, "kurve": "staub" })
            };
            let klage = ctx.call(tuer, probe).unwrap_err();
            // Die Lesewache haengt den Staub ab, ehe das Resampling
            // ueberhaupt ruft; kein Panic, kein Fake-Erfolg.
            assert!(klage.contains("haengt am Vorgaenger"), "{tuer}: {klage}");
        }
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn band_meldet_schienen_mit_uv_in_fliessrichtung() {
        let dok = json!({ "gewaesser": { "kanal": {
            "punkte": [[0.0, 0.0], [0.0, 400.0]], "breite": 8.0, "tiefe": 2.0 } } });
        let ctx = welt("band");
        let band = ctx
            .call(
                "wasser.band",
                json!({ "dokument": dok, "kurve": "kanal", "schritt": 10.0, "mit_scheitel": true }),
            )
            .unwrap();
        assert_eq!(band["proben"], json!(41));
        assert_eq!(band["scheitel"], json!(82));
        assert_eq!(band["dreiecke"], json!(80));
        assert_eq!(band["wiederholung_gleich"], json!(true));
        assert_eq!(band["richtung"], json!("abfliessend"));
        let scheitel = band["scheitel_punkte"].as_array().unwrap();
        assert_eq!(scheitel.len(), 82);
        // Erste Sonde an der Quelle: links bei x = -4 m, rechts bei +4 m,
        // u = 0, v seite. Letzter u = volle Laenge.
        assert_eq!(scheitel[0], json!([-quant(4.0), 0, 0, 0]));
        assert_eq!(scheitel[1], json!([quant(4.0), 0, 0, 1]));
        assert_eq!(
            scheitel[80],
            json!([-quant(4.0), quant(400.0), quant(400.0), 0])
        );
        assert_eq!(
            scheitel[81],
            json!([quant(4.0), quant(400.0), quant(400.0), 1])
        );
        let mut letztes_u = -1;
        for paar in scheitel.chunks(2) {
            let u = paar[0][2].as_i64().unwrap();
            assert!(
                u > letztes_u,
                "u wachst streng je Sonde: {u} nach {letztes_u}"
            );
            letztes_u = u;
            assert_eq!(paar[0][3], json!(0), "v = 0 links");
            assert_eq!(paar[1][3], json!(1), "v = 1 rechts");
            for seite in paar {
                assert_eq!(
                    seite[2], paar[0][2],
                    "beide Schienen einer Sonde: gleiches u"
                );
                assert_eq!(
                    seite[0].as_i64().unwrap().abs(),
                    quant(4.0),
                    "gerader Kanal: Schienen bei +/- 4 m"
                );
            }
        }
        assert_eq!(band["stempel"], json!(GOLD_BAND));
        // Umgekehrte Richtung: u = 0 an der anderen Quelle, Ufer tauschen
        // die Rolle — von der Quelle aus gesehen liegt links jetzt bei +4.
        let dok_um = json!({ "gewaesser": { "kanal": {
            "punkte": [[0.0, 0.0], [0.0, 400.0]], "breite": 8.0, "tiefe": 2.0, "richtung": "umgekehrt" } } });
        let zurueck = ctx
            .call(
                "wasser.band",
                json!({ "dokument": dok_um, "kurve": "kanal", "schritt": 10.0, "mit_scheitel": true }),
            )
            .unwrap();
        assert_eq!(zurueck["richtung"], json!("umgekehrt"));
        let um = zurueck["scheitel_punkte"].as_array().unwrap();
        assert_eq!(um[0], json!([quant(4.0), quant(400.0), 0, 0]));
        assert_eq!(um[1], json!([-quant(4.0), quant(400.0), 0, 1]));
        assert_ne!(
            zurueck["stempel"], band["stempel"],
            "gespiegeltes Band, anderer Stempel"
        );
        // Kappen: unbekannte Kurve und Schritt ausserhalb sagen ab.
        assert!(ctx
            .call("wasser.band", json!({ "dokument": dok, "kurve": "nix" }))
            .is_err());
        assert!(ctx
            .call(
                "wasser.band",
                json!({ "dokument": dok, "kurve": "kanal", "schritt": 128.0 })
            )
            .is_err());
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn carve_graebt_die_sohle_und_ist_undo_sicher() {
        let ctx = welt("carve");
        // Relief: 64 x 64 Stuetzpunkte, 4 m Masche — Weltlage 0..252 m.
        ctx.call(
            "terrain.new",
            json!({ "seiten": 64, "masche": 4.0, "seed": 7, "okaven": 4, "hoehe": 6.0 }),
        )
        .unwrap();
        let dok = json!({ "gewaesser": { "bach": {
            "punkte": [[128.0, 0.0], [128.0, 252.0]], "breite": 16.0, "tiefe": 3.0, "spannung": 1.0 } } });
        let hoehe = |x: f64, z: f64| -> f64 {
            ctx.call("terrain.height", json!({ "punkt": [x, z] }))
                .unwrap()["hoehe"]
                .as_f64()
                .unwrap()
        };
        let mittig = hoehe(128.0, 128.0);
        let buschung = hoehe(124.0, 128.0);
        let aussen = hoehe(160.0, 128.0);
        let meldung = ctx
            .call("wasser.carve", json!({ "dokument": dok, "kurve": "bach" }))
            .unwrap();
        assert_eq!(meldung["geaendert"], json!(true));
        // Nass sind nur die drei Stuetzpunktkolonnen bei 124/128/132 m —
        // 3 Spalten x 64 Zeilen.
        assert_eq!(meldung["beruehrte_punkte"], json!(192));
        assert_eq!(meldung["sohle_quant"], json!(quant(3.0)));
        // Mittig volle Sohle, dreissig Meter abseits ruht das Relief.
        assert!(
            (hoehe(128.0, 128.0) - (mittig - 3.0)).abs() < 1e-4,
            "Sohle fehlt"
        );
        assert_eq!(hoehe(160.0, 128.0), aussen);
        // Paritaet Tuer == Kernel: bei 4 m seitlich graebt die Rinne
        // 3*(1-0.5^2)^2 = 1.6875 m — exakt was wasser.tief meldet.
        let soll = 3.0 * (1.0 - 0.25) * (1.0 - 0.25);
        assert!(
            (hoehe(124.0, 128.0) - (buschung - soll)).abs() < 1e-4,
            "Boeschung fehlt"
        );
        let tief = ctx
            .call(
                "wasser.tief",
                json!({ "dokument": dok, "kurve": "bach", "position": [124.0, 128.0] }),
            )
            .unwrap();
        assert!(tief["nass"].as_bool().unwrap());
        assert_eq!(tief["aetzend_quant"], json!(quant(soll)));
        // Wieder carvt graebt tiefer — wie der Pinsel,ehrlich gemeldet.
        let zweiter = ctx
            .call("wasser.carve", json!({ "dokument": dok, "kurve": "bach" }))
            .unwrap();
        assert_eq!(zweiter["geaendert"], json!(true));
        assert!((hoehe(128.0, 128.0) - (mittig - 6.0)).abs() < 1e-4);
        // editor.undo gleicht aus: zweimal zurueck, das Relief steht wieder.
        ctx.call("editor.undo", json!({})).unwrap();
        assert!((hoehe(128.0, 128.0) - (mittig - 3.0)).abs() < 1e-4);
        ctx.call("editor.undo", json!({})).unwrap();
        assert!((hoehe(128.0, 128.0) - mittig).abs() < 1e-6);
        // Trocken: weit ausserhalb carven veraendert nichts und schreibt
        // keine Historie.
        let weit = json!({ "gewaesser": { "strom": {
            "punkte": [[10000.0, 0.0], [10000.0, 252.0]], "breite": 16.0, "tiefe": 3.0 } } });
        let trocken = ctx
            .call(
                "wasser.carve",
                json!({ "dokument": weit, "kurve": "strom" }),
            )
            .unwrap();
        assert_eq!(trocken["geaendert"], json!(false));
        assert_eq!(trocken["beruehrte_punkte"], json!(0));
        assert_eq!(hoehe(128.0, 128.0), mittig);
        // Ohne Relief: ehrliche Absage.
        let kahl = welt("kahl");
        assert!(kahl
            .call("wasser.carve", json!({ "dokument": dok, "kurve": "bach" }))
            .unwrap_err()
            .contains("kein Relief"));
        // Arbeitskappe: Diagonale durchs ganze 128er-Relief mit Luftsprung
        // 0,25 — die Absage nennt den Grund und den Rat.
        kahl.call(
            "terrain.new",
            json!({ "seiten": 128, "masche": 4.0, "seed": 9, "okaven": 4, "hoehe": 6.0 }),
        )
        .unwrap();
        let massig = json!({ "gewaesser": { "lang": {
            "punkte": [[0.0, 0.0], [508.0, 508.0]], "breite": 8.0, "tiefe": 2.0, "spannung": 1.0 } } });
        let klage = kahl
            .call(
                "wasser.carve",
                json!({ "dokument": massig, "kurve": "lang", "schritt": 0.25 }),
            )
            .unwrap_err();
        assert!(klage.contains("Kappe"), "{klage}");
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
        let _ = std::fs::remove_dir_all(kahl.workspace.root());
    }

    #[test]
    fn krater_grammt_durch_dieselbe_tuer_und_ist_undo_sicher() {
        let ctx = welt("krater");
        ctx.call(
            "terrain.new",
            json!({ "seiten": 64, "masche": 4.0, "seed": 7, "okaven": 4, "hoehe": 6.0 }),
        )
        .unwrap();
        let hoehe = |x: f64, z: f64| -> f64 {
            ctx.call("terrain.height", json!({ "punkt": [x, z] }))
                .unwrap()["hoehe"]
                .as_f64()
                .unwrap()
        };
        let mittig = hoehe(128.0, 128.0);
        let rand = hoehe(132.0, 128.0);
        let aussen = hoehe(160.0, 128.0);
        let meldung = ctx
            .call(
                "sprengen.krater",
                json!({ "x": 128.0, "z": 128.0, "radius": 12.0, "tiefe": 4.0 }),
            )
            .unwrap();
        assert_eq!(meldung["geaendert"], json!(true));
        assert!(meldung["beruehrte_punkte"].as_u64().unwrap() > 0);
        assert_eq!(meldung["sohle_quant"], json!(quant(4.0)));
        // Volle Mitte, ferne Welt ruhig.
        assert!(
            (hoehe(128.0, 128.0) - (mittig - 4.0)).abs() < 1e-4,
            "Kratermitte fehlt"
        );
        assert_eq!(hoehe(160.0, 128.0), aussen);
        // Und dasselbe Aetzprofil wie die Rinne: bei vier Metern von
        // zwolf (u = 1/3) graebt der Knall 4*(1-u^2)^2 Meter.
        let u = 4.0 / 12.0;
        let r = 1.0 - u * u;
        let soll = 4.0 * r * r;
        assert!(
            (hoehe(132.0, 128.0) - (rand - soll)).abs() < 1e-4,
            "Kraterboeschung fehlt"
        );
        // Wer zweimal sprengt, graebt tiefer — durch die Historie.
        let zweiter = ctx
            .call(
                "sprengen.krater",
                json!({ "x": 128.0, "z": 128.0, "radius": 12.0, "tiefe": 4.0 }),
            )
            .unwrap();
        assert_eq!(zweiter["geaendert"], json!(true));
        assert!((hoehe(128.0, 128.0) - (mittig - 8.0)).abs() < 1e-4);
        ctx.call("editor.undo", json!({})).unwrap();
        assert!((hoehe(128.0, 128.0) - (mittig - 4.0)).abs() < 1e-4);
        ctx.call("editor.undo", json!({})).unwrap();
        assert!((hoehe(128.0, 128.0) - mittig).abs() < 1e-6);
        // Trocken: fern ausserhalb graebt nichts und schreibt nichts.
        let weit = ctx
            .call(
                "sprengen.krater",
                json!({ "x": 9000.0, "z": 9000.0, "radius": 8.0, "tiefe": 2.0 }),
            )
            .unwrap();
        assert_eq!(weit["geaendert"], json!(false));
        assert_eq!(hoehe(128.0, 128.0), mittig);
        // Muell: fehlende und unsaubere Parameter sind eine klare Absage.
        assert!(ctx
            .call("sprengen.krater", json!({ "x": 128.0, "z": 128.0 }))
            .unwrap_err()
            .contains("radius"));
        assert!(ctx
            .call(
                "sprengen.krater",
                json!({ "x": 128.0, "z": 128.0, "radius": -1.0, "tiefe": 2.0 })
            )
            .unwrap_err()
            .contains("radius"));
        // Ohne Relief: dieselbe ehrliche Absage wie die Rinne.
        let kahl = welt("kahlkrater");
        assert!(kahl
            .call(
                "sprengen.krater",
                json!({ "x": 1.0, "z": 1.0, "radius": 2.0, "tiefe": 1.0 })
            )
            .unwrap_err()
            .contains("kein Relief"));
        // Zwillinge: derselbe Knall, bitgleich derselbe Relief-Stempel.
        let einer = |name: &str| -> String {
            let c = welt(name);
            c.call(
                "terrain.new",
                json!({ "seiten": 32, "masche": 4.0, "seed": 11, "okaven": 3, "hoehe": 5.0 }),
            )
            .unwrap();
            let m = c
                .call(
                    "sprengen.krater",
                    json!({ "x": 62.0, "z": 62.0, "radius": 9.0, "tiefe": 2.5 }),
                )
                .unwrap();
            let out = m["relief_stempel"].as_str().unwrap().to_string();
            let _ = std::fs::remove_dir_all(c.workspace.root());
            out
        };
        assert_eq!(
            einer("zwilling1"),
            einer("zwilling2"),
            "zwei Wahrheiten im Relief"
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
        let _ = std::fs::remove_dir_all(kahl.workspace.root());
    }

    #[test]
    fn abzug_ohne_gewaesser_bleibt_zeichengleich() {
        let ctx = welt("abzugsgleich");
        let grund = json!({ "streusaat": { "dichte": 0.05 } });
        let leer = json!({ "streusaat": { "dichte": 0.05 }, "gewaesser": {} });
        let a = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": grund, "schicht": "streusaat", "cx": 3, "cz": 4 }),
            )
            .unwrap();
        let b = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": leer, "schicht": "streusaat", "cx": 3, "cz": 4 }),
            )
            .unwrap();
        assert_eq!(
            a["stempel"], b["stempel"],
            "leere Wurzel darf nichts verschieben"
        );
        assert!(
            a.get("wasser_abzug").is_none(),
            "ohne Wasser kein Abzugsfeld"
        );
        assert!(b.get("wasser_abzug").is_none());
        // Null-Wurzel zaehlt wie fehlend.
        let nullig = json!({ "streusaat": { "dichte": 0.05 }, "gewaesser": Value::Null });
        let c = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": nullig, "schicht": "streusaat", "cx": 3, "cz": 4 }),
            )
            .unwrap();
        assert_eq!(a["stempel"], c["stempel"]);
        // Krumme Gewaesserware: ehrliche Absage, ehe ein Chipt faellt.
        let muellig = json!({ "streusaat": { "dichte": 0.01 }, "gewaesser": "blabla" });
        assert!(ctx
            .call(
                "pcg.chip",
                json!({ "dokument": muellig, "schicht": "streusaat", "cx": 0, "cz": 0 })
            )
            .unwrap_err()
            .contains("Objekt"));
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn abzug_haelt_chipts_aus_dem_fliessbett() {
        let ctx = welt("bett");
        let grund = json!({ "streusaat": { "dichte": 0.25 } });
        let mit = json!({ "streusaat": { "dichte": 0.25 }, "gewaesser": { "strom": {
            "punkte": [[0.0, -400.0], [0.0, 400.0]], "breite": 16.0, "tiefe": 2.0 } } });
        let ohne = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": grund, "schicht": "streusaat", "cx": 0, "cz": 0 }),
            )
            .unwrap();
        let wasserig = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": mit, "schicht": "streusaat", "cx": 0, "cz": 0 }),
            )
            .unwrap();
        let im_bett = |m: &Value| -> usize {
            m["punkte"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|pt| (pt[0].as_i64().unwrap() as f64 / 4096.0).abs() < 8.0)
                .count()
        };
        assert!(
            im_bett(&ohne) > 0,
            "ohne Wasser liegen Chipts im Bett (Grundlage)"
        );
        assert_eq!(im_bett(&wasserig), 0, "kein Chipt darf im Bett stehen");
        assert_eq!(wasserig["wasser_abzug"]["kurven"], json!(1));
        assert_eq!(wasserig["wasser_abzug"]["verworfen"], json!(im_bett(&ohne)));
        // Keim und Wuerfe ruhen: der Filter wirkt nach der Sammlung.
        assert_eq!(ohne["keim"], wasserig["keim"]);
        // Paritaet zum Relief: 7,9 m seitlich ist nass — beider Mass.
        let tief = ctx
            .call(
                "wasser.tief",
                json!({ "dokument": mit, "kurve": "strom", "position": [7.9, 0.0] }),
            )
            .unwrap();
        assert!(tief["nass"].as_bool().unwrap());
        // Kapitel weit draussen: nichts verworfen, Stempel ruht.
        let draussen_a = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": grund, "schicht": "streusaat", "cx": 50, "cz": 50 }),
            )
            .unwrap();
        let draussen_b = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": mit, "schicht": "streusaat", "cx": 50, "cz": 50 }),
            )
            .unwrap();
        assert_eq!(draussen_a["stempel"], draussen_b["stempel"]);
        assert_eq!(draussen_b["wasser_abzug"]["verworfen"], json!(0));
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn hand_edit_pflanzt_ins_fliessbett_trotz_abzug() {
        let ctx = welt("pflanzt");
        let mit = json!({ "streusaat": { "dichte": 0.25 },
            "uebermalt": { "streusaat": { "edite": [
                { "wirkung": "setzen", "position": [2.0, 10.0], "art": "tanne" } ] } },
            "gewaesser": { "bach": {
                "punkte": [[0.0, -50.0], [0.0, 50.0]], "breite": 16.0, "tiefe": 2.0 } } });
        let chip = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": mit, "schicht": "streusaat", "cx": 0, "cz": 0 }),
            )
            .unwrap();
        // Der Handpunkt steht bei x = 2 m — mitten im Bett, und er bleibt.
        let hand_im_bett: Vec<&Value> = chip["punkte"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|pt| {
                pt.as_array().unwrap().len() == 4
                    && (pt[0].as_i64().unwrap() as f64 / 4096.0).abs() < 8.0
            })
            .collect();
        assert_eq!(
            hand_im_bett.len(),
            1,
            "genau der Handpunkt ueberlebt im Bett"
        );
        assert_eq!(hand_im_bett[0][3], json!("tanne"));
        assert_eq!(chip["uebermalt"]["gesetzt"], json!(1));
        assert!(
            chip["wasser_abzug"]["verworfen"].as_u64().unwrap() > 0,
            "generierte Bett-Chipts fielen trotzdem"
        );
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn backen_mit_gewaessern_haelt_stromgleich() {
        let ctx = welt("backstrom");
        let grund = json!({ "streusaat": { "dichte": 0.05 } });
        let mit = json!({ "streusaat": { "dichte": 0.05 }, "gewaesser": { "bach": {
            "punkte": [[0.0, -400.0], [0.0, 400.0]], "breite": 12.0, "tiefe": 1.5 } } });
        let ohne_back = ctx
            .call("pcg.backe", json!({ "dokument": grund, "schicht": "streusaat", "von": [-1, -1], "bis": [2, 2] }))
            .unwrap();
        let mit_back = ctx
            .call(
                "pcg.backe",
                json!({ "dokument": mit, "schicht": "streusaat", "von": [-1, -1], "bis": [2, 2] }),
            )
            .unwrap();
        assert_eq!(ohne_back["stromgleich"], json!(true));
        assert_eq!(
            mit_back["stromgleich"],
            json!(true),
            "gebacken == gestreamt, mit Fluss"
        );
        let st = |b: &Value, cx: i64, cz: i64| -> String {
            b["kapitel"]
                .as_array()
                .unwrap()
                .iter()
                .find(|k| k["kapitel"][0] == json!(cx) && k["kapitel"][1] == json!(cz))
                .unwrap()["stempel"]
                .as_str()
                .unwrap()
                .to_string()
        };
        for cz in -1..=2 {
            // Kapitel, die das Bett (x um 0) streifen, unterscheiden sich;
            // die drei Kapitelreihen rechts davon ruhen zeichengleich.
            assert_ne!(
                st(&ohne_back, 0, cz),
                st(&mit_back, 0, cz),
                "nasses Kapitel ruhte"
            );
            assert_eq!(
                st(&ohne_back, 1, cz),
                st(&mit_back, 1, cz),
                "trockenes Kapitel kippte"
            );
            assert_eq!(
                st(&ohne_back, 2, cz),
                st(&mit_back, 2, cz),
                "trockenes Kapitel kippte"
            );
        }
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }

    #[test]
    fn abzug_kappe_sagt_ehrlich_ab() {
        let ctx = welt("abzugskappe");
        let mut gewaesser = serde_json::Map::new();
        for i in 0..32 {
            gewaesser.insert(
                format!("bach{i}"),
                json!({ "punkte": [[i as f64, -400.0], [i as f64, 400.0]], "breite": 8.0, "tiefe": 1.0 }),
            );
        }
        let dok = json!({ "streusaat": { "dichte": 0.5 }, "gewaesser": gewaesser });
        let klage = ctx
            .call(
                "pcg.chip",
                json!({ "dokument": dok, "schicht": "streusaat", "cx": 0, "cz": 0 }),
            )
            .unwrap_err();
        assert!(klage.contains("Kappe"), "{klage}");
        assert!(klage.contains("Dichte senken"), "{klage}");
        let _ = std::fs::remove_dir_all(ctx.workspace.root());
    }
}
