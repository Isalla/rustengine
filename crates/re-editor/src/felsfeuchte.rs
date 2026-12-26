//! M17 Kiste 3 — Kopplung Wetter: der Regen netzt die Felsmatte, der
//! Wind trocknet sie aus.
//!
//! Die zweite Tür der Kopplung (nach [`crate::duenst`] am Wasser): eine
//! Feuchte-Matte auf einem Raster in Weltmetern, die genau zwei Dinge
//! kennt. Regen aus der Wetterkarte — [`wetter::regen`] misst je Takt
//! und Zelle, wie tief der Druck unter der Regen-Schwelle liegt, und
//! hebt die Feuchte um diesen Anteil der vollen Ergiebigkeit. Und der
//! Wind aus dem [`SzenenWind`]-Feld — je m/s an der Zelle zieht er eine
//! feste Spur Feuchte aus der Matte. Beides klemmt bei 0 und 1; eine
//! staubtrockene Zelle bleibt unter jedem Wind bitgenau bei exakt 0.0,
//! eine gesättigte unter jedem Regen bei exakt 1.0.
//!
//! Seit M17-B3 auch drin: [`entwaessern`] — die Hang-Entwässerung, die
//! dem Relief folgt (Kopf = Geländehöhe + Feuchte, 4-Nachbarn-Fluss im
//! Jacobi-Schritt), und als Verbraucher der Szenen-Eingang `feuchte`
//! im Materialgraph, den die Matte über [`FelsMatte::blatt`] zapft.
//! Seit der M14-Folge-Box zapft die Matte auch den Körper:
//! [`abstreifen`] hebt die Zellen im Tropfschatten eines nassen
//! Körpers um die Benetzung, die der unveränderte
//! `schwimmen::benetzung`-Kern meldet — die Verbraucherseite der
//! Nässe-Speisung, verbraucherseitig so stumpf wie der Regen.
//! Headless und deterministisch wie die Kerne: nur `+ - * /` und
//! `sqrt`; Tore in `tests/felsfeuchte.rs`.

use crate::wetter::{self, Rahmen, Zelle};
use crate::windfeld::SzenenWind;

/// Bauvorschrift der Matte.
#[derive(Clone, Copy, Debug)]
pub struct FelsCfg {
    /// Feuchte-Zuwachs je Sekunde vollen Regens (Volllast-Zufluss).
    pub eintrag: f64,
    /// Feuchte-Abtrag je Sekunde und je m/s Wind an der Zelle.
    pub verdunstung: f64,
}

/// Bauvorschrift des Körper-Tropfs (M14-Folge-Box): ein nasser Körper,
/// der über die Matte geht, gibt sein Wasser stumpf ab — Anteil mal
/// Volllast mal Takt, gequetscht auf 0..=1. Dieselbe stumpfe
/// Volllast-Regel wie der Regen; keine Benetzbarkeit, keine Kapillar-
/// kraft, kein Nachlauf — die Erfindung einer zweiten Physik ist
/// gerade nicht die Aufgabe des Verbrauchers.
#[derive(Clone, Copy, Debug)]
pub struct TropfCfg {
    /// Feuchte-Zuwachs je Sekunde bei voller Benetzung (Volllast).
    pub antrag: f64,
    /// Halbmesser des Tropfschattens in Weltmetern (> 0); jede Zelle,
    /// deren Mittelpunkt darin liegt, wird angefasst.
    pub radius: f64,
}

/// Die Feuchte-Matte: ein quadratisches Raster über Weltmetern, eine
/// Feuchte 0..=1 je Zelle (Zeilenmajor, von unten nach oben wie in der
/// GI-Szene), Anker = linke untere Ecke.
#[derive(Clone, Debug)]
pub struct FelsMatte {
    pub kanten: usize,
    pub masche: f64,
    pub anker: [f64; 2],
    pub feuchte: Vec<f64>,
}

