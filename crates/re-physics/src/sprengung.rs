//! Sprengung ist eine Tür (M26, Kiste 6).
//!
//! Ein Knall ist keine Liste von Zufällen: Er ist eine Welle mit
//! center, Wucht und Kernradius. Von ihm weiß jedes Ziel zwei Dinge:
//!
//! * **Impuls mit Abfall** — [`druck`] teilt die Wucht rational durch
//!   `1 + d`; die Richtung zeigt vom Zentrum fort.
//! * **Schadensradien mit Material-Abfall** — [`wirk_radius`] skaliert
//!   den Radius nach Stoff: Glas gibt weit nach (`1,5`), Holz wie
//!   gesehen (`1,0`), Stein schon früher (`0,7`), Metall erst recht
//!   spät (`0,5`). Innerhalb des Radius fällt die Energie linear auf
//!   null.
//!
//! Panzer-Tanks zünden nach: trifft eine Wucht, die auf dem eigenen
//! Schaden-Konto Stufe 2 wäre, so wird das Ziel selbst zur nächsten
//! Welle — [`detoniere`] zählt die Kette in fester Reihenfolge, jedes
//! Ziel höchstens einmal. Und zwei Naht-Adapter reichen bis in die
//! Nachbarn-Kisten: [`panzer_zuenden`] schlägt direkt auf
//! [`Fahrzeug`]-Tanks, [`traeger_sprengen`] prengt Bauteile eines
//! [`Gebaeude`] und überlässt den Einsturz dessen `stuerze`.
//!
//! Muell everywhere: nicht endliche Zentren, Wuchten und Radien,
//! negative Massen und NaN-Orte zünden und treffen nichts. Ehrliche
//! Lücken dieses Schlags: Die Krater-Tür des Editors (selbe
//! Schnitz-Maschine wie die Flüsse) steht in `re-editor`; hier lebt
//! der Kern. Die Wellen formen kein Gelände, die Kette kennt keine
//! Zeit — Brand-Countdown bleibt Sache des Fahrzeugs.

use crate::fahrzeug::{Fahrzeug, Teil};
use crate::gebaeude::Gebaeude;
use crate::schaden::Material;
use glam::Vec3;

/// Der Stoß einer Welle auf ein Ziel.
#[derive(Clone, Copy, Debug)]
pub struct Treffer {
    /// Id (Index) des Ziels.
    pub id: usize,
    /// Aufgenommene Energie (Schaden-Konten füttern sie direkt).
    pub energie: f32,
    /// Impuls — Richtung vom Zentrum fort, Größe [`druck`].
    pub impuls: Vec3,
}

/// Eine Explosion: Zentrum, Wucht, Kernradius (vor Material-Skalierung).
#[derive(Clone, Copy, Debug)]
pub struct Welle {
    pub zentrum: Vec3,
    pub wucht: f32,
    pub radius: f32,
}

impl Welle {
    /// Gültige Welle? Muell-Parameter wellen nichts.
    fn gueltig(&self) -> bool {
        self.zentrum.is_finite()
            && self.wucht.is_finite()
            && self.wucht > 0.0
            && self.radius.is_finite()
            && self.radius > 0.0
    }

    /// Die Welle trifft: jedes Ziel innerhalb seines material-
    /// skalierten Radius, in Id-Reihenfolge. Energie linear fallend,
    /// Impuls rational fallend.
    pub fn treffen(&self, ziele: &[Ziel]) -> Vec<Treffer> {
        let mut out = Vec::new();
        if !self.gueltig() {
            return out;
        }
        for (id, ziel) in ziele.iter().enumerate() {
            if !ziel.ort.is_finite() {
                continue;
            }
            let weg = ziel.ort - self.zentrum;
            let d = weg.length_squared().sqrt();
            let radius = self.radius * wirk_radius(ziel.material);
            if radius <= 0.0 || d >= radius {
                continue;
            }
            let energie = self.wucht * (1.0 - d / radius);
            let impuls = if d > 0.0 {
                weg * (druck(self.wucht, d) / d)
            } else {
                Vec3::ZERO
            };
            out.push(Treffer {
                id,
                energie,
                impuls,
            });
        }
        out
    }
}

