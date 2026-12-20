//! Sondenvolumina für gebackenes Streulicht — zweiter Halbkaesten der
//! M18-Kiste 5 und Geschwister-Modus der Offline-Schiene (M7).
//!
//! Der Pfadverfolger rechnet das Streulicht für jeden Texel neu; ein
//! Sondenvolumen rechnet es *einmal* und speichert es in einem
//! gleichmäßigen Raster von Sonden im Raum. Jede Sonde hält ein
//! Kugel-Funktion-Feld erster Ordnung (L1: ein konstanter Term plus
//! drei gerichtete Terme je Farbkanal) — genug, damit Licht von einer
//! Seite kommt. Zum Backen wandert je Sonde ein fester Fächer
//! deterministischer Richtungen (Fibonacci-Spirale, gleiche Arithmetik
//! wie die Sampel-Roste des Tracers) durch denselben SDF-Strahl wie die
//! Offline-Modi (`crate::sdf::trace`): Treffer tragen ihre Eigenemission
//! bei, Himmelstraeger das Grundlicht. Die Abfrage dazwischen ist
//! trilineare Gewichtung der Nachbarsonden — damit ist das Volumen die
//! laufzeitbillige Schwester des Backofens: backen offline, abfragen
//! pro Pixel mit drei Mul.
//!
//! Backend-neutral und CPU-seitig: Die Richtungs-Fächer, das Sammeln,
//! das Backen und das dreifach-lineare Abfragen. Der Preis ist die
//! Backzeit (je Sonde ein Fächer voller Strahlen), der Gewinn ein Bild
//! ohne jeden Strahl zur Laufzeit.

use crate::sdf::{SdfRay, SdfScene, TraceCfg};

const GOLDENER_WINKEL: f32 = 2.399_963_229_728_653_f64 as f32;

/// Ein Sondenvolumen: achsenparalleles Quaderfeld über Weltkoordinaten.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sondenvolumen {
    /// Untere hintere Ecke (Welt).
    pub ursprung: [f32; 3],
    /// Ausdehnung je Achse in Metern ( > 0 ).
    pub meter: [f32; 3],
    /// Sonden je Achse.
    pub kanten: [u32; 3],
}

impl Sondenvolumen {
    /// Zahl der Sonden.
    pub fn sonden(&self) -> usize {
        self.kanten[0] as usize * self.kanten[1] as usize * self.kanten[2] as usize
    }

    /// Validiert die Maße.
    pub fn pruefen(&self) -> Result<(), String> {
        for a in 0..3 {
            if !self.ursprung[a].is_finite() {
                return Err("sonde: 'ursprung' muss endlich sein".into());
            }
            if !(0.05..=1000.0).contains(&self.meter[a]) {
                return Err("sonde: 'meter' muss zwischen 0.05 und 1000 liegen".into());
            }
            if !(1..=32).contains(&self.kanten[a]) {
                return Err("sonde: 'kanten' muss zwischen 1 und 32 liegen".into());
            }
        }
        Ok(())
    }

    /// Weltmittelpunkt der Sonde (ix, iy, iz).
    pub fn position(&self, ix: u32, iy: u32, iz: u32) -> [f32; 3] {
        let st = |k: u32, i: u32| {
            if k <= 1 {
                0.5
            } else {
                i as f32 / (k - 1) as f32
            }
        };
        [
            self.ursprung[0] + self.meter[0] * st(self.kanten[0], ix),
            self.ursprung[1] + self.meter[1] * st(self.kanten[1], iy),
            self.ursprung[2] + self.meter[2] * st(self.kanten[2], iz),
        ]
    }
}

/// Eine Sonde: L1-Kugel-Funktion je Farbkanal — `[0]` konstant,
/// `[1..4]` gerichtete Terme x, y, z. Auswerten: `sh[0] + d·sh[1..]`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sonde {
    pub sh: [[f32; 3]; 4],
}