impl FelsMatte {
    /// Streng trockene Matte: `kanten` (mindestens 2), Maschenweite in
    /// Metern (> 0), Anker in Weltmetern. Wächter wie im Flachwasser.
    pub fn trocken(kanten: usize, masche: f64, anker: [f64; 2]) -> Result<Self, String> {
        if kanten < 2 {
            return Err("Felsfeuchte: mindestens zwei Kanten noetig".into());
        }
        if !(masche.is_finite() && masche > 0.0) {
            return Err("Felsfeuchte: Masche muss endlich und positiv sein".into());
        }
        if !anker[0].is_finite() || !anker[1].is_finite() {
            return Err("Felsfeuchte: Anker muss endlich sein".into());
        }
        Ok(Self {
            kanten,
            masche,
            anker,
            feuchte: vec![0.0; kanten * kanten],
        })
    }

    /// Die Feuchte-Matte als Wertblatt (M17-B3): der Materialgraph
    /// zapft sie mit `feuchte` — die CPU im `Taster`, die GPU ueber
    /// `bind_feuchte`, bitgleich. Die Wertblatt-Texelzentren ruecken
    /// auf die Zellmitten der Matte (halbe Masche vom Anker) — dieselben
    /// Punkte, an denen `netzen` und der Wind die Zelle lesen. f64→f32
    /// exakt gerundet; `netzen` haelt die Werte ohnehin auf 0..=1.
    pub fn blatt(&self) -> crate::material::Wertblatt {
        crate::material::Wertblatt {
            origin: [
                (self.anker[0] + self.masche * 0.5) as f32,
                (self.anker[1] + self.masche * 0.5) as f32,
            ],
            step: self.masche as f32,
            seite: self.kanten as u32,
            werte: self.feuchte.iter().map(|v| *v as f32).collect(),
        }
    }
}

/// Ein Kopplungstakt — nach [`SzenenWind::tick`] rufen: an jeder Zelle
/// Regen aus der Karte und Wind aus dem Feld lesen, die Feuchte heben
/// und senken, auf 0..=1 klemmen. `zeit_s` ist die Sekunde der
/// Wetterkarte, `dt` die Dauer des Takts in Sekunden; `zelle` optional
/// die Tiefdruckglocke der Autoren-Tür (ihre Amplitude macht Regen,
/// ihr Negativ macht Trockenzeit).
pub fn netzen(
    cfg: &FelsCfg,
    matte: &mut FelsMatte,
    wind: &SzenenWind,
    rahmen: &Rahmen,
    zelle: Option<&Zelle>,
    zeit_s: f64,
    dt: f64,
) -> Result<(), String> {
    if !(cfg.eintrag.is_finite() && cfg.eintrag >= 0.0)
        || !(cfg.verdunstung.is_finite() && cfg.verdunstung >= 0.0)
    {
        return Err("Felsfeuchte: Zu- und Abfluss müssen endlich und >= 0 sein".into());
    }
    if !(dt.is_finite() && dt > 0.0) {
        return Err("Felsfeuchte: Taktdauer muss endlich und positiv sein".into());
    }
    let n = matte.kanten;
    let m = matte.masche;
    let stack = wind.stack();
    for z in 0..n {
        for x in 0..n {
            let i = z * n + x;
            let px = matte.anker[0] + (x as f64 + 0.5) * m;
            let pz = matte.anker[1] + (z as f64 + 0.5) * m;
            let regen = wetter::regen(px, pz, zeit_s, rahmen, zelle)?;
            let w = stack.sample(px as f32, pz as f32);
            let wx = f64::from(w[0]);
            let wz = f64::from(w[1]);
            let betrag = (wx * wx + wz * wz).sqrt();
            let mut f = matte.feuchte[i];
            f += regen * cfg.eintrag * dt;
            f -= cfg.verdunstung * betrag * dt;
            f = f.max(0.0);
            f = f.min(1.0);
            matte.feuchte[i] = f;
        }
    }
    Ok(())
}