/// Ein Ziel der Welle: Ort, Masse, Stoff — und ob es ein Panzer-Tank
/// ist (dann kann es die Kette weitertreiben).
#[derive(Clone, Copy, Debug)]
pub struct Ziel {
    pub ort: Vec3,
    pub masse: f32,
    pub material: Material,
    pub tank: bool,
}

/// Der Schadens-Radius-Faktor des Stoffes (Material-Abfall).
pub fn wirk_radius(material: Material) -> f32 {
    match material {
        Material::Glas => 1.5,
        Material::Holz => 1.0,
        Material::Stein => 0.7,
        Material::Metall => 0.5,
    }
}

/// Impuls-Abfall: `wucht / (1 + d)`. Muell gibt keinen Stoß.
pub fn druck(wucht: f32, entfernung: f32) -> f32 {
    if !wucht.is_finite() || wucht <= 0.0 || !entfernung.is_finite() || entfernung < 0.0 {
        return 0.0;
    }
    wucht / (1.0 + entfernung)
}

/// Zündet der Treffer das Ziel? Maßstab ist das eigene Schaden-Konto:
/// Energie mal Stoff-Wirkung durch Masse — ab Stufe-2-Schwelle gibt
/// der Tank nach. Muell-Masse zählt 1 (wie bei `Schaden`).
pub fn zundet(ziel: &Ziel, energie: f32) -> bool {
    if !ziel.tank || !energie.is_finite() || energie <= 0.0 || !ziel.masse.is_finite() {
        return false;
    }
    let masse = if ziel.masse > 0.0 { ziel.masse } else { 1.0 };
    let schwelle = ziel.material.schwellen().1;
    energie * ziel.material.wirkung() / masse >= schwelle
}

/// Das Ergebnis einer detonierenden Kette.
#[derive(Clone, Debug)]
pub struct Detonation {
    /// Wie viele Wellen liefen (die erste plus jeder Nachschlag).
    pub wellen: usize,
    /// Wie viele Treffer fielen.
    pub treffer: usize,
    /// Aufsummierte Treffer-Energie — bitfest in Wellenreihenfolge.
    pub summe: f32,
    /// Ids der gezündeten Tanks, in Zündreihenfolge.
    pub gezuendet: Vec<usize>,
}

/// Die Kette: von der Startwelle an trifft jede Welle alle Ziele;
/// jeder getroffene Tank, der zündet, wird selbst zur Welle — mit
/// `platz_wucht` am eigenen Ort, im selben Kernradius. Jedes Ziel
/// zündet höchstens einmal, jede Welle nach Id-Reihenfolge: dieselbe
/// Anordnung, bitgleich dieselbe Kettenliste.
pub fn detoniere(start: &Welle, ziele: &[Ziel], platz_wucht: f32) -> Detonation {
    let mut wellen = vec![*start];
    let mut gezuendet_flag = vec![false; ziele.len()];
    let mut bericht = Detonation {
        wellen: 0,
        treffer: 0,
        summe: 0.0,
        gezuendet: Vec::new(),
    };
    let mut i = 0;
    while i < wellen.len() {
        let treffer = wellen[i].treffen(ziele);
        bericht.wellen += 1;
        for t in treffer {
            bericht.treffer += 1;
            bericht.summe += t.energie;
            let ziel = &ziele[t.id];
            if ziel.tank && !gezuendet_flag[t.id] && zundet(ziel, t.energie) {
                gezuendet_flag[t.id] = true;
                bericht.gezuendet.push(t.id);
                wellen.push(Welle {
                    zentrum: ziel.ort,
                    wucht: platz_wucht,
                    radius: start.radius,
                });
            }
        }
        i += 1;
    }
    bericht
}

