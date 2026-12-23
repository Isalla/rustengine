//! M14 Kiste 5c — Physik koppelt ans Wasser, in zwei Stufen.
//!
//! Die Kopplung ist eine Schleife AUSSERHALB des Physik-Takts: pro
//! Schritt erst die Kraftinjektion über `World::body_mut`, dann das
//! unveränderte `world.step()` — re-physics bleibt bitgenau, seine
//! Determinismus-Tore gelten weiter, die Kopplung erbt sie. Stufe 1
//! lässt Körpern auf dem lesenden FFT-Seegang nur Höhe und Wind-
//! schiebung (Auftrieb, Drift — nie Rückschrieb ins Spektralfeld).
//! Stufe 2 setzt dieselben Körper in den Flachwasser-Löser aus 5b:
//! das Verdrängungsvolumen wird als eta-Heber eingetragen (pro Schritt
//! gedeckelt), die Facen bekommen Mitnahme, und das Schiff spürt
//! Auftrieb und Widerstand aus derselben lokalen Zelle, die es speist
//! — ein Lesevorgang, beide Seiten.
//!
//! Bewusste, dokumentierte Vereinfachungen dieser Kiste:
//! * lineares Hubgesetz `v_anteil = s / (2·tragmaß)` statt exakter
//!   Archimedes-Geometrie (Kugelausschnitt ist M25-Vorsatz);
//! * Drift = `wind · STROM_FAKTOR` (Windgetriebene Oberflächen-
//!   strömung grober Art; Stokes-Drift vollen Grades bleibt M25);
//! * Widerstand als saturierter Mitreißer `Δv = rel · min(K·|rel|·dt, 1)`
//!   — quadratisch in der Stärke, aber nie über das Ziel hinausschießend
//!   (expliziter Euler-Schutz, reine Rechenarten);
//! * Seegrund-Kontakt als Positionsboden (Körperboden sinkt nie unter
//!   die gemittelte Betttiefe) — echter Sedimentkontakt ist M25;
//! * das Aufschlag-Spritzwasser ist eine TeilchenZAHL aus der
//!   Energiebilanz (die Fütterung des M8-Partikelpfads holt sich M8).
//!
//! Takt-Doktrin wie im ganzen Haus: in der Schleife nur `+ - * / sqrt`
//! und Literale; Transzendentes taucht nirgends im Takt auf. Die
//! Kopplungsrechnung läuft in f64, die Welt in ihrem bewährten f32 —
//! die Sprungstelle ist markiert und pro Schritt dieselbe.

use re_agent::capability::ToolSpec;
use re_physics::{Body, World, WorldCfg};
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

use crate::flachwasser::{ganzzahl, zahl, FlachKarte, G, SCHRITTE_MAX};
use crate::meer::{
    schaum_abtasten_f32, schaum_feld, schiebung, see_abtasten, spektral_kachel, stempel,
    verschiebung_felder, POS_MAX,
};
use crate::pcg::hex16;

/// Dichte des Süßwassers (Hauswert, kg/m³).
pub const RHO_WASSER: f64 = 1000.0;
/// Wind zu Oberflächenströmung: `strom = wind * STROM_FAKTOR`
/// (dokumentierte Vereinfachung — Stokes-Drift vollen Grades ist M25).
pub const STROM_FAKTOR: f64 = 0.02;
/// Mitreiß-Gewicht horizontal (pro Sekunde·m/s — geht in `K·|rel|·dt`).
pub const ZIEH_KOEFF: f64 = 10.0;
/// Mitreiß-Gewicht vertikal (senkt und bremst den WippAuschlag).
pub const SENK_KOEFF: f64 = 12.0;
/// Mitnahme der Facen je Schritt (Anteil zur Körpergeschwindigkeit).
pub const MITNAHME: f64 = 0.08;
/// Cap für die Facen-Mitnahme: höchstens dieser Δv je Facette und
/// Schritt (m/s). Erreicht eine Facette das Cap, meldet die Tür `cap_aktiv`.
pub const MITNAHME_CAP: f64 = 0.25;
/// Cap für die eta-Injektion: höchstens so viel Verdrängungsvolumen pro
/// Schritt (m³). Der Rest des Willens bleibt unerfüllt (und gemeldet).
pub const QUELLE_CAP_VOL: f64 = 0.5;
/// Cap für den Aufschlag-Quell-Impuls (J). Darüber geht der Rest in
/// die Spritzwasser-Teilchenzahl.
pub const AUFSCHLAG_CAP: f64 = 2000.0;
/// Energie pro gezähltem Spritzwasser-Teilchen (J).
pub const E_TEILCHEN: f64 = 20.0;
/// Kreiszahl — Hauskonvention wie in meer.rs: exakte std-Konstante,
/// kein Transzendentes im Takt, nur die Zahl selbst.
pub const PI: f64 = std::f64::consts::PI;
/// Schwellenwert der Uferankunft: |eta| in den Uferreihen 1..=3 (m).
pub const UFER_SCHWELLE: f64 = 0.03;
/// Radius des Aufschlag-Kraters in Maschen (Träger 1 − r²/6.25).
const AUFSCHLAG_RADIUS2: f64 = 6.25;

fn klemm(w: f64, lo: f64, hi: f64) -> f64 {
    if w < lo {
        lo
    } else if w > hi {
        hi
    } else {
        w
    }
}

/// Saturierter Mitreißer: schiebt `wert` um den Bruchteil
/// `min(koeff · |ziel − wert| · dt, 1)` Richtung `ziel` — quadratisch
/// in der Stärke, ohne je über das Ziel hinauszuschießen.
pub(crate) fn mitreißen(wert: f64, ziel: f64, koeff: f64, dt: f64) -> f64 {
    let rel = ziel - wert;
    let anteil = klemm(koeff * rel.abs() * dt, 0.0, 1.0);
    wert + rel * anteil
}

// ──────────────────────── Stufe 1: lesender Seegang ────────────────────────

/// Ergebnis des See-Schwimmens: Spur (x, y, z je Schritt), gemessene
/// Gleichlage (vorzeichenbehafteter Mittelwert der letzten 600
/// Schritte), mittlere Drift (gleicher Fenster) und Endlage.
#[derive(Clone, Debug)]
pub struct DriftErgebnis {
    pub spur: Vec<f64>,
    pub spur_stempel: u64,
    pub gleichlage: f64,
    pub mittlere_drift: f64,
    pub end: [f64; 3],
}

