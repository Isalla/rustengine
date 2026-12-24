//! Fahrzeuge: vom Blechschaden zum Totalschaden (M26, Kiste 4).
//!
//! Ein Fahrzeug ist hier kein Kart — es ist ein Bund aus Teilen:
//! Rahmen, zwei Türen, zwei Achsen, Tank. Jedes Teil trägt seinen
//! eigenen [`Schaden`]; die Schwelle decides, was als nächstes gibt:
//!
//! * Türen wandern von der Delle zum Riss und reißen bei Stufe 3 ab —
//!   fahren kann das Auto weiter.
//! * Achsen brechen bei Stufe 3; die vordere bricht die Lenkung, bei
//!   zwei Brüchen steht der Wagen; eine krumme Achse (Stufe 2)
//!   halbiert das Tempo.
//! * Der Tank raucht bei Stufe 1, zündet bei Stufe 2 und brennt aus:
//!   linear sinkender Vorrat, am Grund platzt er — und sein Druck ist
//!   die nächste Explosion der Kette ([`uebergebe`]).
//!
//! Alles rationale Arithmetik, keine Laufzeit-Zufälle: dieselbe
//! Schlagfolge, bitgleich derselbe Totalschaden. Ehrliche Lücken
//! dieses Schlags: keine Tür ruft das Fahrzeug auf; abgerissene
//! Türen und gebrochene Achsen sind Zustand, keine abfliegenden
//! Körper — die Übergabe an die Löser-Naht folgt; der Brand rechnet
//! linearen Verbrauch, kein Rauchbild.

use crate::schaden::{Material, Schaden};

/// Das Teil, das einen Schlag fängt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Teil {
    Rahmen,
    TuerLinks,
    TuerRechts,
    AchseVorne,
    AchseHinten,
    Tank,
}

const TEILE: [Teil; 6] = [
    Teil::Rahmen,
    Teil::TuerLinks,
    Teil::TuerRechts,
    Teil::AchseVorne,
    Teil::AchseHinten,
    Teil::Tank,
];

/// Masse je Teil (kg) — dünnes Blech nimmt pro Schlag mehr Wirkung.
fn masse(teil: Teil) -> f32 {
    match teil {
        Teil::Rahmen => 300.0,
        Teil::TuerLinks | Teil::TuerRechts => 25.0,
        Teil::AchseVorne | Teil::AchseHinten => 60.0,
        Teil::Tank => 40.0,
    }
}

/// Wie der Brand den Vorrat frisst (Anteil pro Sekunde, linear).
const BRAND_TAKT: f32 = 0.05;
/// Energie des Berstens (Grundlast der Kette).
const PLATZ_ENERGIE: f32 = 900.0;
/// Wie viel vom Platz-Druck den Nachbarn trifft.
const KETTE_ANTEIL: f32 = 0.5;

/// Der Zustand des Wagens: sechs Schaden-Konten, Brand, Kette.
#[derive(Clone, Debug)]
pub struct Fahrzeug {
    teile: [Schaden; 6],
    /// Verbleibender Kraftstoff (1 = voll).
    pub vorrat: f32,
    /// Der Tank brennt.
    pub brennt: bool,
    /// Der Tank ist geplatzt — der Wagen ist verloren.
    pub platzt: bool,
    /// Druck des Berstens (gültig, wenn `platzt`).
    pub druck: f32,
}

impl Fahrzeug {
    /// Ein heiler Wagen: Metall überall, Tank voll.
    pub fn neu() -> Self {
        Self {
            teile: TEILE.map(|t| Schaden::neu(Material::Metall, masse(t))),
            vorrat: 1.0,
            brennt: false,
            platzt: false,
            druck: 0.0,
        }
    }

    fn index(teil: Teil) -> usize {
        match teil {
            Teil::Rahmen => 0,
            Teil::TuerLinks => 1,
            Teil::TuerRechts => 2,
            Teil::AchseVorne => 3,
            Teil::AchseHinten => 4,
            Teil::Tank => 5,
        }
    }