/// Naht zum Fahrzeug-Kern: die Welle schlägt auf die Tank-Konten der
/// Wagen an ihren Orten — Metall-Maßstab wie im Ziel. Zurück kommen
/// die Indizes der Wagen, die danach brennen. Muell-Orte treffen
/// nichts; ein platzter Wagen frisst ohnehin keine Schläge.
pub fn panzer_zuenden(welle: &Welle, orte: &[Vec3], panzer: &mut [Fahrzeug]) -> Vec<usize> {
    let mut brennen = Vec::new();
    if !welle.gueltig() {
        return brennen;
    }
    let radius = welle.radius * wirk_radius(Material::Metall);
    for (i, f) in panzer.iter_mut().enumerate() {
        let Some(&ort) = orte.get(i) else { continue };
        if !ort.is_finite() || radius <= 0.0 {
            continue;
        }
        let weg = ort - welle.zentrum;
        let d = weg.length_squared().sqrt();
        if d >= radius {
            continue;
        }
        let energie = welle.wucht * (1.0 - d / radius);
        f.schlage(Teil::Tank, energie);
        if f.brennt {
            brennen.push(i);
        }
    }
    brennen
}

/// Naht zum Gebäude-Kern: Bauteile an ihren Orten (`orte[id]`)
/// binnen Holz-Radius des Zentrums werden gesprengt; den Einsturz
/// rechnet `Gebaeude::stuerze` — Spanne für Spanne, in dessen
/// eigener Reihenfolge. Ohne gültige Welle oder Orte: keine Brüche.
pub fn traeger_sprengen(welle: &Welle, orte: &[Vec3], haus: &Gebaeude) -> Vec<usize> {
    let mut gesprengt = Vec::new();
    if !welle.gueltig() {
        return Vec::new();
    }
    let radius = welle.radius * wirk_radius(Material::Holz);
    for (id, &ort) in orte.iter().enumerate().take(haus.count()) {
        if !ort.is_finite() {
            continue;
        }
        let weg = ort - welle.zentrum;
        let d = weg.length_squared().sqrt();
        if d < radius {
            gesprengt.push(id);
        }
    }
    let mut gebrauchte = haus.stuerze(&gesprengt);
    gebrauchte.sort_unstable();
    gebrauchte
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn ziel(x: f32, masse: f32, material: Material, tank: bool) -> Ziel {
        Ziel {
            ort: Vec3::new(x, 0.0, 0.0),
            masse,
            material,
            tank,
        }
    }

    #[test]
    fn der_druck_faellt_mit_der_entfernung() {
        assert_eq!(druck(100.0, 0.0), 100.0);
        assert_eq!(druck(100.0, 1.0), 50.0);
        assert!(druck(100.0, 3.0) < druck(100.0, 2.0));
        assert_eq!(druck(f32::NAN, 1.0), 0.0);
        assert_eq!(druck(-5.0, 1.0), 0.0);
        assert_eq!(druck(100.0, f32::NAN), 0.0);
        assert_eq!(druck(100.0, -1.0), 0.0);
    }

    #[test]
    fn das_material_grenzt_seinen_radius() {
        // Glas gibt am weitesten nach, Metall am spätesten.
        assert!(wirk_radius(Material::Glas) > wirk_radius(Material::Holz));
        assert!(wirk_radius(Material::Holz) > wirk_radius(Material::Stein));
        assert!(wirk_radius(Material::Stein) > wirk_radius(Material::Metall));
        // Dieselbe Welle, derselbe Abstand 8: Glas (15) trifft,
        // Metall (5) nicht.
        let welle = Welle {
            zentrum: Vec3::ZERO,
            wucht: 100.0,
            radius: 10.0,
        };
        let ziele = [
            ziel(8.0, 10.0, Material::Glas, false),
            ziel(8.0, 10.0, Material::Metall, false),
        ];
        let treffer = welle.treffen(&ziele);
        assert_eq!(treffer.len(), 1);
        assert_eq!(treffer[0].id, 0);
    }

    #[test]
    fn die_welle_lineal_im_abfall_und_wegweisend() {
        let welle = Welle {
            zentrum: Vec3::ZERO,
            wucht: 90.0,
            radius: 10.0,
        };
        // Holz-Radius = Kernradius: bei d=0 volle Wucht, bei halbem
        // Weg halbe Energie, jenseits nichts.
        let ziele = [
            ziel(0.0, 10.0, Material::Holz, false),
            ziel(5.0, 10.0, Material::Holz, false),
            ziel(10.0, 10.0, Material::Holz, false),
            Ziel {
                ort: Vec3::new(f32::NAN, 0.0, 0.0),
                masse: 10.0,
                material: Material::Holz,
                tank: false,
            },
        ];
        let treffer = welle.treffen(&ziele);
        assert_eq!(treffer.len(), 2);
        assert_eq!(treffer[0].energie, 90.0);
        assert_eq!(treffer[1].energie, 45.0);
        assert!(treffer[1].impuls.x > 0.0, "der Stoß zeigt vom Zentrum fort");
        assert_eq!(treffer[0].impuls, Vec3::ZERO);
        // Muell-Welle trifft nichts.
        let kaputt = Welle {
            zentrum: Vec3::ZERO,
            wucht: f32::NAN,
            radius: 10.0,
        };
        assert!(kaputt.treffen(&ziele).is_empty());
    }

    #[test]
    fn die_kette_zuendet_tanks_nur_einmal() {
        // Reihe: Panzer A bei 0, Steinputz bei 5, Panzer B bei 10,
        // Panzer C bei 20. Massen 40, Metall: Zündschwelle
        // 0,55 * 40 / 0,45 = 48,9.
        let ziele = [
            ziel(0.0, 40.0, Material::Metall, true),
            ziel(5.0, 40.0, Material::Stein, false),
            ziel(10.0, 40.0, Material::Metall, true),
            ziel(20.0, 40.0, Material::Metall, true),
        ];
        let start = Welle {
            zentrum: Vec3::ZERO,
            wucht: 200.0,
            radius: 30.0,
        };
        let det = detoniere(&start, &ziele, 900.0);
        // A steht im Startfeuer (volle Wucht), B wird von ihr
        // getroffen (133 ueber der Schwelle 48,9); C zuendet aus B's
        // Nachschlag. Reihenfolge ist die Wellenordnung: A, B, C.
        assert_eq!(det.wellen, 4, "Start plus drei Nachschaege");
        assert_eq!(det.gezuendet, vec![0, 2, 3], "A, B, C — in Kettenordnung");
        // Schwacher Schlag: keine Kette.
        let lahm = Welle {
            zentrum: Vec3::ZERO,
            wucht: 40.0,
            radius: 30.0,
        };
        let det = detoniere(&lahm, &ziele, 900.0);
        assert_eq!(det.wellen, 1, "unter der Schwelle bleibt es beim Start");
        assert!(det.gezuendet.is_empty());
    }

    #[test]
    fn die_kette_traegt_auch_die_panzer_naht() {
        let mut panzer = [Fahrzeug::neu(), Fahrzeug::neu()];
        let orte = [Vec3::new(5.0, 0.0, 0.0), Vec3::new(100.0, 0.0, 0.0)];
        let welle = Welle {
            zentrum: Vec3::ZERO,
            wucht: 900.0,
            radius: 30.0,
        };
        let brennen = panzer_zuenden(&welle, &orte, &mut panzer);
        assert_eq!(brennen, vec![0], "nur der Nahe fängt Feuer");
        assert!(panzer[0].brennt && !panzer[1].brennt);
        // Muell-Ort: kein Schlag, kein Feuer.
        let mut weiter = [Fahrzeug::neu()];
        let schwimmen = [Vec3::new(f32::NAN, 0.0, 0.0)];
        assert!(panzer_zuenden(&welle, &schwimmen, &mut weiter).is_empty());
    }

    #[test]
    fn ein_knall_prengt_die_traeger_kette() {
        // Turm aus Kiste 5: Stuetze P unten, drei Geschosse darueber.
        let mut haus = Gebaeude::neu();
        let p = haus.fuege(10.0, 200.0, vec![]);
        let s1 = haus.fuege(30.0, 100.0, vec![p]);
        let s2 = haus.fuege(30.0, 100.0, vec![s1]);
        let s3 = haus.fuege(30.0, 100.0, vec![s2]);
        let orte = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::new(0.0, 6.0, 0.0),
            Vec3::new(0.0, 9.0, 0.0),
        ];
        let welle = Welle {
            zentrum: Vec3::new(0.0, 0.5, 0.0),
            wucht: 400.0,
            radius: 2.0,
        };
        let gefallen = traeger_sprengen(&welle, &orte, &haus);
        assert_eq!(
            gefallen,
            vec![s1, s2, s3],
            "nur die Stuetze weg — der Turm folgt"
        );
        // Eine Welle weit weg prengt nichts.
        let wind = Welle {
            zentrum: Vec3::new(500.0, 0.0, 0.0),
            wucht: 400.0,
            radius: 2.0,
        };
        assert!(traeger_sprengen(&wind, &orte, &haus).is_empty());
    }

    #[test]
    fn spreng_walk_stempelt_von_lauf_zu_lauf() {
        let walk = || -> u64 {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            let mische = |hash: &mut u64, v: u64| {
                *hash ^= v;
                *hash = hash.wrapping_mul(0x0100_0000_01b3);
            };
            let ziele = [
                ziel(0.0, 40.0, Material::Metall, true),
                ziel(5.0, 40.0, Material::Stein, false),
                ziel(10.0, 40.0, Material::Metall, true),
                ziel(20.0, 40.0, Material::Glas, false),
            ];
            let start = Welle {
                zentrum: Vec3::ZERO,
                wucht: 300.0,
                radius: 30.0,
            };
            let det = detoniere(&start, &ziele, 900.0);
            mische(&mut hash, det.wellen as u64);
            mische(&mut hash, det.treffer as u64);
            mische(&mut hash, det.summe.to_bits() as u64);
            for id in &det.gezuendet {
                mische(&mut hash, *id as u64);
            }
            let mut panzer = [Fahrzeug::neu(), Fahrzeug::neu()];
            let orte = [Vec3::new(4.0, 0.0, 0.0), Vec3::new(60.0, 0.0, 0.0)];
            for i in panzer_zuenden(&start, &orte, &mut panzer) {
                mische(&mut hash, i as u64);
            }
            for _ in 0..700 {
                for f in panzer.iter_mut() {
                    f.tick(1.0 / 60.0);
                }
            }
            mische(&mut hash, panzer[0].druck.to_bits() as u64);
            mische(&mut hash, panzer[1].vorrat.to_bits() as u64);
            let (haus, turm) = {
                let mut haus = Gebaeude::neu();
                let p = haus.fuege(10.0, 200.0, vec![]);
                let s1 = haus.fuege(30.0, 100.0, vec![p]);
                let s2 = haus.fuege(30.0, 100.0, vec![s1]);
                haus.fuege(30.0, 100.0, vec![s2]);
                (haus, [p, s1, s2])
            };
            let orte = [
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(0.0, 6.0, 0.0),
                Vec3::new(0.0, 9.0, 0.0),
            ];
            let knall = Welle {
                zentrum: Vec3::new(0.0, 0.5, 0.0),
                wucht: 400.0,
                radius: 2.0,
            };
            for id in traeger_sprengen(&knall, &orte, &haus) {
                mische(&mut hash, id as u64 + 3);
            }
            let _ = turm;
            hash
        };
        let a = walk();
        let b = walk();
        assert_eq!(a, b, "die Kette meldete zwei Wahrheiten");
        assert_eq!(format!("{a:016x}"), "7543126ade344ffc");
    }
}
