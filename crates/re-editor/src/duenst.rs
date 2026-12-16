//! M17 Kiste 3 — Kopplung Wasser: die Strömung legt Weißkappen und trägt Schaum.
//!
//! Hier verdient das Strömungsfeld aus M17 seinen Platz in der
//! M14-Wasserwelt: [`duensten`] zapft den Wind des lebenden
//! [`SzenenWind`]-Stapels an jeder Wasserzelle ab und tut Zweierlei.
//! Erstens schiebt es den vorhandenen Schaum zellweise ganzzahlig im
//! Gegenlesen (upwind) um so viel Wind, wie das Kopplungs-Zeitfenster
//! [`DuenstCfg::zeit`] trägt — unter einer Zelle geschieht gar nichts,
//! bei Windstille bleibt der Lauf bitgleich zum reinen Löser. Zweitens
//! schlägt es neuen Schaum auf jede Zelle, deren Wind die
//! Weißkappen-Schwelle übersteigt (Obergrenze 1). Das M14-eigene
//! Brechkriterium und der Schaum-Zerfall wohnen unverändert in
//! [`crate::flachwasser`] — dieses Modul legt nur nach und wandert,
//! es nimmt nichts weg.
//!
//! Headless und deterministisch wie beide Kerne: nur `+ - * / sqrt`
//! und Runden; die Windprobe kommt f32 aus dem Stapel und wird f64
//! getragen. Tore in `tests/duenst.rs`: ohne Kraft bitgleich,
//! Sturm-Weißkappen nur auf Wasser, Schaum wandert unterwind,
//! Zwillingsduenst bitgleich.

use crate::flachwasser::FlachKarte;
use crate::windfeld::SzenenWind;

/// Handhabe der Kopplung.
#[derive(Clone, Copy, Debug)]
pub struct DuenstCfg {
    /// Einsatz-Windgeschwindigkeit in m/s: darunter lässt der Wind
    /// den Schaum in Ruhe.
    pub auftritt: f32,
    /// Schaum-Zuwachs je Takt und je m/s über dem Einsatz.
    pub zuwachs: f64,
    /// Anteil des Winds, der als Schaum-Transportgeschwindigkeit
    /// zählt (0..=1): der Schaum driftet mit diesem Anteil unterwind.
    pub trag: f64,
    /// Zeitfenster eines Kopplungstakts in Sekunden — der Takt muss
    /// nicht mit dem Solver-Schritt gehen, er sollte aber die dabei
    /// verstrichene Zeit abdecken. Unter halber Zelle
    /// (`|wind|·trag·zeit/masche < 0.5`) rundet der Drift überall auf
    /// null — der Takt fasst dann nichts an.
    pub zeit: f64,
}

/// Ein Kopplungstakt — nach [`FlachKarte::schritt`] rufen: Wind an
/// jeder nassen Zelle proben, Schaum ganzzahlig unterwandern lassen
/// und wo der Wind stark genug bläst, Weißkappen auflegen. `anker`
/// ist die linke untere Ecke des Wasserbeckens in Weltmetern —
/// demselben Meter-Raum, in dem der Stapel misst.
pub fn duensten(cfg: &DuenstCfg, wind: &SzenenWind, karte: &mut FlachKarte, anker: [f64; 2]) {
    let n = karte.kanten;
    let m = karte.masche;
    let stack = wind.stack();
    // Wind je Zelle — einmal proben, doppelt benutzen (0 auf Land).
    let mut winde = vec![[0.0f64; 2]; n * n];
    for z in 0..n {
        for x in 0..n {
            let i = z * n + x;
            if karte.tiefe[i] == 0.0 {
                continue; // Land kennt keine Dünst
            }
            let px = anker[0] + (x as f64 + 0.5) * m;
            let pz = anker[1] + (z as f64 + 0.5) * m;
            let w = stack.sample(px as f32, pz as f32);
            winde[i] = [f64::from(w[0]), f64::from(w[1])];
        }
    }
    // 1) Drift: zellweise ganzzahliges Gegenlesen — Runde auf 0 heißt
    //    Finger weg, der Wert bleibt bitgleich stehen.
    let alt = karte.schaum.clone();
    for z in 0..n {
        for x in 0..n {
            let i = z * n + x;
            if karte.tiefe[i] == 0.0 {
                continue;
            }
            let sx = (winde[i][0] * cfg.trag * cfg.zeit / m).round() as i64;
            let sz = (winde[i][1] * cfg.trag * cfg.zeit / m).round() as i64;
            if sx == 0 && sz == 0 {
                continue;
            }
            let qx = x as i64 - sx;
            let qz = z as i64 - sz;
            karte.schaum[i] = if (0..n as i64).contains(&qx) && (0..n as i64).contains(&qz) {
                alt[qz as usize * n + qx as usize]
            } else {
                0.0 // aus dem Kessel Gewehtes ist fort
            };
        }
    }
    // 2) Weißkappen: der Wind schlägt Schaum auf jede Wasserzelle,
    //    deren Geschwindigkeit über dem Einsatz liegt — Obergrenze 1.
    let schwelle = f64::from(cfg.auftritt);
    for (i, w) in winde.iter().enumerate() {
        if karte.tiefe[i] == 0.0 {
            continue;
        }
        let betrag = (w[0] * w[0] + w[1] * w[1]).sqrt();
        if betrag > schwelle {
            let s = karte.schaum[i] + cfg.zuwachs * (betrag - schwelle);
            karte.schaum[i] = s.min(1.0);
        }
    }
}