    /// Die Stufe eines Teils (0 heil .. 3 gebrochen).
    pub fn stufe(&self, teil: Teil) -> u32 {
        self.teile[Self::index(teil)].stufe
    }

    /// Ein Schlag aufs Teil. Nach einem Bersten friert der Wagen —
    /// ausbrennen ist keine Bühne für weitere Schläge. Der Brand
    /// folgt der Stufe: Rauch ab Stufe 1, Flamme ab Stufe 2.
    pub fn schlage(&mut self, teil: Teil, energie: f32) {
        if self.platzt {
            return;
        }
        let i = Self::index(teil);
        self.teile[i].schlage(energie);
        if teil == Teil::Tank && self.teile[i].stufe >= 2 {
            self.brennt = true;
        }
    }

    /// Rauch sieht man, solange der Tank offen, aber nicht geplatzt ist.
    pub fn rauch(&self) -> bool {
        !self.platzt && self.stufe(Teil::Tank) >= 1
    }

    /// Ein Schritt Brand: linear sinkender Vorrat, am Grund der Knall.
    /// Muell-Zeitschritte rühren nichts.
    pub fn tick(&mut self, dt: f32) {
        if !self.brennt || self.platzt || !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.vorrat -= dt * BRAND_TAKT;
        if self.vorrat <= 0.0 {
            self.vorrat = 0.0;
            self.brennt = false;
            self.platzt = true;
            self.druck = PLATZ_ENERGIE;
            let i = Self::index(Teil::Tank);
            self.teile[i].schlage(200.0);
        }
    }

    /// Lenkt er noch? Eine gebrochene Vorderachse reicht.
    pub fn lenkbar(&self) -> bool {
        !self.platzt && self.stufe(Teil::AchseVorne) < 3
    }

    /// Fährt er noch? Zwei gebrochene Achsen oder ein Rahmenbruch
    /// (oder der platzte Tank) nehmen ihm das.
    pub fn fahrbar(&self) -> bool {
        !self.platzt
            && self.stufe(Teil::Rahmen) < 3
            && (self.stufe(Teil::AchseVorne) < 3 || self.stufe(Teil::AchseHinten) < 3)
    }

    /// Tempo-Multiplikator: krumme Achsen halbieren.
    pub fn tempo(&self) -> f32 {
        if !self.fahrbar() {
            return 0.0;
        }
        let krumm = (self.stufe(Teil::AchseVorne) == 2) as u32
            + (self.stufe(Teil::AchseHinten) == 2) as u32;
        match krumm {
            0 => 1.0,
            _ => 0.5,
        }
    }

    /// Totalschaden: nicht mehr fahrbar, oder ausgebrannt.
    pub fn total(&self) -> bool {
        self.platzt || !self.fahrbar()
    }

    /// Gibt den Berst-Druck an ein anderes Fahrzeug weiter: der
    /// Nachbarn-Tank fängt die halbe Energie — und zündet, was die
    /// Stufe trägt. Ohne eigenen Bersten: keine Weitergabe.
    pub fn uebergebe(&self, anderer: &mut Fahrzeug) {
        if !self.platzt {
            return;
        }
        anderer.schlage(Teil::Tank, self.druck * KETTE_ANTEIL);
    }

    /// Stabile ASCII-Meldung: je Teil sein Stufenwort, dazu Brand
    /// und Vorrat als Wort, nie als Zahl.
    pub fn bericht(&self) -> String {
        let mut out = String::new();
        for (i, teil) in TEILE.iter().enumerate() {
            let wort = if *teil == Teil::Tank && self.platzt {
                "geplatzt"
            } else {
                self.teile[i].stufe_wort()
            };
            out.push_str(&format!("{}={}; ", teilename(*teil), wort));
        }
        out.push_str(if self.brennt {
            "brand=brennt"
        } else {
            "brand=aus"
        });
        out
    }
}