/// Stufe 1: ein Kugel-Körper schwimmt auf dem scrollenden FFT-Blatt —
/// die See wird nur gelesen, nie geschrieben.
///
/// Wächter: `dichte` 50..=20000 kg/m³, `radius` 0.05..=10 m,
/// `staerke` 0..=100, `schub` 0..=60 m/s, Startstellen betragsmäßig
/// ≤ POS_MAX, `schritte` ≤ SCHRITTE_MAX.
#[allow(clippy::too_many_arguments)]
pub fn see_schwimmen(
    kanten: usize,
    laenge: f64,
    wind: (f64, f64),
    staerke: f64,
    samen: u64,
    schub: f64,
    start: (f64, f64, f64),
    radius: f64,
    dichte: f64,
    schritte: u64,
) -> Result<DriftErgebnis, String> {
    if !(2..=64).contains(&kanten) || kanten & kanten.saturating_sub(1) != 0 {
        return Err("schwimmen: Kantenlaenge muss Zweierpotenz 2..=64 sein".into());
    }
    if !(laenge.is_finite() && (10.0..=4096.0).contains(&laenge)) {
        return Err("schwimmen: Kachel-laenge muss zwischen 10 und 4096 Metern liegen".into());
    }
    if !(dichte.is_finite() && (50.0..=20000.0).contains(&dichte)) {
        return Err("schwimmen: Koerper-dichte muss zwischen 50 und 20000 kg/m3 liegen".into());
    }
    if !(radius.is_finite() && (0.05..=10.0).contains(&radius)) {
        return Err("schwimmen: Koerper-radius muss zwischen 0.05 und 10 Metern liegen".into());
    }
    if !(staerke.is_finite() && (0.0..=100.0).contains(&staerke)) {
        return Err("schwimmen: Staerke muss zwischen 0 und 100 liegen".into());
    }
    if !(schub.is_finite() && (0.0..=60.0).contains(&schub)) {
        return Err("schwimmen: Schub muss zwischen 0 und 60 m/s liegen".into());
    }
    if schritte > SCHRITTE_MAX {
        return Err(format!(
            "schwimmen: {schritte} Schritte uebersteigen die Kappe von {SCHRITTE_MAX}"
        ));
    }
    for w in [start.0, start.1, start.2] {
        if !w.is_finite() || w.abs() > POS_MAX {
            return Err(format!(
                "schwimmen: Startstelle jenseits von {POS_MAX} m oder nicht endlich"
            ));
        }
    }
    let feld = spektral_kachel(kanten, laenge, wind.0, wind.1, staerke, samen, 0.0)?;
    let strom = (wind.0 * STROM_FAKTOR, wind.1 * STROM_FAKTOR);

    let mut welt = World::new(WorldCfg::default());
    let koerper = welt.add(Body::sphere(
        glam::Vec3::new(start.0 as f32, start.1 as f32, start.2 as f32),
        radius as f32,
        // Masse kuerzt sich aus der Hubbeschleunigung — ein Kilogramm
        // genugt dem Takt, die Dichte traegt die Physik.
        1.0,
    ));
    let dt = welt.cfg.fixed_dt as f64;
    let mut spur: Vec<f64> = Vec::with_capacity(schritte as usize * 3);
    let mut tiefe_summe = 0.0_f64;
    let mut drift_summe = 0.0_f64;
    let mut fenster = 0_u64;
    for schritt in 0..schritte {
        let t = (schritt as f64 + 1.0) * dt;
        let (s_x, s_z) = schiebung(wind.0, wind.1, schub, t)?;
        let b = welt.body(koerper);
        let (px, py, pz) = (b.pos.x as f64, b.pos.y as f64, b.pos.z as f64);
        let hoehe = see_abtasten(&feld, kanten, laenge, s_x, s_z, px, pz)?;
        let eintauch = hoehe - (py - radius);
        let v_anteil = klemm(eintauch / (2.0 * radius), 0.0, 1.0);
        if eintauch > 0.0 {
            let b = welt.body_mut(koerper);
            b.sleeping = false;
        }
        // Kraefte der See (f64-Rechnung, f32-Sprung an den Zuweisungen).
        let hub = (RHO_WASSER / dichte) * G * v_anteil;
        let b = welt.body_mut(koerper);
        let vy = b.lin.y as f64;
        let vx = b.lin.x as f64;
        let vz = b.lin.z as f64;
        b.lin.x = mitreißen(vx, strom.0, ZIEH_KOEFF * v_anteil, dt) as f32;
        b.lin.y = (mitreißen(vy, 0.0, SENK_KOEFF * v_anteil, dt) + hub * dt) as f32;
        b.lin.z = mitreißen(vz, strom.1, ZIEH_KOEFF * v_anteil, dt) as f32;
        welt.step();
        let b = welt.body(koerper);
        let (x, y, z) = (b.pos.x as f64, b.pos.y as f64, b.pos.z as f64);
        spur.extend_from_slice(&[x, y, z]);
        if schritt + 600 >= schritte {
            tiefe_summe += hoehe - y;
            drift_summe +=
                (b.lin.x as f64 * b.lin.x as f64 + b.lin.z as f64 * b.lin.z as f64).sqrt();
            fenster += 1;
        }
    }
    let (gl, md) = if fenster > 0 {
        (tiefe_summe / fenster as f64, drift_summe / fenster as f64)
    } else {
        (0.0, 0.0)
    };
    let end = if spur.is_empty() {
        // 0 Schritte ist dokumentiertes Ruhen (0..=4096) — dann ist die
        // Endlage die Anfangslage; in eine leere Spur greifen wir nie.
        let b = welt.body(koerper);
        [b.pos.x as f64, b.pos.y as f64, b.pos.z as f64]
    } else {
        [
            spur[spur.len() - 3],
            spur[spur.len() - 2],
            spur[spur.len() - 1],
        ]
    };
    Ok(DriftErgebnis {
        spur_stempel: stempel(&spur),
        spur,
        gleichlage: gl,
        mittlere_drift: md,
        end,
    })
}

// ──────────────────── Stufe 2: Kopplung an den Loeser ────────────────────

/// Ergebnis des gekoppelten Laufs: Zeit, Uferankunft, Wellenstempel
/// vorn/hinten (geteilt an der letzten Schiffszelle), Cap-Meldung,
/// groestes eta, Endlage und Stempel der Koerperspur.
#[derive(Clone, Debug)]
pub struct KoppelErgebnis {
    pub zeit: f64,
    pub ufer_zeit: Option<f64>,
    /// Groesster |eta|, der die Uferreihen 1..=3 je Streifte — die
    /// Menge macht die Runzel zur Welle (Kiste-5c-Doktrin).
    pub ufer_max: f64,
    pub stempel_vorn: u64,
    pub stempel_hinten: u64,
    pub cap_aktiv: bool,
    pub max_eta: f64,
    pub end: [f64; 3],
    pub spur_stempel: u64,
}

/// Der gemeinsame Koerpersprung: Auftrieb + Senkwiderstand aus eta und
/// Betttiefe, Widerstand gegen die lokale Stroemung, optional Zug.
/// Gibt die neue eta-Oberflaechen-Ablesung und den Wasseranteil zurueck.
#[allow(clippy::too_many_arguments)]
fn koerper_kraefte(
    welt: &mut World,
    koerper: usize,
    radius: f64,
    dichte: f64,
    eta_mittel: f64,
    tiefe_mittel: f64,
    strom_x: f64,
    strom_z: f64,
    zug: f64,
    dt: f64,
) -> f64 {
    let b = welt.body(koerper);
    let py = b.pos.y as f64;
    // Der Koerperboden sinkt nie unter den gemittelten Seegrund
    // (dokumentierte Vereinfachung: Positionsboden, kein Sediment).
    let bett = -tiefe_mittel;
    if (py - radius) < bett {
        let b = welt.body_mut(koerper);
        b.pos.y = (bett + radius) as f32;
        if b.lin.y < 0.0 {
            b.lin.y = 0.0;
        }
    }
    let py = welt.body(koerper).pos.y as f64;
    let eintauch = klemm(eta_mittel - (py - radius), 0.0, tiefe_mittel.max(0.0));
    let v_anteil = klemm(eintauch / (2.0 * radius), 0.0, 1.0);
    if eintauch > 0.0 {
        welt.body_mut(koerper).sleeping = false;
    }
    let hub = (RHO_WASSER / dichte) * G * v_anteil;
    let b = welt.body_mut(koerper);
    let vy = b.lin.y as f64;
    let dy = mitreißen(vy, 0.0, SENK_KOEFF * v_anteil, dt) - vy;
    let vx = mitreißen(b.lin.x as f64, strom_x, ZIEH_KOEFF * v_anteil, dt);
    let vz = mitreißen(b.lin.z as f64, strom_z, ZIEH_KOEFF * v_anteil, dt);
    b.lin.x = vx as f32;
    b.lin.y = (vy + dy + hub * dt) as f32;
    b.lin.z = vz as f32;
    if zug != 0.0 {
        // Zug (Schleppen): Antriebs-Beschleunigung gegen die Ziel-
        // geschwindigkeit — kinematisch vorgegeben, dokumentiert.
        let b = welt.body_mut(koerper);
        let vx = b.lin.x as f64;
        b.lin.x = mitreißen(vx, zug, 6.0, dt) as f32;
    }
    v_anteil
}

/// Mittelwert-Feld ueber die vom Koerper (Kugelradius) ueberdeckten
/// Zellen: ueberdeckte Indexe, nasse Indexe, gemitteltes eta und
/// gemittelte Betttiefe. Schleifenreihenfolge fest: zeilenmajor.
fn ueberdeckte_zellen(
    karte: &FlachKarte,
    x: f64,
    z: f64,
    radius: f64,
) -> (Vec<usize>, Vec<usize>, f64, f64) {
    let n = karte.kanten;
    let masche = karte.masche;
    let mut alle = Vec::new();
    let mut nass = Vec::new();
    let (mut eta_sum, mut tiefe_sum) = (0.0, 0.0);
    let cx = x / masche;
    let cz = z / masche;
    let radius_zellen = radius / masche + 0.5;
    let x0 = ((cx - radius_zellen).floor().max(0.0)) as usize;
    let x1 = ((cx + radius_zellen).ceil().min(n as f64 - 1.0)) as usize;
    let z0 = ((cz - radius_zellen).floor().max(0.0)) as usize;
    let z1 = ((cz + radius_zellen).ceil().min(n as f64 - 1.0)) as usize;
    for zi in z0..=z1 {
        for xi in x0..=x1 {
            let i = zi * n + xi;
            alle.push(i);
            if karte.tiefe[i] > 0.0 {
                nass.push(i);
                eta_sum += karte.eta[i];
                tiefe_sum += karte.tiefe[i];
            }
        }
    }
    let anzahl = nass.len().max(1) as f64;
    (alle, nass, eta_sum / anzahl, tiefe_sum / anzahl)
}

