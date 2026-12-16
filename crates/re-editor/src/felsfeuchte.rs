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
//! Bewusst noch nicht drin (als Folgeschritte gemerkt): die
//! Hang-Entwässerung, die der Relief folgt, und der Verbraucher — der
//! Materialknoten `schicht` (M16) soll die Matte als Wasser-Ebene über
//! die Basis legen. Headless und deterministisch wie die Kerne: nur
//! `+ - * /` und `sqrt`; Tore in `tests/felsfeuchte.rs`.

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
