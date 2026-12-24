//! Bäume fällen und zerschmettern (M26, Kiste 3).
//!
//! Ein Säge-Schnitt setzt Kerbe und Fallrichtung; der Stamm fällt,
//! reißt die Wurzeln oder bricht am Scharnier; Sprengstoff fällt
//! keinen Baum — er zerschmettert ihn. Dieser Schlag hält die
//! Entscheidung und den Fall als Kern:
//!
//! * [`faellig`] liest aus [`Entwurf`] (Kerbe, Tiefe, Rückhöhe,
//!   Wind, Wurzelkraft) das Schicksal: sauberer Fall nach der Kerbe,
//!   Wind entscheidet, Bock (Scharnier abgerissen, Kick statt Führung)
//!   oder Stecken (kein Biß, keine Bewegung). Alles rationale
//!   Schwellen — dieselbe Eingabe, bitgleich dasselbe Schicksal.
//! * [`faellen`] baut aus dem Schicksal eine echte Welt (M22):
//!   statischer Stumpf, dynamischer Stamm, Scharnier am Fuß. Reißen
//!   die Wurzeln, sitzt das Scharnier am Boden; hält die Wurzel, auf
//!   Stumpfhöhe. Der Stamm kippt, bis er liegt — und fällt dorthin,
//!   wohin die Entscheidung ihn schickt (das nagelt ein Tor fest).
//! * [`explosion`] übergibt Stamm- und Kronenkasten an
//!   [`crate::zerbruch`]: aus dem Stamm werden Späne, aus der Krone
//!   Astwerk, beide vom Schlagpunkt weggeworfen. Gleicher Same ⇒
//!   bitgleich dieselben Splitter.
//!
//! Ehrliche Lücken dieses Schlags: keine Tür ruft den Baum auf; der
//! Stamm ist ein Quader, kein verjüngter Zylinder, und die Krone ein
//! Kasten — Blätter welken hier keine; der Bock-Fall simuliert den
//! Scharnier-Bruch als kräftigeren Kick, das Aufspringen vom Boden
//! gehört an die Kontakt-Naht. Die Arithmetik bleibt Hausware:
//! `+ - * /` und `sqrt` (in der Normalisierung), kein Zufall außer
//! dem gerufenen Same.

use crate::joint::Joint;
use crate::rigid::Body;
use crate::schaden::Material;
use crate::world::{World, WorldCfg};
use crate::zerbruch::{als_brocken, zerlege, Brokken, Pkt};
use glam::{Quat, Vec3};

/// Der Fäll-Entwurf: Geometrie, Schnitt, Wetter, Standkraft.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entwurf {
    /// Stammradius am Fuß (m).
    pub radius: f32,
    /// Höhe (m).
    pub hoehe: f32,
    /// Masse (kg).
    pub masse: f32,
    /// Kerb-Richtung (horizontal; Länge egal, Nullvektor = kein Ziel).
    pub kerbe: Vec3,
    /// Kerb-Tiefe als Durchmesser-Anteil (0..1).
    pub kerbe_tiefe: f32,
    /// Rück-Schnitt über dem Kerb-Boden (m); negativ = unter die
    /// Scharnierlinie gesägt.
    pub rueck_hoehe: f32,
    /// Wind (m/s, horizontal; Länge 0 = still).
    pub wind: Vec3,
    /// Wurzel-Festigkeit (Faktor; 0 = jeder Sturm wirft ihn).
    pub wurzel_fest: f32,
}

impl Entwurf {
    fn muell(&self) -> bool {
        let felder = [
            self.radius,
            self.hoehe,
            self.masse,
            self.kerbe_tiefe,
            self.rueck_hoehe,
            self.wurzel_fest,
        ];
        felder.iter().any(|x| !x.is_finite())
            || self.radius <= 0.0
            || self.hoehe <= 0.0
            || self.masse <= 0.0
            || !self.kerbe.is_finite3()
            || !self.wind.is_finite3()
    }
}

trait Finite3 {
    fn is_finite3(&self) -> bool;
}

impl Finite3 for Vec3 {
    fn is_finite3(&self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
}

/// Das Schicksal des Baums. Die Richtung ist immer horizontal
/// normiert (außer beim Stecken).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Schicksal {
    /// Kerbe greift, Scharnier hält: Fall exakt nach der Kerbe.
    Sauber { richtung: Vec3 },
    /// Kerbe zu flach für den Wind: der Sturm entscheidet.
    Wind { richtung: Vec3 },
    /// Scharnier abgerissen (Kerbe zu tief oder Rück unter der
    /// Linie): Fall ohne Führung, mit Kick.
    Bock { richtung: Vec3 },
    /// Kein Biß oder Muell: der Baum bleibt stehen.
    Stecken,
}