/// Die mittlere Facetten-Stroemung um den Koerper (u- und v-Facen
/// innerhalb des Ueberdeckungsfensters, nasse Facen nur).
fn facet_strom(karte: &FlachKarte, x: f64, z: f64, radius: f64) -> (f64, f64) {
    let n = karte.kanten;
    let masche = karte.masche;
    let (sx, sz) = (x / masche, z / masche);
    let rand = radius / masche + 1.0;
    let mut u_sum = 0.0;
    let mut v_sum = 0.0;
    let mut anzahl = 0_u64;
    let zi0 = ((sz - rand).floor().max(0.0)) as usize;
    let zi1 = ((sz + rand).ceil().min(n as f64 - 1.0)) as usize;
    let xi0 = ((sx - rand).floor().max(0.0)) as usize;
    let xi1 = ((sx + rand).ceil().min(n as f64 - 1.0)) as usize;
    for zi in zi0..=zi1 {
        for xi in xi0..=xi1 {
            // u-Facette links der Zelle (xi): Mittelpunkt bei xi - 0.5
            let f = zi * (n + 1) + xi;
            let l = if xi > 0 {
                karte.tiefe[zi * n + xi - 1]
            } else {
                0.0
            };
            let r = karte.tiefe[zi * n + xi];
            if l > 0.0 && r > 0.0 {
                u_sum += karte.u[f];
                anzahl += 1;
            }
            // v-Facette oberhalb der Zelle (zi): Mittelpunkt bei zi - 0.5
            let g = xi * (n + 1) + zi;
            let o = if zi > 0 {
                karte.tiefe[(zi - 1) * n + xi]
            } else {
                0.0
            };
            let u = karte.tiefe[zi * n + xi];
            if o > 0.0 && u > 0.0 {
                v_sum += karte.v[g];
                anzahl += 1;
            }
        }
    }
    if anzahl == 0 {
        (0.0, 0.0)
    } else {
        (u_sum / anzahl as f64, v_sum / anzahl as f64)
    }
}

/// Stufe 2: Schiff (oder Watender) im Flachwasser-Blatt. Das Boot
/// schwimmt mit den Kraeften der Stufe-1-Gesetze, speist aber sein
/// Verdrängungsvolumen als eta-Heber in den Loeser (pro Schritt
/// gedeckelt) und nimmt die Facen mit. `zug` ist die Ziel-
/// Geschwindigkeit in +x (0 = treiben lassen), `fahr_bis` die
/// Meter-Strecke, auf der der Zug wirkt.
#[allow(clippy::too_many_arguments)]
pub fn koppel_schiff(
    kanten: usize,
    masche: f64,
    tiefe_see: f64,
    anlauf: f64,
    radius: f64,
    dichte: f64,
    start: (usize, usize),
    zug: f64,
    fahr_bis: f64,
    schritte: u64,
) -> Result<KoppelErgebnis, String> {
    if !(dichte.is_finite() && (50.0..=20000.0).contains(&dichte)) {
        return Err("schwimmen: Koerper-dichte muss zwischen 50 und 20000 kg/m3 liegen".into());
    }
    if !(radius.is_finite() && (0.05..=10.0).contains(&radius)) {
        return Err("schwimmen: Koerper-radius muss zwischen 0.05 und 10 Metern liegen".into());
    }
    if !(zug.is_finite() && zug.abs() <= 20.0) {
        return Err("schwimmen: Zug-Geschwindigkeit betragsmaessig bis 20 m/s".into());
    }
    if schritte > SCHRITTE_MAX {
        return Err(format!(
            "schwimmen: {schritte} Schritte uebersteigen die Kappe von {SCHRITTE_MAX}"
        ));
    }
    let mut karte = FlachKarte::setze(kanten, masche, tiefe_see, anlauf)?;
    let n = kanten;
    if start.0 >= n || start.1 >= n {
        return Err(format!(
            "schwimmen: Startzelle ausserhalb des {n}x{n}-Blatts"
        ));
    }
    let start_i = start.1 * n + start.0;
    if karte.tiefe[start_i] < 0.5 * radius {
        return Err(
            "schwimmen: das Startwasser ist zu flach fuer den Kielfreiraum (zu trocken)".into(),
        );
    }
    let mut welt = World::new(WorldCfg::default());
    let koerper = welt.add(Body::sphere(
        glam::Vec3::new(
            (start.0 as f64 * masche) as f32,
            0.0,
            (start.1 as f64 * masche) as f32,
        ),
        radius as f32,
        1.0,
    ));
    let dt = welt.cfg.fixed_dt as f64;
    let fahr_bis = if fahr_bis > 0.0 {
        fahr_bis
    } else {
        (n as f64 - 4.0) * masche
    };
    // Die Beitrag-Liste des Vorzugschritts: (Zellindex, eta-Heber).
    let mut vorbeit: Vec<(usize, f64)> = Vec::new();
    let mut cap_aktiv = false;
    let mut ufer_zeit: Option<f64> = None;
    let mut ufer_max = 0.0_f64;
    let mut spur: Vec<f64> = Vec::with_capacity(schritte as usize * 3);
    for _schritt in 0..schritte {
        // 1) Heber des Vorzugschritts zuruecknehmen (Verschiebung,
        //    keine Haufung) und neu vermessen.
        for (i, beitrag) in vorbeit.iter() {
            karte.eta[*i] -= *beitrag;
        }
        vorbeit.clear();
        let b = welt.body(koerper);
        let (x, z) = (b.pos.x as f64, b.pos.z as f64);
        let zug_aktiv = if x < fahr_bis { zug } else { 0.0 };
        // 2) lokales Wasser lesen
        let (_alle, nass, eta_mittel, tiefe_mittel) = ueberdeckte_zellen(&karte, x, z, radius);
        let (strom_x, strom_z) = facet_strom(&karte, x, z, radius);
        // 3) Kraefte ans Boot (Hub, Widerstand, Zug)
        let v_anteil = koerper_kraefte(
            &mut welt,
            koerper,
            radius,
            dichte,
            eta_mittel,
            tiefe_mittel,
            strom_x,
            strom_z,
            zug_aktiv,
            dt,
        );
        // 4) Verdraengung als eta-Heber neu setzen (nasse Zellen)
        if !nass.is_empty() && v_anteil > 0.0 {
            let eintauch = eta_mittel - (welt.body(koerper).pos.y as f64 - radius);
            let roh = PI * radius * radius * klemm(eintauch, 0.0, radius);
            let menge = if roh > QUELLE_CAP_VOL {
                cap_aktiv = true;
                QUELLE_CAP_VOL
            } else {
                roh
            };
            let flaeche = masche * masche * nass.len() as f64;
            let beitrag = menge / flaeche;
            for i in nass.iter() {
                karte.eta[*i] += beitrag;
                vorbeit.push((*i, beitrag));
            }
        }
        // 5) Facen-Mitnahme (gedeckelt pro Facette und Schritt) —
        //    u-Faceten links je Zelle, v-Faceten oberhalb je Zelle,
        //    je eine Rand-Facette mehr, damit das Fenster ringhaft ist.
        {
            let b = welt.body(koerper);
            let (vx, vz) = (b.lin.x as f64, b.lin.z as f64);
            let rand = radius / masche + 1.0;
            let sx = x / masche;
            let sz = z / masche;
            let zi0 = ((sz - rand).floor().max(0.0)) as usize;
            let zi1 = ((sz + rand).ceil().min(n as f64 - 1.0)) as usize;
            let xi0 = ((sx - rand).floor().max(0.0)) as usize;
            let xi1 = ((sx + rand).ceil().min(n as f64 - 1.0)) as usize;
            for zi in zi0..=zi1 {
                for xi in xi0..=xi1 + 1 {
                    let fu = zi * (n + 1) + xi;
                    let tl = if xi > 0 {
                        karte.tiefe[zi * n + xi - 1]
                    } else {
                        0.0
                    };
                    let tr = if xi < n {
                        karte.tiefe[zi * n + xi]
                    } else {
                        0.0
                    };
                    if tl > 0.0 && tr > 0.0 {
                        let soll = karte.u[fu] + (vx - karte.u[fu]) * MITNAHME;
                        let delta = klemm(soll - karte.u[fu], -MITNAHME_CAP, MITNAHME_CAP);
                        if soll - karte.u[fu] != delta {
                            cap_aktiv = true;
                        }
                        karte.u[fu] += delta;
                    }
                }
            }
            for xi in xi0..=xi1 {
                for zi in zi0..=zi1 + 1 {
                    let fv = xi * (n + 1) + zi;
                    let to = if zi > 0 {
                        karte.tiefe[(zi - 1) * n + xi]
                    } else {
                        0.0
                    };
                    let tu = if zi < n {
                        karte.tiefe[zi * n + xi]
                    } else {
                        0.0
                    };
                    if to > 0.0 && tu > 0.0 {
                        let soll = karte.v[fv] + (vz - karte.v[fv]) * MITNAHME;
                        let delta = klemm(soll - karte.v[fv], -MITNAHME_CAP, MITNAHME_CAP);
                        if soll - karte.v[fv] != delta {
                            cap_aktiv = true;
                        }
                        karte.v[fv] += delta;
                    }
                }
            }
        }
        welt.step();
        karte.schritt()?;
        let b = welt.body(koerper);
        spur.extend_from_slice(&[b.pos.x as f64, b.pos.y as f64, b.pos.z as f64]);
        // 6) Uferankunft lesen (Zeilen 1..=3, nasse Zellen): ufer_zeit
        // ist der erste Ueberschreit der Nachweisschwelle, ufer_max die
        // groesste je am Ufer gemessene Amplitude — Schiff und Watender
        // unterscheiden sich an der Menge, nicht am Nachweis.
        for zi in 1..=3usize.min(n - 1) {
            for xi in 0..n {
                let i = zi * n + xi;
                if karte.tiefe[i] > 0.0 {
                    let a = karte.eta[i].abs();
                    if a > ufer_max {
                        ufer_max = a;
                    }
                    if a > UFER_SCHWELLE && ufer_zeit.is_none() {
                        ufer_zeit = Some(karte.zeit);
                    }
                }
            }
        }
    }
    // Stempel vorn/hinten geteilt an der letzten Schiffszelle.
    let b = welt.body(koerper);
    let teilzelle = (b.pos.x as f64 / masche) as i64;
    let mut vorn = Vec::new();
    let mut hinten = Vec::new();
    for zi in 0..n {
        for xi in 0..n {
            if xi as i64 > teilzelle {
                vorn.push(karte.eta[zi * n + xi]);
            } else {
                hinten.push(karte.eta[zi * n + xi]);
            }
        }
    }
    let max_eta = karte.eta.iter().cloned().fold(0.0_f64, f64::max);
    let max_eta = karte
        .eta
        .iter()
        .fold(max_eta, |m, w| if w.abs() > m { w.abs() } else { m });
    Ok(KoppelErgebnis {
        zeit: karte.zeit,
        ufer_zeit,
        ufer_max,
        stempel_vorn: stempel(&vorn),
        stempel_hinten: stempel(&hinten),
        cap_aktiv,
        max_eta,
        end: [b.pos.x as f64, b.pos.y as f64, b.pos.z as f64],
        spur_stempel: stempel(&spur),
    })
}