/// Ein Takt der Körper-Speisung (M14-Folge-Box „Gischt- und
/// Nässe-Speisung"): die Matte zapft den Körper. Die Benetzung 0..=1
/// — was der unveränderte `schwimmen::benetzung`-Kern an der
/// Körperstelle meldet (der Verbraucher erfindet keine zweite
/// Physik, er nimmt die Zahl) — hebt jede Zelle im Tropfschatten um
/// `benetzung · antrag · dt`, gequetscht auf 0..=1 — dieselbe
/// Zwei-Stufen-Klemme und dieselben Zellmittelpunkte wie in
/// [`netzen`]. Ein trockener Körper (Benetzung 0), ein Antrag ohne
/// Zufluss oder ein Schatten, der keine Zellmitte streift, lässt die
/// Matte bitgenau unangetastet — ohne jede Schreiboperation. Meldet
/// die Zahl der berührten Zellen.
pub fn abstreifen(
    cfg: &TropfCfg,
    matte: &mut FelsMatte,
    ort: [f64; 2],
    benetzung: f64,
    dt: f64,
) -> Result<usize, String> {
    if !(cfg.antrag.is_finite() && cfg.antrag >= 0.0) {
        return Err("Felsfeuchte: Antrag muss endlich und >= 0 sein".into());
    }
    if !(cfg.radius.is_finite() && cfg.radius > 0.0) {
        return Err("Felsfeuchte: Tropf-Radius muss endlich und positiv sein".into());
    }
    if !(benetzung.is_finite() && (0.0..=1.0).contains(&benetzung)) {
        return Err("Felsfeuchte: Benetzung muss zwischen 0 und 1 liegen".into());
    }
    if !(dt.is_finite() && dt > 0.0) {
        return Err("Felsfeuchte: Taktdauer muss endlich und positiv sein".into());
    }
    if !ort[0].is_finite() || !ort[1].is_finite() {
        return Err("Felsfeuchte: Koerperort muss endlich sein".into());
    }
    if benetzung == 0.0 || cfg.antrag == 0.0 {
        return Ok(0);
    }
    let n = matte.kanten;
    let m = matte.masche;
    let r2 = cfg.radius * cfg.radius;
    let menge = benetzung * cfg.antrag * dt;
    let mut beruehrt = 0usize;
    for z in 0..n {
        for x in 0..n {
            let px = matte.anker[0] + (x as f64 + 0.5) * m;
            let pz = matte.anker[1] + (z as f64 + 0.5) * m;
            let dx = px - ort[0];
            let dz = pz - ort[1];
            if dx * dx + dz * dz > r2 {
                continue;
            }
            let i = z * n + x;
            let mut f = matte.feuchte[i] + menge;
            f = f.max(0.0);
            f = f.min(1.0);
            matte.feuchte[i] = f;
            beruehrt += 1;
        }
    }
    Ok(beruehrt)
}