/// Mindest-Tiefe, damit die Kerbe greift.
const KERBE_BISS: f32 = 0.05;
/// Darüber ist das Scharnier zu dünn — Bock.
const SCHARNIER_GRENZE: f32 = 0.7;
/// Der Wind gewinnt ab `WIND_KERBE · Tiefe` m/s.
const WIND_KERBE: f32 = 8.0;

/// Horizontale Normale; None bei Nullvektor oder Muell.
fn horizon(v: Vec3) -> Option<Vec3> {
    if !v.is_finite3() {
        return None;
    }
    let h = Vec3::new(v.x, 0.0, v.z);
    let l2 = h.length_squared();
    if l2 <= 0.0 {
        return None;
    }
    Some(h * (1.0 / l2.sqrt()))
}

/// Die Fäll-Entscheidung — reine Schwellen, bitfest.
pub fn faellig(entwurf: &Entwurf) -> Schicksal {
    if entwurf.muell() {
        return Schicksal::Stecken;
    }
    if entwurf.kerbe_tiefe < KERBE_BISS {
        return Schicksal::Stecken;
    }
    let kerbe = horizon(entwurf.kerbe);
    let wind = horizon(entwurf.wind);
    let richtung = match kerbe.or(wind) {
        Some(r) => r,
        None => return Schicksal::Stecken,
    };
    // Bock: Scharnier zu dünn oder Rück unter der Scharnierlinie.
    if entwurf.kerbe_tiefe > SCHARNIER_GRENZE || entwurf.rueck_hoehe < 0.0 {
        return Schicksal::Bock { richtung };
    }
    // Zu flach gesägt und der Wind drückt stärker als die Kerbe:
    // der Sturm entscheidet. Die Stärke ist die ungekürzte
    // Horizontallänge — die Richtung ist es nach der Normierung.
    let horizont = Vec3::new(entwurf.wind.x, 0.0, entwurf.wind.z);
    let stormt =
        wind.is_some_and(|_| horizontal_laenge(&horizont) > WIND_KERBE * entwurf.kerbe_tiefe);
    if stormt {
        return Schicksal::Wind {
            richtung: wind.unwrap(),
        };
    }
    Schicksal::Sauber { richtung }
}

/// Die Länge der horizontalen Wind-Komponente (0 bei Muell).
fn horizontal_laenge(h: &Vec3) -> f32 {
    if !h.is_finite3() {
        return 0.0;
    }
    h.length_squared().sqrt()
}

/// Halten die Wurzeln? Antriebs-Moment der kippenden Krone gegen
/// Wurzel-Halt ∝ Radius³ — rationale Schwellen, bitfest.
pub fn wurzeln(entwurf: &Entwurf) -> bool {
    if entwurf.muell() || entwurf.wurzel_fest < 0.0 {
        return false;
    }
    let antrieb = entwurf.masse * 9.81 * entwurf.hoehe * 0.35;
    let halt = entwurf.wurzel_fest * entwurf.radius * entwurf.radius * entwurf.radius * 1.0e5;
    halt < antrieb
}

/// Das Fall-Ergebnis: Schicksal, Zeit, Ende-Lage, Wurzelriss.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ergebnis {
    pub schicksal: Schicksal,
    /// Verstrichene Zeit bis zum Liegen (s); 0 beim Stecken.
    pub zeit: f32,
    /// Schritte bis zum Liegen.
    pub schritte: u32,
    /// Stamm-Position am Ende.
    pub pos: Vec3,
    /// Stamm-Tempo am Ende.
    pub lin: Vec3,
    /// Wurzelballen gerissen (Scharnier saß am Boden).
    pub gerissen: bool,
    /// Erreicht innerhalb des Zeitlimits (15 s)?
    pub liegt: bool,
}

const ZEIT_LIMIT: u32 = 900;