// ─────────────────────────── Aufschlag ───────────────────────────

/// Ergebnis des Aufschlags: Durchtritts-Zeit und -Geschwindigkeit,
/// kinetische Energie, in den Loeser gegangener Quell-Impuls,
/// Cap-Meldung, Spritzwasser-Teilchenzahl, Wellenstempel und Endlage.
#[derive(Clone, Debug)]
pub struct AufschlagErgebnis {
    pub durchtritt_zeit: Option<f64>,
    pub durchtritt_v: f64,
    pub energie: f64,
    pub quell_impuls: f64,
    pub cap_aktiv: bool,
    pub teilchen: u64,
    pub wellen_stempel: u64,
    pub max_eta: f64,
    pub end: [f64; 3],
}

/// Der Aufschlag: eine Kugel faellt aus `hoehe` (ueber der stillen
/// Wasserlinie) ins Flachwasser-Blatt. Im Durchtrittsschritt wird die
/// kinetische Energie geteilt: bis `AUFSCHLAG_CAP` J werden als
/// Energie-bemessener eta-Krater in den Loeser gegeben (Amplitude
/// offen aus E = rho·g/2 · Σ eta² · Zellflaeche), der Rest zaehlt als
/// Spritzwasser `n = (E − Cap) / E_TEILCHEN`. Danach koppelt die
/// Kugel wie in Stufe 2 weiter.
#[allow(clippy::too_many_arguments)]
pub fn aufschlag(
    kanten: usize,
    masche: f64,
    tiefe_see: f64,
    anlauf: f64,
    masse: f64,
    radius: f64,
    hoehe: f64,
    start: (usize, usize),
    schritte: u64,
) -> Result<AufschlagErgebnis, String> {
    if !(masse.is_finite() && (0.01..=100_000.0).contains(&masse)) {
        return Err("schwimmen: Fallmasse muss zwischen 0.01 und 100000 kg liegen".into());
    }
    if !(hoehe.is_finite() && (0.0..=1000.0).contains(&hoehe)) {
        return Err("schwimmen: Fallhoehe muss zwischen 0 und 1000 Metern liegen".into());
    }
    // Dichte aus Masse und Kugelvolumen — Kugelvolumen 4/3·pi·r³.
    let volume = (4.0 / 3.0) * PI * radius * radius * radius;
    if volume <= 0.0 {
        return Err("schwimmen: Kugelvolumen nicht positiv".into());
    }
    let dichte = masse / volume;
    if !(50.0..=20000.0).contains(&dichte) {
        return Err(format!(
            "schwimmen: Aufschlag-Dichte {dichte:.1} kg/m3 ausserhalb 50..=20000"
        ));
    }
    let mut karte = FlachKarte::setze(kanten, masche, tiefe_see, anlauf)?;
    let n = kanten;
    if start.0 >= n || start.1 >= n {
        return Err(format!(
            "schwimmen: Startzelle ausserhalb des {n}x{n}-Blatts"
        ));
    }
    if karte.tiefe[start.1 * n + start.0] <= 0.0 {
        return Err("schwimmen: Aufschlag auf Land — da platscht nichts".into());
    }
    if schritte > SCHRITTE_MAX {
        return Err(format!(
            "schwimmen: {schritte} Schritte uebersteigen die Kappe von {SCHRITTE_MAX}"
        ));
    }
    let mut welt = World::new(WorldCfg::default());
    let koerper = welt.add(Body::sphere(
        glam::Vec3::new(
            (start.0 as f64 * masche) as f32,
            (radius + hoehe) as f32,
            (start.1 as f64 * masche) as f32,
        ),
        radius as f32,
        masse as f32,
    ));
    let dt = welt.cfg.fixed_dt as f64;
    let mut vorbeit: Vec<(usize, f64)> = Vec::new();
    let mut cap_aktiv = false;
    let mut durchtritt: Option<(f64, f64)> = None;
    let mut quell_impuls = 0.0_f64;
    let mut teilchen = 0_u64;
    let mut energie = 0.0_f64;
    let mut vor_bottom = radius + hoehe;
    let mut vor_eta = 0.0;
    for _schritt in 0..schritte {
        // Heber des Vorzugschritts zuruecknehmen (Verschiebung,
        // keine Haufung).
        for (i, beitrag) in vorbeit.iter() {
            karte.eta[*i] -= *beitrag;
        }
        vorbeit.clear();
        let b = welt.body(koerper);
        let (x, z) = (b.pos.x as f64, b.pos.z as f64);
        let bottom = b.pos.y as f64 - radius;
        let (_alle, nass, eta_mittel, tiefe_mittel) = ueberdeckte_zellen(&karte, x, z, radius);
        if durchtritt.is_none() && vor_bottom > vor_eta && bottom <= eta_mittel {
            // Durchtritt! Energie aus dem freien Fall dieses Schritts.
            let v = welt.body(koerper).lin.y.abs() as f64;
            let e = 0.5 * masse * v * v;
            energie = e;
            let e_quell = e.min(AUFSCHLAG_CAP);
            cap_aktiv = e > AUFSCHLAG_CAP;
            quell_impuls = e_quell;
            teilchen = ((e - e_quell) / E_TEILCHEN).floor().max(0.0) as u64;
            // eta-Krater: eigener 2.5-Maschen-Traeger (breiter als die
            // Koerperueberdeckung), nur nasse Zellen; Amplitude offen
            // aus der Energiebilanz E = rho·g/2 · Σ eta² · Zellflaeche.
            let sx = x / masche;
            let sz = z / masche;
            let zi0 = ((sz - 2.0).floor().max(0.0)) as usize;
            let zi1 = ((sz + 2.0).ceil().min(n as f64 - 1.0)) as usize;
            let xi0 = ((sx - 2.0).floor().max(0.0)) as usize;
            let xi1 = ((sx + 2.0).ceil().min(n as f64 - 1.0)) as usize;
            let mut traeger: Vec<(usize, f64)> = Vec::new();
            let mut sum_f2 = 0.0_f64;
            for zi in zi0..=zi1 {
                for xi in xi0..=xi1 {
                    let i = zi * n + xi;
                    if karte.tiefe[i] <= 0.0 {
                        continue;
                    }
                    let dx = xi as f64 - sx;
                    let dz = zi as f64 - sz;
                    let r2 = dx * dx + dz * dz;
                    if r2 < AUFSCHLAG_RADIUS2 {
                        let f = 1.0 - r2 / AUFSCHLAG_RADIUS2;
                        traeger.push((i, f));
                        sum_f2 += f * f;
                    }
                }
            }
            if sum_f2 > 0.0 {
                let amp = (2.0 * e_quell / (RHO_WASSER * G * masche * masche * sum_f2)).sqrt();
                for (i, f) in traeger.iter() {
                    karte.eta[*i] += amp * f;
                }
            }
            durchtritt = Some((karte.zeit + dt, v));
        }
        vor_bottom = bottom;
        vor_eta = eta_mittel;
        let (strom_x, strom_z) = facet_strom(&karte, x, z, radius);
        let v_anteil = koerper_kraefte(
            &mut welt,
            koerper,
            radius,
            dichte,
            eta_mittel,
            tiefe_mittel,
            strom_x,
            strom_z,
            0.0,
            dt,
        );
        if !nass.is_empty() && v_anteil > 0.0 && durchtritt.is_some() {
            let eintauch = eta_mittel - (welt.body(koerper).pos.y as f64 - radius);
            let roh = PI * radius * radius * klemm(eintauch, 0.0, radius);
            let menge = if roh > QUELLE_CAP_VOL {
                cap_aktiv = true;
                QUELLE_CAP_VOL
            } else {
                roh
            };
            let flaeche = masche * masche * nass.len() as f64;
            let beitrag = menge / flaeche;
            for i in nass.iter() {
                karte.eta[*i] += beitrag;
                vorbeit.push((*i, beitrag));
            }
        }
        welt.step();
        karte.schritt()?;
    }
    let b = welt.body(koerper);
    let max_eta = karte.eta.iter().fold(0.0_f64, |m, w| w.abs().max(m));
    Ok(AufschlagErgebnis {
        durchtritt_zeit: durchtritt.map(|(t, _)| t),
        durchtritt_v: durchtritt.map(|(_, v)| v).unwrap_or(0.0),
        energie,
        quell_impuls,
        cap_aktiv,
        teilchen,
        wellen_stempel: stempel(&karte.eta),
        max_eta,
        end: [b.pos.x as f64, b.pos.y as f64, b.pos.z as f64],
    })
}