impl Sonde {
    /// Die Richtung, aus der Licht kommt (normiert oder nicht — L1
    /// ist linear), als anfallende Farbe. Nach unten auf null geclampt.
    pub fn auswerten(&self, richtung: [f32; 3]) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        for (k, o) in out.iter_mut().enumerate() {
            let mut v = self.sh[0][k];
            v += richtung[0] * self.sh[1][k];
            v += richtung[1] * self.sh[2][k];
            v += richtung[2] * self.sh[3][k];
            *o = v.max(0.0);
        }
        out
    }
}

/// Der feste Fächer: `n` Fibonacci-Richtungen, gleichverteilt, in
/// garantierter Reihenfolge (i zuerst). Reine f32-Rechnung — jede
/// Sonde sieht denselben Fächer, jeder Lauf denselben.
pub fn faecher(n: u32) -> Vec<[f32; 3]> {
    let mut out = Vec::with_capacity(n as usize);
    let n = n.max(1) as f32;
    for i in 0..n as u32 {
        let z = 1.0 - 2.0 * (i as f32 + 0.5) / n;
        let r = (1.0 - z * z).max(0.0).sqrt();
        let phi = i as f32 * GOLDENER_WINKEL;
        out.push([r * phi.cos(), r * phi.sin(), z]);
    }
    out
}

/// Der Backofen-Rahmen: Laufweite und Tritte der Sammelstrahlen.
#[derive(Clone, Copy, Debug)]
pub struct SammelCfg {
    pub trace: TraceCfg,
    /// Grundlicht, das der Himmelstraeger anstelle eines Treffers
    /// beitraegt.
    pub grund: [f32; 3],
}

impl Default for SammelCfg {
    fn default() -> Self {
        Self {
            trace: TraceCfg {
                tmax: 40.0,
                max_steps: 64,
                ..Default::default()
            },
            grund: [0.04, 0.04, 0.05],
        }
    }
}

/// Eine Sonde sammeln: Fächer durchsuchen, Treffer-Emission und
/// Grundlicht in den L1-Satz hämmern. Die Koeffizienten sind die
/// kleinstes-Quadrate-Anpassung auf der Kugel — Mittelwert plus
/// dreifaches Mittel von `L·d` — in festem Akkumulationsorden
/// (Lauf für Lauf bitgleich).
pub fn sammeln(scene: &SdfScene, pos: [f32; 3], richtungen: &[[f32; 3]], cfg: &SammelCfg) -> Sonde {
    let mut s = Sonde::default();
    let n = richtungen.len().max(1) as f32;
    let mitte = 1.0 / n;
    let richtgew = 3.0 / n;
    for d in richtungen {
        let ro = [
            pos[0] + d[0] * 0.02,
            pos[1] + d[1] * 0.02,
            pos[2] + d[2] * 0.02,
        ];
        let treffer = crate::sdf::trace(
            scene,
            &SdfRay {
                ro,
                rd: *d,
                tmin: 0.0,
            },
            &cfg.trace,
        );
        let wert = treffer.map(|h| h.emis).unwrap_or(cfg.grund);
        for (k, w) in wert.iter().enumerate() {
            s.sh[0][k] += w * mitte;
            s.sh[1][k] += w * richtgew * d[0];
            s.sh[2][k] += w * richtgew * d[1];
            s.sh[3][k] += w * richtgew * d[2];
        }
    }
    s
}

/// Das Volumen backen: je Sonde ein Fächer, Zeile-major geordnet.
pub fn backen(
    volumen: &Sondenvolumen,
    scene: &SdfScene,
    richtungen: &[[f32; 3]],
    cfg: &SammelCfg,
) -> Vec<Sonde> {
    let mut feld = Vec::with_capacity(volumen.sonden());
    for iz in 0..volumen.kanten[2] {
        for iy in 0..volumen.kanten[1] {
            for ix in 0..volumen.kanten[0] {
                let pos = volumen.position(ix, iy, iz);
                feld.push(sammeln(scene, pos, richtungen, cfg));
            }
        }
    }
    feld
}

fn linear(p: f32, k: u32) -> (usize, f32) {
    if k <= 1 {
        return (0, 0.0);
    }
    let g = (p * (k - 1) as f32).clamp(0.0, (k - 1) as f32);
    let i = (g as usize).min(k as usize - 2);
    (i, g - i as f32)
}