/// Fällt den Baum in einer echten Welt: Boden, Stumpf, Stamm,
/// Scharnier. Stecken bewegt nichts. Zwillinge fallen bitgleich.
pub fn faellen(entwurf: &Entwurf) -> Ergebnis {
    let schicksal = faellig(entwurf);
    let (richtung, schub) = match schicksal {
        Schicksal::Stecken => {
            return Ergebnis {
                schicksal,
                zeit: 0.0,
                schritte: 0,
                pos: Vec3::ZERO,
                lin: Vec3::ZERO,
                gerissen: false,
                liegt: false,
            }
        }
        Schicksal::Bock { richtung } => (richtung, 0.8),
        Schicksal::Sauber { richtung } | Schicksal::Wind { richtung } => (richtung, 0.3),
    };
    let gerissen = wurzeln(entwurf);
    let stumpf = if gerissen { 0.02 } else { 0.15 };
    let r = entwurf.radius;
    let h = entwurf.hoehe;

    let mut welt = World::new(WorldCfg::default());
    welt.add_plane(Vec3::Y, 0.0);
    let stumpf_i = welt.add(Body::cuboid(
        Vec3::new(0.0, stumpf * 0.5, 0.0),
        Quat::IDENTITY,
        Vec3::new(r * 0.8, stumpf * 0.5, r * 0.8),
        0.0,
    ));
    let stamm_i = welt.add(Body::cuboid(
        Vec3::new(0.0, stumpf + h * 0.5, 0.0),
        Quat::IDENTITY,
        Vec3::new(r, h * 0.5, r),
        entwurf.masse,
    ));
    // Scharnierachse und Kick: die Drehung um `achse` wirft die Spitze
    // in die Fallrichtung — das ist `Y × richtung`, also (z, 0, −x).
    let achse = {
        let a = Vec3::new(richtung.z, 0.0, -richtung.x);
        let l2 = a.length_squared();
        a * (1.0 / l2.sqrt())
    };
    welt.add_joint(Joint::hinge(
        stumpf_i,
        stamm_i,
        Vec3::new(0.0, stumpf * 0.5, 0.0),
        Vec3::new(0.0, -h * 0.5, 0.0),
        achse,
    ));
    welt.body_mut(stamm_i).ang = achse * (schub / h);

    let dt = welt.cfg.fixed_dt;
    let mut schritte = 0u32;
    let liegt = loop {
        welt.step();
        schritte += 1;
        let oben = welt.body(stamm_i).quat * Vec3::Y;
        if oben.y.abs() < 0.4 {
            break true;
        }
        if schritte >= ZEIT_LIMIT {
            break false;
        }
    };
    let stamm = welt.body(stamm_i);
    Ergebnis {
        schicksal,
        zeit: schritte as f32 * dt,
        schritte,
        pos: stamm.pos,
        lin: stamm.lin,
        gerissen,
        liegt,
    }
}