// ──────────────────────────── Nässe ────────────────────────────

/// Die Datentür für M8: Benetzungsgrad 0..=1 eines Körpers an einer
/// Weltstelle über dem scrollenden Blatt, plus der lokale Schaumwert
/// (5a-Abtaster) — die Fütterung, die M8 später abholt.
#[allow(clippy::too_many_arguments)]
pub fn benetzung(
    kanten: usize,
    laenge: f64,
    wind: (f64, f64),
    staerke: f64,
    samen: u64,
    schub: f64,
    zeit: f64,
    x: f64,
    z: f64,
    y: f64,
    tragmass: f64,
    schwelle: f64,
) -> Result<(f64, f64, f64), String> {
    if !(tragmass.is_finite() && (0.05..=10.0).contains(&tragmass)) {
        return Err("schwimmen: Tragmass muss zwischen 0.05 und 10 Metern liegen".into());
    }
    if !(schwelle.is_finite() && (0.0..=10.0).contains(&schwelle)) {
        return Err("schwimmen: Schaum-Schwelle muss zwischen 0 und 10 liegen".into());
    }
    if !(x.is_finite()
        && z.is_finite()
        && y.is_finite()
        && x.abs() <= POS_MAX
        && z.abs() <= POS_MAX)
    {
        return Err(format!("schwimmen: Weltstelle jenseits von {POS_MAX} m"));
    }
    let feld = spektral_kachel(kanten, laenge, wind.0, wind.1, staerke, samen, zeit)?;
    let (s_x, s_z) = schiebung(wind.0, wind.1, schub, zeit)?;
    let hoehe = see_abtasten(&feld, kanten, laenge, s_x, s_z, x, z)?;
    let benetzt = klemm((hoehe - (y - tragmass)) / (2.0 * tragmass), 0.0, 1.0);
    let (dx, dz) = verschiebung_felder(kanten, laenge, wind.0, wind.1, staerke, samen, zeit)?;
    let schaum = schaum_feld(&dx, &dz, kanten, laenge, schwelle)?;
    let schaum_f32: Vec<f32> = schaum.iter().map(|w| *w as f32).collect();
    let am_koerper = schaum_abtasten_f32(
        &schaum_f32,
        kanten,
        laenge as f32,
        s_x as f32,
        s_z as f32,
        x as f32,
        z as f32,
    )?;
    Ok((benetzt, am_koerper as f64, hoehe))
}

// ────────────────────────────── Plug-in ──────────────────────────────

/// Kennung des Schwimm-Plug-ins (Naht `schwimmen.`).
pub fn schwimmen_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-schwimmen".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "schwimmen.".into(),
        summary: "Physik-Kopplung in zwei Stufen: Koerper lesen den FFT-Seegang \
                  (linearer Hub, Windschiebung, gesaettigter Widerstand) und \
                  schwimmen im Flachwasserloeser (Verdraengungs-Quellen mit Cap, \
                  Facen-Mitnahme, Bugwelle mit Uferankunft, Aufschlag mit \
                  Energiebilanz) — re-physics-Takt unveraendert, Kopplung \
                  ausserhalb, Zwilling laeuft bitgleich"
            .into(),
    }
}

/// Das Plug-in haengt die vier Schwimm-Türen an die Registry —
/// zustandslos wie das Meer: jeder Aufruf backt seine Welt selbst.
pub struct SchwimmPlugin {
    desc: PluginDescriptor,
}

impl SchwimmPlugin {
    pub fn new() -> Self {
        Self {
            desc: schwimmen_descriptor(),
        }
    }
}

impl Default for SchwimmPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for SchwimmPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_schwimmen_tools(&mut seam);
        Ok(())
    }
}

// ────────────────────────────── Türen ──────────────────────────────

