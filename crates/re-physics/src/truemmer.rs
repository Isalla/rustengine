//! Trümmer kennen ihr Material (M26, Kiste 7).
//!
//! Ein Haufen ist nicht gleich ein Haufen: Steine **stapeln** und
//! **setzen sich** (grobe Stufe — eine Setzung, ehrlich gekennzeichnet),
//! Splitter aus Holz und Glas **verrotten auf Zeit**, Metallteile
//! **bleiben liegen**, wo sie zum Liegen kamen. Was ins Wasser fällt,
//! ist M25s Sache: der Haufen zählt es ab und meldet die Übergabe —
//! Spritzer, Welle und Nasse sind dort längst Türen.
//!
//! Alles rationale Arithmetik in fester Reihenfolge: dieselbe
//! Fallfolge, bitgleich derselbe Haufen. Muell rechnet mit: nicht
//! endliche Massen und Orte fallen nicht (sie landen nirgends),
//! Muell-Zeitschritte rühren das Alter nicht an. Ehrliche Lücken
//! dieses Schlags: keine Löser-Körper — der Haufen ist das Konto,
//! nicht die Simulation; die Setzung ist eine Stufe, kein Kriechmodell;
//! die Wasser-Übergabe zählt nur, der Spritzer wohnt bei M25.

use crate::schaden::{material_name, Material};
use glam::Vec3;

/// Ein Bruchstück im Konto: Stoff, Masse, Liegeort, Alter.
#[derive(Clone, Copy, Debug)]
pub struct Haufenstueck {
    pub material: Material,
    pub masse: f32,
    pub ort: Vec3,
    /// Sekunden seit dem Aufliegen (zählt nur im Haufen).
    pub alter: f32,
}

impl Haufenstueck {
    /// Gültiges Stueck? Ort und Masse müssen endlich sein, die
    /// Masse positiv.
    fn gueltig(&self) -> bool {
        self.ort.x.is_finite()
            && self.ort.y.is_finite()
            && self.ort.z.is_finite()
            && self.masse.is_finite()
            && self.masse > 0.0
    }
}

/// Die Verrottungszeit des Stoffes — `None` verfault nie.
pub fn rotzeit(material: Material) -> Option<f32> {
    match material {
        Material::Glas => Some(8.0),
        Material::Holz => Some(40.0),
        Material::Stein | Material::Metall => None,
    }
}

/// Nach wie vielen Sekunden setzt sich ein Steinhaufen (grobe Stufe)?
pub const SETZZEIT: f32 = 600.0;
/// Der Setzungsfaktor: eine Stufe, ehrlich so gekennzeichnet.
pub const SETZFARKTOR: f32 = 0.75;

/// Der Haufen: das Konto der Liegengebliebenen.
#[derive(Clone, Debug)]
pub struct Haufen {
    stuecke: Vec<Haufenstueck>,
    /// Grundfläche für die Stapel-Höhe (Massen pro Fläche).
    flaeche: f32,
    /// Geschichtete Höhe der Steine (vor Setzung).
    pub hoehe: f32,
    /// Alter des Haufens seit dem ersten Stein.
    pub alter: f32,
    /// Die eine Setzung ist geschehen.
    pub gesetzt: bool,
    /// Ins Wasser übergeben (M25 zählt dort weiter).
    pub an_wasser: usize,
}

impl Haufen {
    /// Ein leerer Haufen auf gegebener Grundfläche; Muell-Fläche
    /// zählt 1, damit der Stapel nie durch Null teilt.
    pub fn neu(flaeche: f32) -> Self {
        let flaeche = if flaeche.is_finite() && flaeche > 0.0 {
            flaeche
        } else {
            1.0
        };
        Self {
            stuecke: Vec::new(),
            flaeche,
            hoehe: 0.0,
            alter: 0.0,
            gesetzt: false,
            an_wasser: 0,
        }
    }

    /// Ein Bruchstück fällt auf den Haufen. Fällt es ins Wasser
    /// (Höhe unter der Wasserlinie), wird es übergeben und zählt
    /// nicht mit — zurück kommt, ob es liegen blieb. Ungültige
    /// Haufenstueck landen nirgends.
    pub fn fiel(&mut self, brocken: Haufenstueck, wasserhoehe: f32) -> bool {
        if !brocken.gueltig() {
            return false;
        }
        if wasserhoehe.is_finite() && brocken.ort.y <= wasserhoehe {
            self.an_wasser += 1;
            return false;
        }
        let mut b = brocken;
        b.alter = 0.0;
        if b.material == Material::Stein {
            self.hoehe += b.masse / self.flaeche;
        }
        self.stuecke.push(b);
        true
    }