fn teilename(teil: Teil) -> &'static str {
    match teil {
        Teil::Rahmen => "rahmen",
        Teil::TuerLinks => "tuer_links",
        Teil::TuerRechts => "tuer_rechts",
        Teil::AchseVorne => "achse_vorne",
        Teil::AchseHinten => "achse_hinte",
        Teil::Tank => "tank",
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn die_tuer_reisst_und_der_wagen_faehrt_weiter() {
        let mut f = Fahrzeug::neu();
        // Metall, Masse 25: je Schlag 60 -> 60*0,45/25 = 1,08 -> Stufe 2.
        f.schlage(Teil::TuerLinks, 60.0);
        assert_eq!(f.stufe(Teil::TuerLinks), 2);
        assert!(f.fahrbar() && f.lenkbar() && !f.total());
        // Zweiter Schlag: 2,16 -> Stufe 3, abgerissen.
        f.schlage(Teil::TuerLinks, 60.0);
        assert_eq!(f.stufe(Teil::TuerLinks), 3);
        assert!(f.fahrbar(), "eine abgerissene Tuer ist kein Totalschaden");
        assert_eq!(f.tempo(), 1.0);
    }

    #[test]
    fn achsen_kruemmen_brechen_und_halten() {
        let mut f = Fahrzeug::neu();
        // Masse 60: je Schlag 60 -> 0,45 -> Stufe 1; bis Stufe 2 (0,55)
        // fehlt wenig, zwei Schlaege reichen.
        f.schlage(Teil::AchseVorne, 60.0);
        f.schlage(Teil::AchseVorne, 15.0);
        assert_eq!(f.stufe(Teil::AchseVorne), 2);
        assert!(f.lenkbar() && f.fahrbar());
        assert_eq!(f.tempo(), 0.5, "eine krumme Achse halbiert");
        f.schlage(Teil::AchseVorne, 30.0);
        // Gesamt 105 -> 0,7875: Stufe 2; erst 120 dazu ueber 1,4.
        f.schlage(Teil::AchseVorne, 120.0);
        assert_eq!(f.stufe(Teil::AchseVorne), 3);
        assert!(
            !f.lenkbar(),
            "die gebrochene Vorderachse bricht die Lenkung"
        );
        assert!(f.fahrbar(), "hinten faehrt er noch");
        f.schlage(Teil::AchseHinten, 250.0);
        assert_eq!(f.stufe(Teil::AchseHinten), 3);
        assert!(!f.fahrbar() && f.total());
        assert_eq!(f.tempo(), 0.0);
    }

    #[test]
    fn der_tank_raucht_zuendet_und_birst() {
        let mut f = Fahrzeug::neu();
        // Masse 40: 45 -> 0,50625 -> Stufe 1: nur Rauch.
        f.schlage(Teil::Tank, 45.0);
        assert!(f.rauch() && !f.brennt);
        // 55 dazu -> 1,125 -> Stufe 2: Flamme.
        f.schlage(Teil::Tank, 55.0);
        assert!(f.brennt && f.rauch() && !f.total());
        // Ausbrennen bei festem Takt: 1 / (1/60 * 0,05) = 1200 Schritte
        // (f32-Summe darf spatzer kommen, aber nicht frueher).
        let mut schritte = 0;
        while !f.platzt {
            f.tick(1.0 / 60.0);
            schritte += 1;
            assert!(schritte < 1300, "der Brand vergisst das Brennen");
        }
        assert!(f.platzt && !f.brennt && f.total(), "geplatzt ist total");
        assert_eq!(f.vorrat.to_bits(), 0.0f32.to_bits());
        assert!(f.druck > 0.0);
        // Der Platzende fraegt keine Schlaege mehr.
        let vorher = f.report_bits();
        f.schlage(Teil::Rahmen, 5000.0);
        assert_eq!(
            f.report_bits(),
            vorher,
            "der Aschehaufen frisst weitere Schlaege"
        );
    }

    #[test]
    fn die_kette_zuendet_den_naechsten() {
        let mut a = Fahrzeug::neu();
        let mut b = Fahrzeug::neu();
        // Ohne Bersten: keine Weitergabe.
        a.uebergebe(&mut b);
        assert!(!b.brennt);
        // A brennt aus, trifft B am Tank (900 * 0,5 = 450 -> Stufe 3).
        a.schlage(Teil::Tank, 100.0);
        assert!(a.brennt);
        for _ in 0..1300 {
            a.tick(1.0 / 60.0);
        }
        assert!(a.platzt);
        a.uebergebe(&mut b);
        assert!(b.brennt, "die Kette duerfte nicht versiegen");
        assert!(!b.platzt);
        for _ in 0..1300 {
            b.tick(1.0 / 60.0);
        }
        assert!(b.platzt, "auch B birst");
        // Zwillinge: dieselbe Kette, bitgleich dieselbe Asche.
        let zwilling = || {
            let mut x = Fahrzeug::neu();
            let mut y = Fahrzeug::neu();
            x.schlage(Teil::Tank, 100.0);
            for _ in 0..1300 {
                x.tick(1.0 / 60.0);
            }
            x.uebergebe(&mut y);
            for _ in 0..1300 {
                y.tick(1.0 / 60.0);
            }
            (
                x.vorrat.to_bits(),
                y.vorrat.to_bits(),
                y.platzt,
                y.stufe(Teil::Tank),
            )
        };
        assert_eq!(zwilling(), zwilling());
    }

    #[test]
    fn muell_ruehrt_nichts_an() {
        let mut f = Fahrzeug::neu();
        let vorher = f.report_bits();
        f.schlage(Teil::Tank, f32::NAN);
        f.schlage(Teil::Rahmen, -50.0);
        f.tick(f32::NAN);
        f.tick(-1.0);
        f.tick(0.0);
        assert_eq!(f.report_bits(), vorher);
        assert!(!f.brennt && !f.platzt && f.vorrat == 1.0);
    }

    #[test]
    fn der_bericht_liest_ascii_und_stabil() {
        let mut f = Fahrzeug::neu();
        f.schlage(Teil::TuerLinks, 60.0);
        f.schlage(Teil::TuerLinks, 60.0);
        f.schlage(Teil::Tank, 100.0);
        let a = f.bericht();
        let b = f.bericht();
        assert_eq!(a, b, "derselbe Wagen, zwei Wahrheiten");
        assert!(a.is_ascii());
        assert!(a.contains("tuer_links=bruch"), "bericht: {a}");
        assert!(a.contains("brand=brennt"));
        while !f.platzt {
            f.tick(1.0 / 60.0);
        }
        assert!(f.bericht().contains("tank=geplatzt"));
        assert!(f.bericht().contains("brand=aus"));
        assert!(f.bericht().is_ascii());
    }

    impl Fahrzeug {
        fn report_bits(&self) -> Vec<u32> {
            let mut out: Vec<u32> = self.teile.iter().map(|s| s.stufe).collect();
            out.push(self.vorrat.to_bits());
            out.push(self.brennt as u32);
            out.push(self.platzt as u32);
            out
        }
    }

    #[test]
    fn fahrzeug_walk_stempelt_von_lauf_zu_lauf() {
        let walk = || -> u64 {
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            let mische = |hash: &mut u64, v: u64| {
                *hash ^= v;
                *hash = hash.wrapping_mul(0x0100_0000_01b3);
            };
            let mut f = Fahrzeug::neu();
            for (teil, energie) in [
                (Teil::TuerLinks, 60.0f32),
                (Teil::TuerLinks, 60.0),
                (Teil::AchseVorne, 75.0),
                (Teil::AchseHinten, 60.0),
                (Teil::Rahmen, 1200.0),
                (Teil::Tank, 50.0),
            ] {
                f.schlage(teil, energie);
            }
            for _ in 0..700 {
                f.tick(1.0 / 60.0);
            }
            for x in f.report_bits() {
                mische(&mut hash, x as u64);
            }
            mische(&mut hash, f.fahrbar() as u64);
            mische(&mut hash, f.lenkbar() as u64);
            mische(&mut hash, (f.tempo() * 4.0) as u64);
            mische(&mut hash, f.total() as u64);
            for c in f.bericht().bytes() {
                mische(&mut hash, c as u64);
            }
            hash
        };
        let a = walk();
        let b = walk();
        assert_eq!(a, b, "die Kette meldete zwei Wahrheiten");
        assert_eq!(format!("{a:016x}"), "8974072265f45e5a");
    }
}