fn samen_aus(args: &Value) -> Result<u64, String> {
    match args.get("samen") {
        None => Ok(0x5ea1),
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

fn wind_aus(args: &Value) -> Result<(f64, f64), String> {
    let wx = zahl(args, "wind_x", 10.0)?;
    let wz = zahl(args, "wind_z", 0.0)?;
    if !(wx.is_finite() && wz.is_finite() && wx.abs() <= 60.0 && wz.abs() <= 60.0) {
        return Err("schwimmen: Wind betragsmaessig bis 60 m/s".into());
    }
    Ok((wx, wz))
}

fn kachel_kanten(args: &Value) -> Result<usize, String> {
    let k = ganzzahl(args, "kanten", 32)?;
    if !(2..=64).contains(&k) || (k & (k - 1)) != 0 {
        return Err("schwimmen: Kantenlaenge muss Zweierpotenz 2..=64 sein".into());
    }
    Ok(k as usize)
}

fn laenge_aus(args: &Value) -> Result<f64, String> {
    let l = zahl(args, "laenge", 200.0)?;
    if !(l.is_finite() && (10.0..=4096.0).contains(&l)) {
        return Err("schwimmen: Kachel-laenge muss zwischen 10 und 4096 Metern liegen".into());
    }
    Ok(l)
}

fn staerke_aus(args: &Value) -> Result<f64, String> {
    let s = zahl(args, "staerke", 1.0)?;
    if !(s.is_finite() && (0.0..=100.0).contains(&s)) {
        return Err("schwimmen: Staerke muss zwischen 0 und 100 liegen".into());
    }
    Ok(s)
}

fn schub_aus(args: &Value) -> Result<f64, String> {
    let s = zahl(args, "schub", 0.0)?;
    if !(s.is_finite() && (0.0..=60.0).contains(&s)) {
        return Err("schwimmen: Schub muss zwischen 0 und 60 m/s liegen".into());
    }
    Ok(s)
}

fn koerper_aus(args: &Value) -> Result<(f64, f64), String> {
    let dichte = zahl(args, "dichte", 500.0)?;
    let radius = zahl(args, "radius", 1.0)?;
    if !(dichte.is_finite() && (50.0..=20000.0).contains(&dichte)) {
        return Err("schwimmen: Koerper-dichte muss zwischen 50 und 20000 kg/m3 liegen".into());
    }
    if !(radius.is_finite() && (0.05..=10.0).contains(&radius)) {
        return Err("schwimmen: Koerper-radius muss zwischen 0.05 und 10 Metern liegen".into());
    }
    Ok((dichte, radius))
}

fn schritte_aus(args: &Value, vorgabe: i64) -> Result<u64, String> {
    let s = ganzzahl(args, "schritte", vorgabe)?;
    if s < 0 || s as u64 > SCHRITTE_MAX {
        return Err(format!(
            "Parameter 'schritte' muss zwischen 0 und {SCHRITTE_MAX} liegen"
        ));
    }
    Ok(s as u64)
}

/// Haengt die vier Schwimm-Türen an die Naht.
pub fn register_schwimmen_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "schwimmen.auftrieb",
            "Stufe 1 (Kiste 5c): eine Kugel schwimmt auf dem scrollenden FFT-Seegang — die See liest nur, der Koerper fuehlt linearen Hub (rho_wasser/rho_koerper · g · Eintauchanteil), Winddrift (wind · 0.02) und gesaettigten Widerstand; Parameter wie bei `meer.strom` ('kanten'/'laenge'/'wind_x'/'wind_z'/'staerke'/'samen'/'schub') plus 'start_x'/'start_y'/'start_z' Meter, 'radius' 0.05..=10 m, 'dichte' 50..=20000 kg/m3 Vorgabe 500, 'schritte' 0..=4096 Vorgabe 600; meldet gleichlage (vorzeichenbehafteter Mittelwert ueber die letzten 600 Schritte — lineares Gleichgewicht ist r·(2·rho/rho_w − 1)), mittlere_drift, spur_stempel und end — zweimal gleiche Parameter, zweimal bitgleiche Spur",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "schub": { "typ": "number" },
                "start_x": { "typ": "number" },
                "start_y": { "typ": "number" },
                "start_z": { "typ": "number" },
                "radius": { "typ": "number" },
                "dichte": { "typ": "number" },
                "schritte": { "typ": "number" }
            } }),
        ),
        |args| {
            let kanten = kachel_kanten(&args)?;
            let laenge = laenge_aus(&args)?;
            let wind = wind_aus(&args)?;
            let staerke = staerke_aus(&args)?;
            let samen = samen_aus(&args)?;
            let schub = schub_aus(&args)?;
            let (dichte, radius) = koerper_aus(&args)?;
            let start = (
                zahl(&args, "start_x", 0.0)?,
                zahl(&args, "start_y", 0.0)?,
                zahl(&args, "start_z", 0.0)?,
            );
            let schritte = schritte_aus(&args, 600)?;
            let e = see_schwimmen(
                kanten, laenge, wind, staerke, samen, schub, start, radius, dichte, schritte,
            )?;
            Ok(json!({
                "gleichlage": e.gleichlage,
                "mittlere_drift": e.mittlere_drift,
                "spur_stempel": hex16(e.spur_stempel),
                "spur_punkte": e.spur.len() / 3,
                "end": e.end,
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "schwimmen.koppel",
            "Stufe 2 (Kiste 5c): das Schiff im Flachwasserloeser — Bett wie bei `meer.flachwasser` ('kanten' Zweierpotenz 8..=64, 'masche', 'tiefe_see', 'anlauf'), Koerper ('radius', 'dichte'), Startzelle 'quell_x'/'quell_z' (Zellen, Vorgabe 8/24), Zug 'zug' m/s Zielgeschwindigkeit +x (0 = treiben) bis 'fahr_bis' Meter (0 = bis vier Maschen vors Wandziel), 'schritte' 0..=4096 Vorgabe 1200; Verdraengung wird als eta-Heber eingetragen (Cap 0.5 m3/Schritt), Facen-Mitnahme gedeckelt (0.25 m/s je Facette) — Ueberschreitungen melden cap_aktiv; gemeldet: ufer_zeit (erster Moment mit |eta| > 0.03 m in den Uferreihen 1..=3) und ufer_max (groesste Uferamplitude), wellen_stempel vorn/hinten (an der letzten Schiffszelle geteilt), max_eta, end und spur_stempel — Bugwelle und Schleppe erreichen nachweislich das Ufer",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "masche": { "typ": "number" },
                "tiefe_see": { "typ": "number" },
                "anlauf": { "typ": "number" },
                "radius": { "typ": "number" },
                "dichte": { "typ": "number" },
                "quell_x": { "typ": "number" },
                "quell_z": { "typ": "number" },
                "zug": { "typ": "number" },
                "fahr_bis": { "typ": "number" },
                "schritte": { "typ": "number" }
            } }),
        ),
        |args| {
            let kanten = flach_kanten(&args)?;
            let masche = zahl(&args, "masche", 2.0)?;
            let tiefe_see = zahl(&args, "tiefe_see", 8.0)?;
            let anlauf = zahl(&args, "anlauf", 400.0)?;
            let (dichte, radius) = koerper_aus(&args)?;
            let qx = ganzzahl(&args, "quell_x", 8)?;
            let qz = ganzzahl(&args, "quell_z", 24)?;
            if qx < 0 || qz < 0 {
                return Err("schwimmen: Startzelle negativ".into());
            }
            let zug = zahl(&args, "zug", 4.0)?;
            let fahr_bis = zahl(&args, "fahr_bis", 0.0)?;
            let schritte = schritte_aus(&args, 1200)?;
            let e = koppel_schiff(
                kanten,
                masche,
                tiefe_see,
                anlauf,
                radius,
                dichte,
                (qx as usize, qz as usize),
                zug,
                fahr_bis,
                schritte,
            )?;
            Ok(json!({
                "zeit": e.zeit,
                "ufer_zeit": e.ufer_zeit,
                "ufer_max": e.ufer_max,
                "wellen_stempel_vorn": hex16(e.stempel_vorn),
                "wellen_stempel_hinten": hex16(e.stempel_hinten),
                "cap_aktiv": e.cap_aktiv,
                "max_eta": e.max_eta,
                "end": e.end,
                "spur_stempel": hex16(e.spur_stempel),
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "schwimmen.aufschlag",
            "Der Aufschlag (Kiste 5c): Kugel faellt aus 'hoehe' Metern (ueber der stillen Linie, 0..=1000) mit 'masse' kg und 'radius' m ins Flachwasser-Blatt (Bett wie `meer.flachwasser`, Startzelle 'quell_x'/'quell_z', 'schritte' 0..=4096 Vorgabe 900); im Durchtrittsschritt teilt sich die kinetische Energie: bis 2000 J werden als Energie-bemessener eta-Krater in den Loeser gegeben (Amplitude offen aus rho·g/2·Σeta²·Flaeche = E), der Rest zaehlt als Spritzwasser (20 J je Teilchen — die Teilchen selbst legt M8); meldet durchtritt_zeit/-v, energie, quell_impuls, cap_aktiv, teilchen, wellen_stempel, max_eta und end. Mit 'loeser' auf false sagt die Tuer ehrlich ab: ohne Loeser bleibt die See starr",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "masche": { "typ": "number" },
                "tiefe_see": { "typ": "number" },
                "anlauf": { "typ": "number" },
                "masse": { "typ": "number" },
                "radius": { "typ": "number" },
                "hoehe": { "typ": "number" },
                "quell_x": { "typ": "number" },
                "quell_z": { "typ": "number" },
                "schritte": { "typ": "number" },
                "loeser": { "typ": "boolean" }
            } }),
        ),
        |args| {
            let loeser = match args.get("loeser") {
                None => true,
                Some(v) => v.as_bool().ok_or("Parameter 'loeser' kein Boolean")?,
            };
            if !loeser {
                return Err(
                    "schwimmen: Aufschlag ohne Loeser — die See bleibt starr, Absage statt Platscher"
                        .into(),
                );
            }
            let kanten = flach_kanten(&args)?;
            let masche = zahl(&args, "masche", 2.0)?;
            let tiefe_see = zahl(&args, "tiefe_see", 8.0)?;
            let anlauf = zahl(&args, "anlauf", 400.0)?;
            let masse = zahl(&args, "masse", 80.0)?;
            let radius = zahl(&args, "radius", 0.3)?;
            let hoehe = zahl(&args, "hoehe", 2.0)?;
            let qx = ganzzahl(&args, "quell_x", 16)?;
            let qz = ganzzahl(&args, "quell_z", 24)?;
            if qx < 0 || qz < 0 {
                return Err("schwimmen: Startzelle negativ".into());
            }
            let schritte = schritte_aus(&args, 900)?;
            let e = aufschlag(
                kanten,
                masche,
                tiefe_see,
                anlauf,
                masse,
                radius,
                hoehe,
                (qx as usize, qz as usize),
                schritte,
            )?;
            Ok(json!({
                "durchtritt_zeit": e.durchtritt_zeit,
                "durchtritt_v": e.durchtritt_v,
                "energie": e.energie,
                "quell_impuls": e.quell_impuls,
                "cap_aktiv": e.cap_aktiv,
                "teilchen": e.teilchen,
                "wellen_stempel": hex16(e.wellen_stempel),
                "max_eta": e.max_eta,
                "end": e.end,
            }))
        },
    );
    seam.register(
        ToolSpec::new(
            "schwimmen.naesse",
            "Die Naess-Tür für M8 (Kiste 5c): ließt an einer Weltstelle ('x'/'z' Meter, 'y' die Koerperhoehe, 'tragmass' halbe Tauchtiefe des Koerpers 0.05..=10 m) den Benetzungsgrad 0..=1 des scrollenden Blatts ('kanten'/'laenge'/'wind_x'/'wind_z'/'staerke'/'samen'/'schub'/'zeit' wie bei `meer.strom`) und den lokalen Schaumwert des 5a-Abtasters ueber 'schwelle' (Vorgabe 0.3) — meldet benetzung, schaum_an_koerper und hoehe; reine Datentür: M8 holt Gischt und Naessmaterial spaeter selbst ab",
            json!({ "typ": "object", "felder": {
                "kanten": { "typ": "number" },
                "laenge": { "typ": "number" },
                "wind_x": { "typ": "number" },
                "wind_z": { "typ": "number" },
                "staerke": { "typ": "number" },
                "samen": {},
                "schub": { "typ": "number" },
                "zeit": { "typ": "number" },
                "x": { "typ": "number" },
                "z": { "typ": "number" },
                "y": { "typ": "number" },
                "tragmass": { "typ": "number" },
                "schwelle": { "typ": "number" }
            } }),
        ),
        |args| {
            let kanten = kachel_kanten(&args)?;
            let laenge = laenge_aus(&args)?;
            let wind = wind_aus(&args)?;
            let staerke = staerke_aus(&args)?;
            let samen = samen_aus(&args)?;
            let schub = schub_aus(&args)?;
            let zeit = zahl(&args, "zeit", 0.0)?;
            if !(zeit.is_finite() && (0.0..=100_000.0).contains(&zeit)) {
                return Err("schwimmen: Zeit zwischen 0 und 100000 Sekunden".into());
            }
            let x = zahl(&args, "x", 0.0)?;
            let z = zahl(&args, "z", 0.0)?;
            let y = zahl(&args, "y", 0.0)?;
            let tragmass = zahl(&args, "tragmass", 0.5)?;
            let schwelle = zahl(&args, "schwelle", 0.3)?;
            let (benetzt, schaum, hoehe) = benetzung(
                kanten, laenge, wind, staerke, samen, schub, zeit, x, z, y, tragmass, schwelle,
            )?;
            Ok(json!({
                "benetzung": benetzt,
                "schaum_an_koerper": schaum,
                "hoehe": hoehe,
            }))
        },
    );
}