    /// Ein Zeitschritt: Alter wächst, Verrottetes verschwindet, der
    /// Steinhaufen setzt sich genau einmal. Muell-Zeiten rühren nichts an.
    pub fn tick(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        for b in self.stuecke.iter_mut() {
            b.alter += dt;
        }
        self.stuecke.retain(|b| match rotzeit(b.material) {
            Some(zeit) => b.alter < zeit,
            None => true,
        });
        self.alter += dt;
        if !self.gesetzt && self.alter >= SETZZEIT {
            self.hoehe *= SETZFARKTOR;
            self.gesetzt = true;
        }
    }

    /// Wie viele Stücke eines Stoffes noch liegen?
    pub fn zaehlen(&self, material: Material) -> usize {
        self.stuecke
            .iter()
            .filter(|b| b.material == material)
            .count()
    }

    /// Metall liegt, wo es zum Liegen kam: unbegrenzt.
    pub fn stuecke(&self) -> &[Haufenstueck] {
        &self.stuecke
    }

    /// ASCII-stabile Meldung — vorbereitet für die Tür, die sie noch
    /// nicht zapft.
    pub fn bericht(&self) -> String {
        let mut out = String::new();
        for material in [
            Material::Stein,
            Material::Holz,
            Material::Glas,
            Material::Metall,
        ] {
            out.push_str(&format!(
                "{}={}; ",
                material_name(material),
                self.zaehlen(material)
            ));
        }
        out.push_str(&format!(
            "hoehe={:.4}; wasser={}; setzen={}",
            self.hoehe,
            self.an_wasser,
            if self.gesetzt { "ja" } else { "nein" }
        ));
        out
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn brocken(material: Material, masse: f32, y: f32) -> Haufenstueck {
        Haufenstueck {
            material,
            masse,
            ort: Vec3::new(0.0, y, 0.0),
            alter: 0.0,
        }
    }

    #[test]
    fn jeder_stoff_kennt_seine_art() {
        assert_eq!(rotzeit(Material::Glas), Some(8.0));
        assert_eq!(rotzeit(Material::Holz), Some(40.0));
        assert_eq!(rotzeit(Material::Stein), None);
        assert_eq!(rotzeit(Material::Metall), None);
    }

    #[test]
    fn splitter_verrotten_auf_zeit() {
        let mut h = Haufen::neu(100.0);
        h.fiel(brocken(Material::Holz, 3.0, 5.0), f32::NAN);
        h.fiel(brocken(Material::Glas, 1.0, 5.0), f32::NAN);
        // Kurz vor der Glas-Zeit liegt noch alles.
        for _ in 0..79 {
            h.tick(0.1);
        }
        assert_eq!(h.zaehlen(Material::Glas), 1, "bei 7,9 s noch nicht");
        h.tick(0.2);
        assert_eq!(h.zaehlen(Material::Glas), 0, "Glas fault bei 8 s");
        assert_eq!(h.zaehlen(Material::Holz), 1);
        for _ in 0..400 {
            h.tick(0.1);
        }
        assert_eq!(h.zaehlen(Material::Holz), 0, "Holz fault bei 40 s");
    }

    #[test]
    fn metall_bleibt_liegen_wo_es_lag() {
        let mut h = Haufen::neu(100.0);
        h.fiel(brocken(Material::Metall, 12.0, 5.0), f32::NAN);
        for _ in 0..10_000 {
            h.tick(0.1);
        }
        assert_eq!(h.zaehlen(Material::Metall), 1);
        assert_eq!(h.stuecke()[0].ort, Vec3::new(0.0, 5.0, 0.0));
    }

    #[test]
    fn steine_stapeln_und_setzen_sich_einmal() {
        let mut h = Haufen::neu(100.0);
        for masse in [50.0, 30.0, 20.0] {
            h.fiel(brocken(Material::Stein, masse, 5.0), f32::NAN);
        }
        assert_eq!(h.hoehe, 1.0, "100 Masse auf 100 Flaeche: Hoehe 1");
        assert!(!h.gesetzt);
        // Vor der Setzzeit bleibt der Stapel stehen.
        for _ in 0..5000 {
            h.tick(0.1);
        }
        assert!(!h.gesetzt);
        for _ in 0..1000 {
            h.tick(0.1);
        }
        assert!(h.gesetzt, "bei 600 s setzt sich der Haufen");
        let nach = h.hoehe;
        assert!((nach - 0.75).abs() < 1e-6, "eine Stufe, ehrlich: {nach}");
        // Danach bleibt er stehen — die Setzung geschieht genau einmal.
        for _ in 0..10_000 {
            h.tick(0.1);
        }
        assert_eq!(h.hoehe, nach);
    }

    #[test]
    fn was_ins_wasser_faellt_geht_an_m25() {
        let mut h = Haufen::neu(100.0);
        // Stein auf 5 m: liegt; Stein auf 2 m bei Wasserlinie 3 m:
        // Schwupps, M25 zählt weiter.
        assert!(h.fiel(brocken(Material::Stein, 10.0, 5.0), 3.0));
        assert!(!h.fiel(brocken(Material::Stein, 10.0, 2.0), 3.0));
        assert_eq!(h.an_wasser, 1);
        assert_eq!(h.zaehlen(Material::Stein), 1);
        assert_eq!(h.hoehe, 0.1, "der Ubergebene stapelt nicht mit");
        // Ungueltige Haufenstueck landen nirgends — auch nicht im Wasser.
        assert!(!h.fiel(brocken(Material::Stein, f32::NAN, 5.0), 3.0));
        assert!(!h.fiel(brocken(Material::Holz, 2.0, f32::NAN), 3.0));
        assert_eq!(h.an_wasser, 1);
        assert_eq!(h.stuecke().len(), 1);
    }

    #[test]
    fn muell_ruehrt_den_haufen_nicht_an() {
        let mut h = Haufen::neu(f32::NAN);
        h.fiel(brocken(Material::Holz, 5.0, 5.0), f32::NAN);
        let vorher = h.stuecke()[0].alter;
        h.tick(f32::NAN);
        h.tick(-2.0);
        h.tick(0.0);
        assert_eq!(h.stuecke()[0].alter, vorher);
        assert_eq!(h.alter, 0.0);
        assert_eq!(h.zaehlen(Material::Holz), 1);
    }

    #[test]
    fn der_bericht_liest_ascii_und_stabil() {
        let mut h = Haufen::neu(100.0);
        h.fiel(brocken(Material::Stein, 50.0, 5.0), 1.0);
        h.fiel(brocken(Material::Holz, 5.0, 5.0), 1.0);
        h.fiel(brocken(Material::Metall, 5.0, 5.0), 1.0);
        // Das Glas Stueck unter der Wasserlinie geht an M25 — der
        // Bericht zaehlt es als Uebergabe, nicht als Liegendes.
        h.fiel(brocken(Material::Glas, 1.0, 0.5), 1.0);
        let a = h.bericht();
        let b = h.bericht();
        assert_eq!(a, b, "derselbe Haufen, zwei Wahrheiten");
        assert!(a.is_ascii());
        assert!(a.contains("stein=1;"), "bericht: {a}");
        assert!(a.contains("metall=1;"));
        assert!(a.contains("wasser=1"));
        assert!(a.contains("setzen=nein"));
    }

    #[test]
    fn truemmer_walk_stempelt_von_lauf_zu_lauf() {
        let walk = || -> u64 {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            let mische = |hash: &mut u64, v: u64| {
                *hash ^= v;
                *hash = hash.wrapping_mul(0x0100_0000_01b3);
            };
            let mut h = Haufen::neu(100.0);
            h.fiel(brocken(Material::Stein, 50.0, 5.0), 2.0);
            h.fiel(brocken(Material::Stein, 30.0, 5.0), 2.0);
            h.fiel(brocken(Material::Holz, 8.0, 5.0), 2.0);
            h.fiel(brocken(Material::Glas, 2.0, 5.0), 2.0);
            h.fiel(brocken(Material::Metall, 20.0, 5.0), 2.0);
            h.fiel(brocken(Material::Glas, 2.0, 1.0), 2.0);
            for _ in 0..1500 {
                h.tick(0.2);
            }
            for b in h.stuecke() {
                mische(&mut hash, b.alter.to_bits() as u64);
            }
            mische(&mut hash, h.hoehe.to_bits() as u64);
            mische(&mut hash, h.an_wasser as u64);
            mische(&mut hash, h.gesetzt as u64);
            for c in h.bericht().bytes() {
                mische(&mut hash, c as u64);
            }
            hash
        };
        let a = walk();
        let b = walk();
        assert_eq!(a, b, "der Haufen meldete zwei Wahrheiten");
        assert_eq!(format!("{a:016x}"), "08bbc55f8a02b2f4");
    }
}