/// Die Abfrage: trilineare Gewichtung der acht Nachbarsonden, danach
/// Auswertung in `richtung`. `None` außerhalb des Volumens.
pub fn abfragen(
    volumen: &Sondenvolumen,
    feld: &[Sonde],
    punkt: [f32; 3],
    richtung: [f32; 3],
) -> Option<[f32; 3]> {
    if feld.len() != volumen.sonden() {
        return None;
    }
    let mut lokal = [0.0f32; 3];
    for a in 0..3 {
        lokal[a] = (punkt[a] - volumen.ursprung[a]) / volumen.meter[a];
        if !(0.0..=1.0).contains(&lokal[a]) {
            return None;
        }
    }
    let (ix, fx) = linear(lokal[0], volumen.kanten[0]);
    let (iy, fy) = linear(lokal[1], volumen.kanten[1]);
    let (iz, fz) = linear(lokal[2], volumen.kanten[2]);
    let [kx, ky, _kz] = volumen.kanten;
    let hol = |dx: usize, dy: usize, dz: usize| -> &Sonde {
        &feld[(iz + dz) * ky as usize * kx as usize + (iy + dy) * kx as usize + ix + dx]
    };
    let mut out = [0.0f32; 3];
    for dz in 0..2 {
        for dy in 0..2 {
            for dx in 0..2 {
                let wx = if dx == 1 { fx } else { 1.0 - fx };
                let wy = if dy == 1 { fy } else { 1.0 - fy };
                let wz = if dz == 1 { fz } else { 1.0 - fz };
                let w = wx * wy * wz;
                let anteil = hol(dx, dy, dz).auswerten(richtung);
                for k in 0..3 {
                    out[k] += anteil[k] * w;
                }
            }
        }
    }
    Some(out)
}

/// Die kanonische Halle des Kerns — dieselbe Besetzung wie der
/// Offline-Backofen (Boden, leuchtende Kugel, zwei Blenden), doch
/// kern-eigen: Tür, Kern und Backschiene betreten dieselbe Welt.
pub fn kanonische_halle() -> SdfScene {
    use crate::sdf::SdfPrim;
    let black = [0.0; 3];
    SdfScene::from_prims(vec![
        SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], black),
        SdfPrim::sphere([0.0, 6.0, 0.0], 2.0, [6.0, 4.5, 3.0]),
        SdfPrim::sphere([1.4, 0.8, 0.0], 0.8, black),
        SdfPrim::sphere([-1.6, 0.6, -0.8], 0.6, black),
    ])
}