/// Flachwasser-Kantenlaenge: Zweierpotenz 8..=64 (Loeser-Konvention).
fn flach_kanten(args: &Value) -> Result<usize, String> {
    let k = ganzzahl(args, "kanten", 32)?;
    if !(8..=64).contains(&k) || (k & (k - 1)) != 0 {
        return Err("schwimmen: Kantenlaenge muss Zweierpotenz 8..=64 sein".into());
    }
    Ok(k as usize)
}

// ────────────────────────────── Tests ──────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    type KoppelPara = (
        usize,
        f64,
        f64,
        f64,
        f64,
        f64,
        (usize, usize),
        f64,
        f64,
        u64,
    );

    fn gold_para_koppel() -> KoppelPara {
        // Beweissaeglung Schleppen: 32er Blatt, Masche 2 m, See 8 m,
        // sanfter Strandlauf 400 m; Schiff r=0.8, Dichte 500, Start
        // (8|24), Zug 4 m/s, 1200 Schritte (20 s).
        (32, 2.0, 8.0, 400.0, 0.8, 500.0, (8, 24), 4.0, 0.0, 1200)
    }

    fn gold_para_aufschlag() -> (usize, f64, f64, f64, f64, f64, f64, (usize, usize), u64) {
        // Goldplumps: 80 kg, r=0.3, aus 2 m auf dieselbe Rinne,
        // Start (16|24), 900 Schritte.
        (32, 2.0, 8.0, 400.0, 80.0, 0.3, 2.0, (16, 24), 900)
    }

    #[test]
    fn ruhe_gleichlage_haelt_ihr_gesetz() {
        // Ruhige See (Wind 10, Staerke 0 — Hausgesetz: ohne Wind keine
        // Kachel), Kugel r=1, Dichte 500.
        // Lineares Hubgesetz: Gleichgewicht bei Eintauch s = 2r·rho/rho_w
        // = 1 m — die Mitte sitzt exakt auf der Wasserlinie, darum ist
        // die vorzeichenbehaftete Gleichlage (Mittel der letzten 600
        // Schritte, ~15 Wipp-Perioden) innerhalb 1e-3 m bei null.
        let e = see_schwimmen(
            16,
            200.0,
            (10.0, 0.0),
            0.0,
            0x5ea1,
            0.0,
            (0.0, 1.0, 0.0),
            1.0,
            500.0,
            1800,
        )
        .unwrap();
        assert!(
            e.gleichlage.abs() <= 1e-3,
            "Gleichlage muss beim linearen Gesetz null sein: {}",
            e.gleichlage
        );
        // Determinismus: gleicher Same, zweimal bitgleiche Spur.
        let z = see_schwimmen(
            16,
            200.0,
            (10.0, 0.0),
            0.0,
            0x5ea1,
            0.0,
            (0.0, 1.0, 0.0),
            1.0,
            500.0,
            1800,
        )
        .unwrap();
        assert_eq!(e.spur, z.spur);
        assert_eq!(e.spur_stempel, z.spur_stempel);
    }

    #[test]
    fn seegang_traegt_die_drift_des_windes() {
        // Wind (10,0) => Strom 0.2 m/s. Der gesaettigte Widerstand
        // zieht die Bahngeschwindigkeit gegen den Strom — ohne jede
        // Welt-Daempfung muss die mittlere Drift bei 0.2 +-10 % landen.
        let e = see_schwimmen(
            32,
            256.0,
            (10.0, 0.0),
            8.0,
            0x5ea1,
            0.0,
            (0.0, 1.0, 0.0),
            1.0,
            500.0,
            1800,
        )
        .unwrap();
        assert!(
            (e.mittlere_drift - 0.2).abs() <= 0.02,
            "Drift {}/0.2 m/s",
            e.mittlere_drift
        );
    }

    #[test]
    fn bugwelle_erreicht_das_ufer() {
        let (kanten, masche, tiefe_see, anlauf, radius, dichte, start, zug, fahr_bis, schritte) =
            gold_para_koppel();
        let e = koppel_schiff(
            kanten, masche, tiefe_see, anlauf, radius, dichte, start, zug, fahr_bis, schritte,
        )
        .unwrap();
        assert!(e.ufer_zeit.is_some(), "die Bugwelle muss am Ufer ankommen");
        // Massgeblich ist die Amplitude (die Rampe schickt immer eine
        // ~0.03-m-Anfangsanpassung): Messlauf 0.32 m — zehnfach ueber
        // der Wat-Runzel. Ehrliche Schranke vor dem Lauf: > 0.1 m.
        assert!(
            e.ufer_max > 0.1,
            "eine Schiffswelle erreicht das Ufer mit Wucht: ufer_max {}",
            e.ufer_max
        );
        assert!(e.max_eta > 0.0);
        // Vorn und hinten sind verschiedene Felder (Bugwelle vs. Schleppe).
        assert_ne!(e.stempel_vorn, e.stempel_hinten);
        // Zwilling: zweimal derselbe Lauf, bitgleich.
        let z = koppel_schiff(
            kanten, masche, tiefe_see, anlauf, radius, dichte, start, zug, fahr_bis, schritte,
        )
        .unwrap();
        assert_eq!(e.end, z.end);
        assert_eq!(e.spur_stempel, z.spur_stempel);
        assert_eq!(e.stempel_vorn, z.stempel_vorn);
        assert_eq!(e.ufer_zeit, z.ufer_zeit);
    }

    #[test]
    fn waten_macht_nur_runzeln() {
        // Watender: kleiner Koerper (r=0.25) in der flaechen Rampe
        // (Zeile 6: Tiefe 0.24 m), langsamer Zug 0.5 m/s. Ehrliche
        // Obergrenze vor dem Lauf: Verdraengung <= pi·r²·r = 0.049 m³,
        // verteilt ueber >= 1 nasse Zelle a 4 m² => Heber <= 0.0125 m;
        // mit Mitnahme-Roetel bleibt max eta unter 0.05 m (fuenffache
        // Marge). Am Ufer gilt die Amplitude, nicht die Ankunftszeit:
        // die flache Rampe schickt bei jedem Lauf eine gemeinsame
        // Anfangsanpassung (~0.03 m) vors Ufer — der Nachweis liegt
        // darin, dass die Runzel (Messlauf: 0.031 m) kaum ueber diese
        // Anpassung hinauskommt, waehrend das Schiff zehnfache
        // Amplitude (Messlauf: 0.32 m) zeigt. Schranke: ufer_max < 0.05.
        let nacher =
            koppel_schiff(32, 2.0, 8.0, 400.0, 0.25, 500.0, (8, 6), 0.5, 20.0, 2400).unwrap();
        assert!(
            nacher.max_eta < 0.05,
            "Waten darf keine Welle sein: max_eta {}",
            nacher.max_eta
        );
        assert!(
            nacher.ufer_max < 0.05,
            "die Runzel darf am Ufer keine Wucht haben: ufer_max {}",
            nacher.ufer_max
        );
    }

    #[test]
    fn aufschlag_teilt_seine_energie() {
        let (kanten, masche, tiefe_see, anlauf, masse, radius, hoehe, start, schritte) =
            gold_para_aufschlag();
        let e = aufschlag(
            kanten, masche, tiefe_see, anlauf, masse, radius, hoehe, start, schritte,
        )
        .unwrap();
        assert!(e.durchtritt_zeit.is_some());
        // Freier Fall aus 2 m: v = sqrt(2·9.81·2) minus halber
        // Euler-Stufe — 5.8..6.3 m/s. E = 0.5·80·v² liegt unter dem
        // Cap (2000 J), also: volle Quelle, null Teilchen.
        assert!(
            (5.8..=6.3).contains(&e.durchtritt_v),
            "v = {}",
            e.durchtritt_v
        );
        assert!(!e.cap_aktiv);
        assert_eq!(e.quell_impuls, e.energie);
        assert_eq!(e.teilchen, 0);
        assert!(e.max_eta > 0.01, "der Krater muss Wellen schlagen");
    }

    #[test]
    fn aufschlag_cap_haelt_bei_500_m() {
        let e = aufschlag(32, 2.0, 8.0, 400.0, 80.0, 0.3, 500.0, (16, 24), 1800).unwrap();
        assert!(e.cap_aktiv);
        assert_eq!(e.quell_impuls, AUFSCHLAG_CAP);
        // Teilchenzahl = (E − Cap)/20 J, bodenlos aber gemeldet.
        let erwartet = ((e.energie - AUFSCHLAG_CAP) / E_TEILCHEN).floor() as u64;
        assert_eq!(e.teilchen, erwartet);
        assert!(e.energie > 300_000.0, "500 m Fall: E = {}", e.energie);
    }

    #[test]
    fn ohne_loeser_bleibt_die_see_starr() {
        let ctx = welt("k5c-starr");
        let err = ctx
            .call("schwimmen.aufschlag", json!({ "loeser": false }))
            .unwrap_err();
        assert!(err.contains("starr"), "Absagetext: {err}");
    }

    #[test]
    fn hueeter_wehren_unfug() {
        assert!(see_schwimmen(
            16,
            200.0,
            (10.0, 0.0),
            1.0,
            0,
            0.0,
            (0.0, 0.0, 0.0),
            1.0,
            5.0,
            10
        )
        .is_err()); // Dichte zu duenn
        assert!(see_schwimmen(
            16,
            200.0,
            (10.0, 0.0),
            1.0,
            0,
            0.0,
            (0.0, 0.0, 0.0),
            0.01,
            500.0,
            10
        )
        .is_err()); // Radius zu klein
        assert!(see_schwimmen(
            16,
            200.0,
            (10.0, 0.0),
            1.0,
            0,
            0.0,
            (0.0, 0.0, 0.0),
            1.0,
            500.0,
            SCHRITTE_MAX + 1
        )
        .is_err()); // Kappe
        assert!(see_schwimmen(
            3,
            200.0,
            (10.0, 0.0),
            1.0,
            0,
            0.0,
            (0.0, 0.0, 0.0),
            1.0,
            500.0,
            10
        )
        .is_err()); // keine Zweierpotenz
                    // Schiff im Trockenen: Kielfreiraum-Waechter.
        assert!(koppel_schiff(32, 2.0, 8.0, 400.0, 1.0, 500.0, (16, 0), 4.0, 0.0, 10).is_err());
        // Aufschlag auf Land.
        assert!(aufschlag(32, 2.0, 8.0, 400.0, 80.0, 0.3, 2.0, (16, 0), 10).is_err());
        // Dichte aus Masse und Volumen (80 kg / 4/3·pi·0.3³ ≈ 707) traegt.
        assert!(aufschlag(32, 2.0, 8.0, 400.0, 80.0, 0.3, 2.0, (16, 24), 10).is_ok());
    }

    #[test]
    fn tueren_melden_wie_der_kern() {
        let ctx = welt("k5c-paritaet");
        // Auftrieb: Tuer == Kern.
        let auf = ctx
            .call(
                "schwimmen.auftrieb",
                json!({ "kanten": 16, "laenge": 200.0, "wind_x": 10.0, "wind_z": 0.0,
                        "staerke": 0.0, "schritte": 900 }),
            )
            .unwrap();
        let kern = see_schwimmen(
            16,
            200.0,
            (10.0, 0.0),
            0.0,
            0x5ea1,
            0.0,
            (0.0, 0.0, 0.0),
            1.0,
            500.0,
            900,
        )
        .unwrap();
        assert_eq!(
            auf["spur_stempel"].as_str().unwrap(),
            hex16(kern.spur_stempel)
        );
        assert_eq!(auf["gleichlage"].as_f64().unwrap(), kern.gleichlage);
        // Koppel: Tuer == Kern.
        let kop = ctx
            .call("schwimmen.koppel", json!({ "schritte": 600 }))
            .unwrap();
        let kern2 = koppel_schiff(32, 2.0, 8.0, 400.0, 1.0, 500.0, (8, 24), 4.0, 0.0, 600).unwrap();
        assert_eq!(
            kop["wellen_stempel_vorn"].as_str().unwrap(),
            hex16(kern2.stempel_vorn)
        );
        assert_eq!(kop["cap_aktiv"].as_bool().unwrap(), kern2.cap_aktiv);
        // Aufschlag: Tuer == Kern.
        let auf2 = ctx
            .call("schwimmen.aufschlag", json!({ "schritte": 600 }))
            .unwrap();
        let kern3 = aufschlag(32, 2.0, 8.0, 400.0, 80.0, 0.3, 2.0, (16, 24), 600).unwrap();
        assert_eq!(
            auf2["wellen_stempel"].as_str().unwrap(),
            hex16(kern3.wellen_stempel)
        );
        assert_eq!(auf2["quell_impuls"].as_f64().unwrap(), kern3.quell_impuls);
        // Naesse: Tuer == Kern.
        let naess = ctx
            .call(
                "schwimmen.naesse",
                json!({ "kanten": 32, "laenge": 256.0, "staerke": 8.0, "x": 48.0, "z": 32.0, "y": 0.2 }),
            )
            .unwrap();
        let (b, s, h) = benetzung(
            32,
            256.0,
            (10.0, 0.0),
            8.0,
            0x5ea1,
            0.0,
            0.0,
            48.0,
            32.0,
            0.2,
            0.5,
            0.3,
        )
        .unwrap();
        assert_eq!(naess["benetzung"].as_f64().unwrap(), b);
        assert_eq!(naess["schaum_an_koerper"].as_f64().unwrap(), s);
        assert_eq!(naess["hoehe"].as_f64().unwrap(), h);
    }

    #[test]
    fn goldstempel_kiste_5c_haelt() {
        let e = see_schwimmen(
            32,
            256.0,
            (10.0, 0.0),
            8.0,
            0x5ea1,
            0.0,
            (0.0, 1.0, 0.0),
            1.0,
            500.0,
            1800,
        )
        .unwrap();
        assert_eq!(hex16(e.spur_stempel), GOLD_STEMPEL_DRIFT);
        let (kanten, masche, tiefe_see, anlauf, radius, dichte, start, zug, fahr_bis, schritte) =
            gold_para_koppel();
        let k = koppel_schiff(
            kanten, masche, tiefe_see, anlauf, radius, dichte, start, zug, fahr_bis, schritte,
        )
        .unwrap();
        assert_eq!(hex16(k.stempel_vorn), GOLD_STEMPEL_VORN);
        assert_eq!(hex16(k.stempel_hinten), GOLD_STEMPEL_HINTEN);
        let a = aufschlag(32, 2.0, 8.0, 400.0, 80.0, 0.3, 2.0, (16, 24), 900).unwrap();
        assert_eq!(hex16(a.wellen_stempel), GOLD_STEMPEL_AUFSCHLAG);
    }

    // Nach dem ersten echten Lauf gemessen (2026-12-12): wer diese
    // Zahlen aendert, aendert den Beweislauf.
    const GOLD_STEMPEL_DRIFT: &str = "d9444519618ed2ad";
    const GOLD_STEMPEL_VORN: &str = "d8e6d09bf29b33ea";
    const GOLD_STEMPEL_HINTEN: &str = "886ae90338c33605";
    const GOLD_STEMPEL_AUFSCHLAG: &str = "5bca12006fe2a00f";

    fn welt(name: &str) -> crate::EditorContext {
        let ordner =
            std::env::temp_dir().join(format!("re-schwimmen-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    #[test]
    fn auftrieb_null_schritte_ist_ruhe() {
        // 0 Schritte ist dokumentiertes Ruhen — keine Panik, Endlage ist
        // Anfangslage, leere Spur (Sicherheitsphase 2026-12-13).
        let ctx = welt("null-takt");
        let r = ctx
            .call(
                "schwimmen.auftrieb",
                json!({ "schritte": 0, "start_x": 12.0, "start_y": 0.5, "start_z": -30.0 }),
            )
            .unwrap();
        assert_eq!(r["spur_punkte"], json!(0));
        assert_eq!(r["end"], json!([12.0, 0.5, -30.0]));
        assert_eq!(r["gleichlage"], json!(0.0));
        assert_eq!(r["mittlere_drift"], json!(0.0));
    }
}
