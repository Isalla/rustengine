//! M25 Beweis-Szenen-Kiste — erster Schlag: Topf- und Strand-Beweis (f64).
//!
//! Zwei Beweise, beide headless und von Lauf zu Lauf bitgleich:
//!
//! * **Topf-Test** — ein Topf mit gestreiftem Boden unter schwallendem
//!   Wasser: die Oberflächenbewegung (die der M14-Flachwasser-Löser
//!   liefert) muss das Bodenbild sichtbar durch das Wasser schwimmen
//!   lassen. Der Kern sampelt je Zelle den Streifen am *versetzten*
//!   Ort: kleine-Winkel-Brechung `versatz = neigung · tiefe · KNICK`
//!   mit Hauswert `KNICK = 0.25` (Näherung für `1 − 1/n`, n ≈ 1,33) —
//!   nur `+ - * /`, `floor`, `sqrt`, Clamp und Literale. Ruhige
//!   Oberfläche verschiebt BITGENAU nichts (Streifen gerade); wo die
//!   See wallt, bebt der Versatz und das Streifenbild kann kippen.
//! * **Strand-Test** — die Zeitführung der Fahne: ein Brecher über
//!   flachem Sand hebt eine Sediment-Fahne (`re_render::sediment`
//!   liefert Nachschub und Absetzen — dieselbe Wahrheit), die Kette
//!   führt die Konzentration mit `k += (resusp·(1−k) − absetz·k)·dt`
//!   durch den Schritt; ebbt die See, fällt `k` exakt ins Klarwasser
//!   zurück (bei `dt = 1` bitgenau jede Stufe halbiert). Das ist der
//!   Verbraucher, den die Sediment-Kiste versprochen hat: der Kern
//!   hielt die Stationärlösung, die Kette führt die Zeit.
//!
//! Bewusst als Rechen-Beweis, nicht als Viewport-Bild: die Szene im
//! Fenster (echtes Rendering durch die Pipeline) zapft dieselben
//! Zahlen, bleibt aber dem Bild-Schritt vorbehalten — an der
//! Szenen-Pipeline wird hier nichts angefasst, alle Bild-Pins bleiben
//! bitgleich. Die Integrations-Tests in `re-editor/tests/` verketten
//! den M14-Löser mit dem Topf-Raster und die Zeitachse mit der Fahne
//! und nageln die Stempel-Paare fest.

use crate::sediment::{sediment, SedimentCfg};

/// Brechungsfaktor kleine Winkel: `1 − 1/n` für Wasser (n ≈ 1,33),
/// ehrlich auf Hauswert 0,25 gerundet — eine Stufe, keine Messstelle.
pub const KNICK: f64 = 0.25;

/// Die Randbedingungen des Topfes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TopfRand {
    /// Gitterseitenzahl (Zweierpotenz 8..=512).
    pub kanten: usize,
    /// Maschenweite in Metern (0.05..=10).
    pub masche: f64,
    /// Wassertiefe über dem Streifenboden in Metern (0.1..=100).
    pub wassertiefe: f64,
    /// Streifenbreite des Bodens in Metern (0.05..=100).
    pub breite: f64,
}

/// Das Topfbild: Schwimmen und Streifen je Zelle.
#[derive(Clone, Debug, PartialEq)]
pub struct TopfBild {
    /// Schwimm-Betrag des Versatzes je Zelle (Meter) — ruhig bitgenau 0.
    pub schwimmen: Vec<f64>,
    /// Gesehener Bodenstreifen je Zelle (0.0 schwarz, 1.0 weiß).
    pub streifen: Vec<f64>,
}

/// Der Streifen des Bodens an Position `x`: weiße und schwarze Bänder
/// der Breite `breite` — `floor`-Zählung, keine Transzendente, für
/// alle endlichen x wohldefiniert.
pub fn streifenband(x: f64, breite: f64) -> f64 {
    let band = (x / breite).floor();
    if band.rem_euclid(2.0) == 0.0 {
        1.0
    } else {
        0.0
    }
}