// ── Beweise ────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn volumen() -> Sondenvolumen {
        let v = Sondenvolumen {
            ursprung: [-4.0, 0.2, -4.0],
            meter: [8.0, 4.0, 8.0],
            kanten: [3, 2, 3],
        };
        v.pruefen().unwrap();
        v
    }

    #[test]
    fn hueter_wehren_unfug() {
        let v = Sondenvolumen {
            ursprung: [0.0; 3],
            meter: [0.0, 1.0, 1.0],
            kanten: [2, 2, 2],
        };
        assert!(v.pruefen().is_err());
        let v = Sondenvolumen {
            ursprung: [f32::NAN, 0.0, 0.0],
            meter: [1.0; 3],
            kanten: [2, 2, 2],
        };
        assert!(v.pruefen().is_err());
        let v = Sondenvolumen {
            ursprung: [0.0; 3],
            meter: [1.0; 3],
            kanten: [40, 2, 2],
        };
        assert!(v.pruefen().is_err());
    }

    #[test]
    fn faecher_ist_dicht_und_wiederholbar() {
        let a = faecher(64);
        let b = faecher(64);
        assert_eq!(a, b, "zwei Laeufe, ein Faecher");
        for d in &a {
            let laenge = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            assert!(
                (laenge - 1.0).abs() < 1e-5,
                "Richtung nicht einheitslang: {laenge}"
            );
        }
        // Die Pole sind dabei, und kein Punkt haengt weit isoliert:
        let summe_z: f32 = a.iter().map(|d| d[2]).sum();
        assert!(summe_z.abs() < 1.0, "Faecher einseitig: {summe_z}");
    }

    #[test]
    fn sonde_sieht_die_leuchtende_kugel() {
        let szene = kanonische_halle();
        let leer = SdfScene::from_prims(vec![]);
        let f = faecher(64);
        let cfg = SammelCfg::default();
        // Unter der Kugel gesammelt sieht mehr Emission als in der
        // leeren Halle — das Volumen haelt echtes Streulicht.
        let unten = sammeln(&szene, [0.0, 0.5, 0.0], &f, &cfg);
        let offen = sammeln(&leer, [0.0, 0.5, 0.0], &f, &cfg);
        assert!(
            unten.sh[0][0] > offen.sh[0][0] + 0.05,
            "Lichtkugel erreicht die Sonde nicht: {:?}",
            offen.sh[0]
        );
        // Die Auswertung nach oben ueber der nach unten — der
        // gerichtete Term traegt das Licht zur richtigen Seite.
        let hell = unten.auswerten([0.0, 1.0, 0.0]);
        let fern = unten.auswerten([0.0, -1.0, 0.0]);
        assert!(hell[0] > fern[0], "L1-Richtung fehlt: {hell:?} vs {fern:?}");
    }

    #[test]
    fn rueckgabe_ist_stetig_und_rand_treu() {
        let v = volumen();
        let szene = SdfScene::from_prims(vec![]);
        let cfg = SammelCfg {
            grund: [0.2, 0.2, 0.2],
            ..Default::default()
        };
        let feld = backen(&v, &szene, &faecher(8), &cfg);
        assert_eq!(feld.len(), v.sonden());
        // Leere Halle: ueberall genau das Grundlicht. Der Richtungs-
        // term streut mit dem endlichen Faecher (8 Terne lassen eine
        // Restspirale) — Beleg der Gleichfoermigkeit ist die Gross-
        // ordnung, nicht die Nullstelle.
        for s in &feld {
            for k in 0..3 {
                assert!((s.sh[0][k] - 0.2).abs() < 1e-6, "Mittelterm: {:?}", s.sh[0]);
                assert!(
                    s.sh[1][k].abs() < 5e-3,
                    "Richtungsterm zu grob: {:?}",
                    s.sh[1]
                );
            }
        }
        // Abfrage in der Mitte ohne Richtung: der reine Mittelterm,
        // treu interpoliert (die Richtungsterne der Nachbarschaft
        // blenden aus).
        let farbe = abfragen(&v, &feld, [0.0, 2.0, 0.0], [0.0, 0.0, 0.0]).expect("innen");
        assert!(
            (farbe[0] - 0.2).abs() < 1e-5,
            "Wuerfel-Mitte abweicht: {farbe:?}"
        );
        // Ausserhalb: None, kein Raten.
        assert!(abfragen(&v, &feld, [-4.1, 2.0, 0.0], [0.0, 1.0, 0.0]).is_none());
        assert!(abfragen(&v, &feld, [0.0, 4.3, 0.0], [0.0, 1.0, 0.0]).is_none());
    }

    #[test]
    fn gradient_der_kugel_biegt_die_abfrage() {
        let v = volumen();
        let szene = kanonische_halle();
        let feld = backen(&v, &szene, &faecher(16), &SammelCfg::default());
        let nahe = abfragen(&v, &feld, [0.0, 0.5, 0.0], [0.0, 1.0, 0.0]).expect("innen");
        let ferne = abfragen(&v, &feld, [3.5, 0.5, 3.5], [0.0, 1.0, 0.0]).expect("innen");
        assert!(
            nahe[0] > ferne[0],
            "Naehe der Lichtkugel muss die Abfrage biegen: {nahe:?} vs {ferne:?}"
        );
    }

    #[test]
    fn doppelbacken_bitgleich() {
        let v = volumen();
        let szene = kanonische_halle();
        let a = backen(&v, &szene, &faecher(32), &SammelCfg::default());
        let b = backen(&v, &szene, &faecher(32), &SammelCfg::default());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.sh, y.sh, "Backen ist nicht bitdicht");
        }
    }
}