/// Hang-Entwässerung (M17-B3): das Wasser sucht talwärts die tiefste
/// Pfütze. jeder Takt vergleicht an jeder Zelle den hydraulischen Kopf
/// — Geländehöhe plus Feuchte als Druck — mit den vier Nachbarn und
/// verteilt den Abzug im Jacobi-Schritt über einen Delta-Puffer (wie
/// der Wind: die Zell-Reihenfolge ändert das Ergebnis nicht).
/// `abfluss` ist die Leitfähigkeit je Sekunde und Kopf-Absenkung
/// (0 = stille Matte), `dt` die Taktdauer, `hoehe` das Relief auf
/// demselben Raster (row-major, Zeile = +z). Ränder sind dicht —
/// nichts läuft von der Matte. Volle Zellen geben weiter ab, nehmen
/// aber über 1 hinaus nichts an (Klemme); sonst bleibt die Masse
/// erhalten. Eine staubtrockene oder kopfgleiche Matte verlässt die
/// Funktion ohne jede Schreiboperation — bitgenau wie zuvor.
pub fn entwaessern(
    abfluss: f64,
    matte: &mut FelsMatte,
    hoehe: &[f64],
    dt: f64,
) -> Result<(), String> {
    if !(abfluss.is_finite() && abfluss >= 0.0) {
        return Err("Felsfeuchte: Abfluss muss endlich und >= 0 sein".into());
    }
    if !(dt.is_finite() && dt > 0.0) {
        return Err("Felsfeuchte: Taktdauer muss endlich und positiv sein".into());
    }
    let n = matte.kanten;
    if hoehe.len() != n * n {
        return Err(format!(
            "Felsfeuchte: Relief erwartet {} Höhen für die Matte {n}x{n} — gebracht sind {}",
            n * n,
            hoehe.len()
        ));
    }
    if hoehe.iter().any(|h| !h.is_finite()) {
        return Err("Felsfeuchte: Relief trägt eine nicht-endliche Höhe".into());
    }
    if abfluss == 0.0 {
        return Ok(());
    }
    // Nichtstun-Wache: eine staubtrockene Matte hat nirgends Wasser zu
    // verlieren — kein Relief-Sturm bewegt dann auch keinen Tropfen.
    if matte.feuchte.iter().all(|f| *f == 0.0) {
        return Ok(());
    }
    let kopf: Vec<f64> = matte
        .feuchte
        .iter()
        .zip(hoehe)
        .map(|(f, h)| h + f)
        .collect();
    let rate = abfluss * dt;
    let mut delta = vec![0.0f64; n * n];
    let mut floss = false;
    for z in 0..n {
        for x in 0..n {
            let i = z * n + x;
            let f = matte.feuchte[i];
            if f <= 0.0 {
                continue;
            }
            // Die vier Hangabzüge in fester Reihenfolge (ost, west,
            // nord, sud) — nur gesenkte Köpfe ziehen Wasser.
            let mut abzug = [0.0f64; 4];
            let mut summe = 0.0;
            if x + 1 < n {
                let d = kopf[i] - kopf[i + 1];
                if d > 0.0 {
                    abzug[0] = d;
                    summe += d;
                }
            }
            if x > 0 {
                let d = kopf[i] - kopf[i - 1];
                if d > 0.0 {
                    abzug[1] = d;
                    summe += d;
                }
            }
            if z + 1 < n {
                let d = kopf[i] - kopf[i + n];
                if d > 0.0 {
                    abzug[2] = d;
                    summe += d;
                }
            }
            if z > 0 {
                let d = kopf[i] - kopf[i - n];
                if d > 0.0 {
                    abzug[3] = d;
                    summe += d;
                }
            }
            if summe <= 0.0 {
                continue;
            }
            // Der Abfluss wächst mit dem Abzug, kann aber nie mehr
            // führen, als die Zelle selbst an Feuchte trägt.
            let total = f * rate * summe;
            let scale = if total > f { f / total } else { 1.0 };
            // Gueltige Nachbarn stehen schon fest (ihr Abzug > 0 wurde
            // nur innerhalb der Matte berechnet) — hier nach Ort.
            let ran = [x + 1 < n, x > 0, z + 1 < n, z > 0];
            let nachbar = [i + 1, i.wrapping_sub(1), i + n, i.wrapping_sub(n)];
            for k in 0..4 {
                if abzug[k] <= 0.0 || !ran[k] {
                    continue;
                }
                let menge = f * rate * abzug[k] * scale;
                delta[i] -= menge;
                delta[nachbar[k]] += menge;
                floss = true;
            }
        }
    }
    if !floss {
        // Kopfgleiche Matte (z. B. flaches Grund mit gleicher Nässe):
        // dieser Takt hat nirgends geflossen — nichts anfassen.
        return Ok(());
    }
    for (f, d) in matte.feuchte.iter_mut().zip(&delta) {
        // Dieselbe Zwei-Stufen-Klemme wie `netzen`: ein fremdgesetztes
        // NaN heiligt auf 0, ein Ueberlauf auf 1 — clamp wuerre NaN durch.
        let mut neu = *f + d;
        neu = neu.max(0.0);
        neu = neu.min(1.0);
        *f = neu;
    }
    Ok(())
}