/// Das Topfbild aus einer Oberflächen-Auslenkung: je Zelle Bruch-
/// Versatz aus der eta-Neigung (zentrale Differenz, einseitig am
/// Rand) und der Streifen am versetzten Ort. Zug-Reihenfolge ist
/// Teil des Vertrags: erst Neigung, dann Versatz, dann Tast — Tap für
/// Tap. `eta` muss `kanten·kanten` endliche Werte haben.
///
/// Bei ruhiger Oberfläche (alle `eta` gleich — auch alle null) ist
/// jeder Versatz und jeder `schwimmen`-Betrag BITGENAU 0.0: das
/// stille Wasser zeigt den Boden, wie er liegt.
pub fn topf_bild(eta: &[f64], rand: &TopfRand) -> Result<TopfBild, String> {
    if !rand.kanten.is_power_of_two() || !(8..=512).contains(&rand.kanten) {
        return Err(format!(
            "topf: 'kanten' braucht Zweierpotenz 8..=512, kam {}",
            rand.kanten
        ));
    }
    for (feld, wert) in [
        ("masche", rand.masche),
        ("wassertiefe", rand.wassertiefe),
        ("breite", rand.breite),
    ] {
        if !wert.is_finite() {
            return Err(format!("topf: '{feld}' nicht endlich"));
        }
    }
    if !(0.05..=10.0).contains(&rand.masche) {
        return Err("topf: 'masche' außerhalb 0.05..=10".to_string());
    }
    if !(0.1..=100.0).contains(&rand.wassertiefe) {
        return Err("topf: 'wassertiefe' außerhalb 0.1..=100".to_string());
    }
    if !(0.05..=100.0).contains(&rand.breite) {
        return Err("topf: 'breite' außerhalb 0.05..=100".to_string());
    }
    let n = rand.kanten;
    if eta.len() != n * n {
        return Err(format!(
            "topf: 'eta' braucht {} Werte, kamen {}",
            n * n,
            eta.len()
        ));
    }
    if !eta.iter().all(|w| w.is_finite()) {
        return Err("topf: 'eta' enthaelt nicht-endliche Werte".to_string());
    }
    let mut schwimmen = Vec::with_capacity(n * n);
    let mut streifen = Vec::with_capacity(n * n);
    for z in 0..n {
        for x in 0..n {
            let i = z * n + x;
            // Neigung der Oberfläche: zentral, einseitig am Rand.
            let xl = if x > 0 { i - 1 } else { i };
            let xr = if x + 1 < n { i + 1 } else { i };
            let zl = if z > 0 { i - n } else { i };
            let zr = if z + 1 < n { i + n } else { i };
            let spannx = (xr - xl).max(1) as f64 * rand.masche;
            let spannz = (zr - zl).max(1) as f64 * rand.masche;
            let sx = (eta[xr] - eta[xl]) / spannx;
            let sz = (eta[zr] - eta[zl]) / spannz;
            // Kleine-Winkel-Brechung: der Bodenpunkt rutscht um
            // Neigung · Tiefe · KNICK unter dem Lot weg.
            let vx = sx * rand.wassertiefe * KNICK;
            let vz = sz * rand.wassertiefe * KNICK;
            schwimmen.push((vx * vx + vz * vz).sqrt());
            // Der gesehene Streifen zählt nur in x — das Band läuft
            // parallel zur z-Achse, das Schwimmen zeigt sich als
            // seitliches Kippen der Kante. (Das z-Tast bleibt dem
            // Verbraucher mit geneigten Bändern überlassen.)
            let ox = (x as f64 + 0.5) * rand.masche + vx;
            streifen.push(streifenband(ox, rand.breite));
        }
    }
    Ok(TopfBild {
        schwimmen,
        streifen,
    })
}

/// Die Bauvorschrift eines Fahnen-Schritts: See wie im Sediment-Kern,
/// dazu der Zeitschritt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FahneCfg {
    /// Signifikante Wellenhöhe in Metern (0..=30).
    pub wellenhoehe: f64,
    /// Wassertiefe am Punkt in Metern (0.2..=100).
    pub wassertiefe: f64,
    /// Sandiger Anteil des Grundes 0..=1.
    pub boden_sandig: f64,
    /// Schubbetrag des Stromes am Grund in m/s (0..=10).
    pub strom_betrag: f64,
    /// Zeitschritt in Sekunden (0.05..=2, Vorgabe 0.25).
    pub dt: f64,
}

impl FahneCfg {
    /// Die ruhige Welt: glatte See über ruhigem Sand — die Fahne sinkt.
    pub fn still() -> Self {
        Self {
            wellenhoehe: 0.0,
            wassertiefe: 3.5,
            boden_sandig: 1.0,
            strom_betrag: 0.0,
            dt: 1.0,
        }
    }
}

/// Ein Fahnen-Schritt: Konzentration, Zuwachs und Klarheit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FahnenSchritt {
    /// Konzentration 0..=1 NACH dem Schritt.
    pub k: f64,
    /// Zuwachs des Schritts (vorzeichenbehaftet).
    pub zuwachs: f64,
    /// Nachschub aus dem Sediment-Kern (Anteile pro Sekunde).
    pub resuspension: f64,
    /// Absetzen aus dem Sediment-Kern (Anteile pro Sekunde).
    pub absetzrate: f64,
    /// Klarheit `1 − k` — dieselbe Wahrheit wie bei `meer.truebung`.
    pub klarheit: f64,
}