/// Zerschmettert Stamm- und Kronenkasten um `zentrum`: aus dem Stamm
/// werden Späne (`1 + 2·wucht` Stücke, höchstens 64), aus der Krone
/// Astwerk (`1 + 4·wucht`, höchstens 128), beide mit Material
/// [`Material::Holz`] und Schwung von der Wucht. Muell (NaN,
/// negative Wucht, tote Kästen) zerschmettert zu nichts.
pub fn explosion(
    zentrum: Pkt,
    wucht: f32,
    same: u64,
    stamm: (Pkt, Pkt),
    krone: (Pkt, Pkt),
) -> Vec<Brokken> {
    if !zentrum.iter().all(|x| x.is_finite()) || !wucht.is_finite() || wucht <= 0.0 {
        return Vec::new();
    }
    let stamm_stueck = 1 + (wucht * 2.0) as usize;
    let krone_stueck = 1 + (wucht * 4.0) as usize;
    let stamm_stueck = stamm_stueck.min(64);
    let krone_stueck = krone_stueck.min(128);
    let stamm_teile = zerlege(stamm.0, stamm.1, same, stamm_stueck, Some(zentrum));
    let krone_teile = zerlege(
        krone.0,
        krone.1,
        same ^ 0x5eed_dead_beef,
        krone_stueck,
        Some(zentrum),
    );
    let mut out = als_brocken(&stamm_teile, 500.0, Material::Holz, Some(zentrum), wucht);
    out.extend(als_brocken(
        &krone_teile,
        200.0,
        Material::Holz,
        Some(zentrum),
        wucht * 1.5,
    ));
    out
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn entwurf() -> Entwurf {
        Entwurf {
            radius: 0.4,
            hoehe: 16.0,
            masse: 700.0,
            kerbe: Vec3::new(1.0, 0.0, 0.0),
            kerbe_tiefe: 0.35,
            rueck_hoehe: 0.1,
            wind: Vec3::ZERO,
            wurzel_fest: 1.0,
        }
    }

    #[test]
    fn faellig_scheidet_die_faelle() {
        let e = entwurf();
        // Tiefe Kerbe, Windstille: sauber nach der Kerbe.
        assert!(matches!(faellig(&e), Schicksal::Sauber { .. }));
        // Zu tief: Bock.
        let mut t = e;
        t.kerbe_tiefe = 0.8;
        assert!(matches!(faellig(&t), Schicksal::Bock { .. }));
        // Rück unter der Linie: auch Bock.
        let mut u = e;
        u.rueck_hoehe = -0.02;
        assert!(matches!(faellig(&u), Schicksal::Bock { .. }));
        // Kein Biß: Stecken.
        let v = Entwurf {
            kerbe_tiefe: 0.02,
            ..e
        };
        assert_eq!(faellig(&v), Schicksal::Stecken);
        // Muell rührt nichts.
        let w = Entwurf {
            masse: f32::NAN,
            ..e
        };
        assert_eq!(faellig(&w), Schicksal::Stecken);
        let x = Entwurf {
            kerbe: Vec3::ZERO,
            wind: Vec3::ZERO,
            ..e
        };
        assert_eq!(faellig(&x), Schicksal::Stecken);
    }

    #[test]
    fn der_wind_gewinnt_nur_ueber_der_schwelle() {
        let e = entwurf();
        // Kerbe 0.35: Schwelle 2,8 m/s.
        let stiller = Entwurf {
            wind: Vec3::new(2.6, 0.0, 0.4),
            ..e
        };
        assert!(matches!(faellig(&stiller), Schicksal::Sauber { .. }));
        let boe = Entwurf {
            wind: Vec3::new(2.9, 0.0, -0.4),
            ..e
        };
        match faellig(&boe) {
            Schicksal::Wind { richtung } => {
                assert!(richtung.x > 0.9, "der Wind dreht nicht: {richtung:?}");
            }
            s => panic!("erwartet Wind, bekam {s:?}"),
        }
        // Flache Kerbe gewinnt der Wind schon früh.
        let flach = Entwurf {
            kerbe_tiefe: 0.1,
            wind: Vec3::new(1.2, 0.0, 0.0),
            ..e
        };
        assert!(matches!(faellig(&flach), Schicksal::Wind { .. }));
    }

    #[test]
    fn die_kerbe_nennt_die_richtung_bitgenau() {
        let schief = Entwurf {
            kerbe: Vec3::new(0.6, 0.0, -0.8),
            ..entwurf()
        };
        match faellig(&schief) {
            Schicksal::Sauber { richtung } => {
                assert_eq!(richtung, horizon(schief.kerbe).unwrap());
            }
            s => panic!("erwartet Sauber, bekam {s:?}"),
        }
    }

    #[test]
    fn der_baum_faellt_wohin_die_entscheidung_zeigt() {
        let e = entwurf();
        let er = faellen(&e);
        assert!(
            er.liegt,
            "der Stamm liegt nicht nach {} Schritten",
            er.schritte
        );
        assert!(er.gerissen, "bei Festigkeit 1 muss die Wurzel reißen");
        // Gefallen in Kerb-Richtung: die x-Achse hat gewonnen.
        assert!(er.pos.x > 1.0, "gefallen nach {:+}", er.pos.x);
        // Zwillinge bitgleich.
        let zwilling = faellen(&e);
        assert_eq!(er.schritte, zwilling.schritte);
        assert_eq!(er.pos.to_array(), zwilling.pos.to_array());
        assert_eq!(er.lin.to_array(), zwilling.lin.to_array());
        assert_eq!(er.zeit.to_bits(), zwilling.zeit.to_bits());
        // Stecken bewegt nichts.
        {
            let v = Entwurf {
                kerbe_tiefe: 0.0,
                ..e
            };
            let st = faellen(&v);
            assert_eq!(st.schritte, 0);
            assert_eq!(st.pos, Vec3::ZERO);
        }
    }

    #[test]
    fn die_wurzel_haelt_bei_festigkeit_und_laesst_nach() {
        let e = entwurf();
        assert!(wurzeln(&e), "Festigkeit 1 muss reißen");
        let feste = Entwurf {
            wurzel_fest: 10.0,
            ..e
        };
        assert!(!wurzeln(&feste), "Festigkeit 10 muss halten");
        // Beide Pfade fallen — der haltende mit höherem Scharnier.
        let fest = faellen(&feste);
        assert!(fest.liegt, "auch mit Halt fällt der Baum");
        assert!(!fest.gerissen);
    }

    #[test]
    fn die_explosion_stempelt_splittert_und_vergibt_nichts() {
        let stamm = ([-0.4, 0.0, -0.4], [0.4, 12.0, 0.4]);
        let krone = ([-2.0, 10.0, -2.0], [2.0, 18.0, 2.0]);
        let zentrum = [0.0, 6.0, 0.0];
        let a = explosion(zentrum, 5.0, 7, stamm, krone);
        let b = explosion(zentrum, 5.0, 7, stamm, krone);
        assert!(!a.is_empty());
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(&b) {
            assert_eq!(x.koerper.pos.to_array(), y.koerper.pos.to_array());
            assert_eq!(x.koerper.lin.to_array(), y.koerper.lin.to_array());
            assert_eq!(x.material, y.material);
            assert_eq!(x.masse.to_bits(), y.masse.to_bits());
        }
        // Anderer Same: andere Splitter.
        let c = explosion(zentrum, 5.0, 8, stamm, krone);
        assert!(
            a.iter()
                .zip(&c)
                .any(|(x, y)| x.koerper.pos != y.koerper.pos),
            "der Same entschied nicht mit"
        );
        // Mehr Wucht: mehr Stücke.
        let klein = explosion(zentrum, 2.0, 7, stamm, krone);
        assert!(klein.len() < a.len(), "die Wucht zählte nicht");
        // Alles Holz, alles schwunghaft.
        assert!(a.iter().all(|x| x.material == Material::Holz));
        // Muell zerschmettert zu nichts.
        assert!(explosion([0.0, f32::NAN, 0.0], 5.0, 7, stamm, krone).is_empty());
        assert!(explosion(zentrum, -1.0, 7, stamm, krone).is_empty());
        assert!(explosion(zentrum, f32::NAN, 7, stamm, krone).is_empty());
        // Tote Kästen zerfallen zu nichts.
        let tot = ([1.0, 0.0, 0.0], [1.0, 2.0, 1.0]);
        assert!(explosion(zentrum, 5.0, 7, tot, tot).is_empty());
    }

    #[test]
    fn faell_walk_stempelt_von_lauf_zu_lauf() {
        let walk = || -> u64 {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            let faelle = |v: Vec3| {
                v.x.to_bits() as u64 ^ ((v.y.to_bits() as u64) << 1) ^ ((v.z.to_bits() as u64) << 2)
            };
            // Entscheidungen über die Schwellen hinweg.
            for tiefe in [0.02f32, 0.1, 0.35, 0.8] {
                for (wx, wz) in [(0.0f32, 0.0f32), (2.6, 0.0), (6.0, -2.0)] {
                    let e = Entwurf {
                        kerbe_tiefe: tiefe,
                        wind: Vec3::new(wx, 0.0, wz),
                        ..entwurf()
                    };
                    let s = faellig(&e);
                    let kodiert: u64 = match s {
                        Schicksal::Sauber { richtung } => 1 ^ (faelle(richtung) << 3),
                        Schicksal::Wind { richtung } => 2 ^ (faelle(richtung) << 3),
                        Schicksal::Bock { richtung } => 3 ^ (faelle(richtung) << 3),
                        Schicksal::Stecken => 4,
                    };
                    hash ^= kodiert;
                    hash = hash.wrapping_mul(0x0100_0000_01b3);
                }
            }
            // Zwei Fälle (gerissen und haltend), je ein Schritt-Stempel.
            for fest in [1.0f32, 10.0] {
                let er = faellen(&Entwurf {
                    wurzel_fest: fest,
                    kerbe: Vec3::new(0.6, 0.0, -0.8),
                    ..entwurf()
                });
                hash ^= er.schritte as u64
                    ^ ((er.pos.x.to_bits() as u64) << 7)
                    ^ ((er.pos.z.to_bits() as u64) << 17);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            // Ein Explosions-Walk: Stückzahl und erste Brocken-Bits.
            let br = explosion(
                [0.0, 6.0, 0.0],
                5.0,
                7,
                ([-0.4, 0.0, -0.4], [0.4, 12.0, 0.4]),
                ([-2.0, 10.0, -2.0], [2.0, 18.0, 2.0]),
            );
            hash ^= br.len() as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
            for f in [br[0].koerper.pos, br[0].koerper.lin] {
                hash ^= f.x.to_bits() as u64
                    ^ ((f.y.to_bits() as u64) << 5)
                    ^ ((f.z.to_bits() as u64) << 11);
                hash = hash.wrapping_mul(0x0100_0000_01b3);
            }
            hash
        };
        let a = walk();
        let b = walk();
        assert_eq!(a, b, "die Kette meldete zwei Wahrheiten");
        assert_eq!(format!("{a:016x}"), "edc3f0701f76b5fa");
    }
}