/// Ein Fahnen-Schritt: `k += (resusp·(1−k) − absetz·k)·dt` mit
/// Nachschub und Verlust aus [`sediment`] — eine Wahrheit, nicht zwei
/// Regler. Zug-Reihenfolge ist Teil des Vertrags: erst das Sediment
/// lesen, dann Zu- und Abfluss, dann klemmen — Tap für Tap.
///
/// Ebbt die See auf glatte Strömung-los-Ruhe (`wellenhoehe` 0,
/// `strom_betrag` 0, `dt` 1), halbiert sich `k` BITGENAU je Schritt —
/// das Klarwerden ist eine exakte Halbierungskette, kein Auslaufen.
pub fn fahne_schritt(k: f64, cfg: &FahneCfg) -> Result<FahnenSchritt, String> {
    if !k.is_finite() || !(0.0..=1.0).contains(&k) {
        return Err(format!("fahne: 'k' außerhalb 0..=1: {k}"));
    }
    if !cfg.dt.is_finite() || !(0.05..=2.0).contains(&cfg.dt) {
        return Err(format!("fahne: 'dt' außerhalb 0.05..=2: {}", cfg.dt));
    }
    let s = sediment(&SedimentCfg {
        wellenhoehe: cfg.wellenhoehe as f32,
        wassertiefe: cfg.wassertiefe as f32,
        boden_sandig: cfg.boden_sandig as f32,
        strom_betrag: cfg.strom_betrag as f32,
    })
    .map_err(|e| e.replace("sediment:", "fahne"))?;
    let zuwachs = (s.resuspension as f64 * (1.0 - k) - s.absetzrate as f64 * k) * cfg.dt;
    let neu = (k + zuwachs).clamp(0.0, 1.0);
    Ok(FahnenSchritt {
        k: neu,
        zuwachs: neu - k,
        resuspension: s.resuspension as f64,
        absetzrate: s.absetzrate as f64,
        klarheit: 1.0 - neu,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rand(kanten: usize) -> TopfRand {
        TopfRand {
            kanten,
            masche: 0.5,
            wassertiefe: 5.0,
            breite: 0.5,
        }
    }

    #[test]
    fn stilles_wasser_zeigt_den_boden_wie_er_liegt() {
        // Ruhige Oberfläche (alle eta 0): Versatz und Schwimmen
        // bitgenau null, die Streifen folgen dem nackten Muster.
        let n = 16usize;
        let eta = vec![0.0; n * n];
        let b = topf_bild(&eta, &rand(n)).unwrap();
        assert!(
            b.schwimmen.iter().all(|s| *s == 0.0),
            "still schwimmt nichts"
        );
        for z in 0..n {
            for x in 0..n {
                let nackt = streifenband((x as f64 + 0.5) * 0.5, 0.5);
                assert_eq!(b.streifen[z * n + x], nackt);
            }
        }
        // Auch eine gleichmäßige Verschiebung der ganzen Fläche ist
        // ruhig: überall eta 0.3 — keine Neigung, kein Schwimmen.
        let gleich = vec![0.3; n * n];
        let b2 = topf_bild(&gleich, &rand(n)).unwrap();
        assert!(b2.schwimmen.iter().all(|s| *s == 0.0));
        assert_eq!(b2.streifen, b.streifen);
    }

    #[test]
    fn wallen_laesst_die_streifen_kippen() {
        // Ein Polynomialbuckel (wie die M14-Quelle) mittig im Blatt:
        // an den Flanken bebt die Oberfläche, das Streifenbild kippt
        // gegenüber der Ruhelage.
        let n = 16usize;
        let mut eta = vec![0.0; n * n];
        for z in 0..n {
            for x in 0..n {
                let dx = x as f64 - 8.0;
                let dz = z as f64 - 8.0;
                let r2 = dx * dx + dz * dz;
                if r2 < 2.25 {
                    let f = 1.0 - r2 / 2.25;
                    eta[z * n + x] = 0.5 * f * f;
                }
            }
        }
        let still = topf_bild(&vec![0.0; n * n], &rand(n)).unwrap();
        let wallend = topf_bild(&eta, &rand(n)).unwrap();
        assert!(
            wallend.schwimmen.iter().any(|s| *s > 0.05),
            "{:?}",
            &wallend.schwimmen[..]
        );
        assert_ne!(
            still.streifen, wallend.streifen,
            "die Streifen müssen schwimmen"
        );
        // Zwillinge: zweimal derselbe Wall, bitgleiches Bild.
        let zweiter = topf_bild(&eta, &rand(n)).unwrap();
        assert_eq!(
            wallend
                .schwimmen
                .iter()
                .map(|w| w.to_bits())
                .collect::<Vec<_>>(),
            zweiter
                .schwimmen
                .iter()
                .map(|w| w.to_bits())
                .collect::<Vec<_>>()
        );
        assert_eq!(wallend.streifen, zweiter.streifen);
    }

    #[test]
    fn topf_waechter_wehren_unfug() {
        let n = 16usize;
        let eta = vec![0.0; n * n];
        let r = rand(n);
        assert!(topf_bild(&eta, &TopfRand { kanten: 7, ..r }).is_err());
        assert!(topf_bild(&vec![0.0; 8 * 8], &r).is_err(), "eta muss passen");
        let mut nan = eta.clone();
        nan[9] = f64::NAN;
        assert!(topf_bild(&nan, &r).is_err());
        assert!(topf_bild(&eta, &TopfRand { masche: 0.0, ..r }).is_err());
        assert!(topf_bild(
            &eta,
            &TopfRand {
                wassertiefe: 0.05,
                ..r
            }
        )
        .is_err());
        assert!(topf_bild(&eta, &TopfRand { breite: -1.0, ..r }).is_err());
    }

    #[test]
    fn fahne_steigt_und_ueberquillt_nicht() {
        // Brechende See über Sand, ruhiger Grund: die Konzentration
        // steigt streng monoton und bleibt unter eins.
        let cfg = FahneCfg {
            wellenhoehe: 2.0,
            wassertiefe: 3.5,
            boden_sandig: 1.0,
            strom_betrag: 0.0,
            dt: 0.25,
        };
        let mut k = 0.0;
        let mut letzter = -1.0;
        for _ in 0..12 {
            let s = fahne_schritt(k, &cfg).unwrap();
            assert!(s.k > letzter, "streng monoton: {k} -> {}", s.k);
            assert!(s.k > k, "die Fahne wächst: {:?}", s);
            assert!(s.k < 1.0, "nie über eins: {:?}", s);
            letzter = s.k;
            k = s.k;
        }
        assert!(k > 0.3, "bei Brandung muss Trübung stehen: {k}");
    }

    #[test]
    fn fahne_sinkt_bitgenau_halb() {
        // Ebbe: glatte See, kein Strom, dt 1 — jede Stufe halbiert
        // die Konzentration exakt (binäre Halbierung, kein Auslaufen).
        let still = FahneCfg::still();
        let mut k = 0.5;
        for stufe in 1..=8u32 {
            let s = fahne_schritt(k, &still).unwrap();
            assert_eq!(s.k, k * 0.5, "Stufe {stufe}");
            assert_eq!(s.klarheit, 1.0 - s.k);
            k = s.k;
        }
        assert!(k < 0.01, "nach acht Stufen klart das Wasser: {k}");
    }

    #[test]
    fn kette_zwilling_bitgleich() {
        // Volle Zeitachse: Flut über Sand, dann Ebbe — zwei Läufe
        // melden bitgleiche Ketten.
        let flut = FahneCfg {
            wellenhoehe: 2.75,
            wassertiefe: 4.25,
            boden_sandig: 0.8,
            strom_betrag: 0.5,
            dt: 0.25,
        };
        let lauf = || {
            let mut k = 0.0;
            let mut kette = Vec::new();
            for _ in 0..10 {
                let s = fahne_schritt(k, &flut).unwrap();
                kette.push((s.k.to_bits(), s.zuwachs.to_bits(), s.klarheit.to_bits()));
                k = s.k;
            }
            for _ in 0..10 {
                let s = fahne_schritt(k, &FahneCfg::still()).unwrap();
                kette.push((s.k.to_bits(), s.zuwachs.to_bits(), s.klarheit.to_bits()));
                k = s.k;
            }
            (kette, k)
        };
        let (a, ka) = lauf();
        let (b, kb) = lauf();
        assert_eq!(a, b);
        assert_eq!(ka.to_bits(), kb.to_bits());
        assert!(ka < 0.01, "am Ende klart es: {ka}");
    }

    #[test]
    fn fahne_waechter_wehren_unfug() {
        let cfg = FahneCfg::still();
        assert!(fahne_schritt(-0.01, &cfg).is_err());
        assert!(fahne_schritt(1.01, &cfg).is_err());
        assert!(fahne_schritt(f64::NAN, &cfg).is_err());
        assert!(fahne_schritt(0.5, &FahneCfg { dt: 0.01, ..cfg }).is_err());
        assert!(fahne_schritt(0.5, &FahneCfg { dt: 2.5, ..cfg }).is_err());
        assert!(fahne_schritt(
            0.5,
            &FahneCfg {
                wellenhoehe: 31.0,
                ..cfg
            }
        )
        .is_err());
    }
}
