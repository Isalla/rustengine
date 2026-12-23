//! M25 Tubes-an-Brandungen-Kiste — erster Schlag: Walzen-Kern (f32).
//!
//! Nicht jede Brandung steht als Röhre: der Brecher-Typ entscheidet,
//! ob sich die Kammlinie überrollt und eine Walze steht oder nur
//! Schwall die Böschung hinaufspült. Der Kern hält die Typus-Rechnung
//! in Haus-Arithmetik zusammen (nur `+ - * /`, Clamp und Literale —
//! keine Transzendente, kein `sqrt` braucht es hier, keine
//! Bibliotheks-Laune), damit dieselbe Stelle auf jeder Maschine
//! denselben Typ meldet.
//!
//! Die Rechnung, Tap für Tap:
//!
//! * **Relative Tiefe** — `rel = wellenhoehe / wassertiefe`: das
//!   Verhältnis von Welle zu Wasser am Brecherpunkt ist die klassische
//!   Brecher-Scheide (flach auflaufende See bricht spülend, mittlere
//!   Tiefe wirft die Kammlinie über — rollend —, sehr seichte steile
//!   Böschung stößt die Welle nur auf).
//! * **Drei Gewichte** — zwei rationale Rampen `t1` (spülend→rollend
//!   über `REL_SPIEL..REL_SPIEL + BREITE`) und `t2`
//!   (rollend→stoßend) geben `rollend = min(t1, 1 − t2)` als Zelt —
//!   die Walze steht genau in der Mitte am höchsten.
//! * **Wölbung** — `rollend` (0..=1): wie sehr die Kammlinie sich
//!   überrollt; spülend und stoßend wölben bitgenau null.
//! * **Röhre** — Länge und lichte Höhe hinter dem Brecher:
//!   `ROEHR_FAKTOR · wellenhoehe · woelbung` bzw. `LICHT_ANTAIL ·
//!   wellenhoehe · woelbung` — Melde- und Autor-Zahlen für Kamera,
//!   Silhouette und Surfer-Station.
//!
//! Ehrlich als Silhouetten-Modell, nicht als getrackte Luftöhle: die
//! Röhre ist ein gemeldetes Volumen-Gerüst (Länge, Höhe, Wölbung), das
//! sich der Verbraucher malt — keine mitgeführte Blase, die wandert
//! und kollabiert. Bewusste Vereinfachungen: der Typus hängt allein an
//! der relativen Tiefe (die Strandböschung als eigener Parameter,
//! Gezeiten und Sediment bleiben außen vor); Wellenlänge und Periode
//! ändern den Typ nicht. Die Tür `meer.walze` meldet Typ, Wölbung und
//! Röhre Maus und Agentin durch dieselbe Hand. Ein WGSL-Spiegel gehört
//! nicht zum ersten Schlag.

/// Untere Schwelle der relativen Tiefe: darunter bricht die See
/// spülend (flach auflaufende Dünung am Sandstrand).
pub const REL_SPIEL: f32 = 0.30;

/// Bandbreite jeder Rampe — von Schwelle zu Schwelle wechselt der
/// Typ über diese Strecke der relativen Tiefe.
pub const BREITE: f32 = 0.20;

/// Faktor der Röhrenlänge je Meter See bei voller Wölbung — ehrlich
/// als grobe Stufe (echte Walzen stehen ein- bis zweimal die
/// Wellenhöhe hinters Haus).
pub const ROEHR_FAKTOR: f32 = 1.6;

/// Anteil der Wellenhöhe, der als lichte Höhe unter der Lippe bleibt
/// bei voller Wölbung.
pub const LICHT_ANTAIL: f32 = 0.55;

/// Die Brecher-Typen der Walzen-Rechnung.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typus {
    /// Schwall spült die Böschung hinauf — keine Walze.
    Spuelend,
    /// Die Kammlinie rollt über — die Walze steht.
    Rollend,
    /// Die Welle stößt nur auf — Böschung zu steil, Wasser zu flach.
    Stossend,
}

impl Typus {
    /// Der Name, den die Tür meldet (ASCII-Umschrift, Hausstil).
    pub fn name(self) -> &'static str {
        match self {
            Typus::Spuelend => "spuelend",
            Typus::Rollend => "rollend",
            Typus::Stossend => "stossend",
        }
    }
}

/// Die Bauvorschrift der Walze.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalzenCfg {
    /// Signifikante Wellenhöhe in Metern (0..=30, Vorgabe 2.0).
    pub wellenhoehe: f32,
    /// Wassertiefe am Brecherpunkt in Metern (0.2..=100, Vorgabe 3.5).
    pub wassertiefe: f32,
}

impl Default for WalzenCfg {
    fn default() -> Self {
        Self {
            wellenhoehe: 2.0,
            wassertiefe: 3.5,
        }
    }
}

impl WalzenCfg {
    /// Güteprüfung — die eine Schranke für Kern und Türen. Meldet den
    /// ersten Übeltäter beim Namen; jede Zahl muss endlich sein.
    pub fn pruefe(&self, name: &str) -> Result<(), String> {
        for (feld, wert) in [
            ("wellenhoehe", self.wellenhoehe),
            ("wassertiefe", self.wassertiefe),
        ] {
            if !wert.is_finite() {
                return Err(format!("{name}: '{feld}' nicht endlich"));
            }
        }
        if !(0.0..=30.0).contains(&self.wellenhoehe) {
            return Err(format!("{name}: 'wellenhoehe' außerhalb 0..=30"));
        }
        if !(0.2..=100.0).contains(&self.wassertiefe) {
            return Err(format!("{name}: 'wassertiefe' außerhalb 0.2..=100"));
        }
        Ok(())
    }
}

/// Das Walzenbild am Brecherpunkt: alle Melde-Zahlen des Kerns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Walze {
    /// Relative Tiefe `wellenhoehe/wassertiefe` — die Scheide.
    pub rel: f32,
    /// Der Brecher-Typ nach der Zeltmitte.
    pub typus: Typus,
    /// Spülend-Anteil 0..=1 (Zelt-Nachbar).
    pub spuelend: f32,
    /// Rollend-Anteil 0..=1 — die Walze selbst.
    pub rollend: f32,
    /// Stoßend-Anteil 0..=1 (Zelt-Nachbar).
    pub stossend: f32,
    /// Wölbung 0..=1 — wie sehr die Kammlinie überrollt.
    pub woelbung: f32,
    /// Röhrenlänge (Meter) hinter dem Brecher — 0 ohne Walze.
    pub roehrenlaenge: f32,
    /// Lichte Höhe (Meter) unter der Lippe — 0 ohne Walze.
    pub roehrenhoehe: f32,
}

/// Das Walzenbild am Brecherpunkt: Typus, Wölbung, Röhren-Länge und
/// -höhe. Zug-Reihenfolge ist Teil des Vertrags: erst `rel`, dann die
/// Rampen `t1`/`t2`, dann das Zelt, dann die Röhre — Tap für Tap.
///
/// Bei glatter See (`wellenhoehe` 0) heißt der Typ spülend und die
/// Wölbung liegt BITGENAU auf null, Röhre gleich mit: eine ruhige
/// Welt steht nicht als Walze.
pub fn walze(cfg: &WalzenCfg) -> Result<Walze, String> {
    cfg.pruefe("walze")?;
    let rel = cfg.wellenhoehe / cfg.wassertiefe;
    // Zwei rationale Rampen, eine Zeltstange.
    let t1 = ((rel - REL_SPIEL) / BREITE).clamp(0.0, 1.0);
    let t2 = ((rel - (REL_SPIEL + 2.0 * BREITE)) / BREITE).clamp(0.0, 1.0);
    let rollend = t1.min(1.0 - t2);
    let spuelend = 1.0 - t1;
    let stossend = t2;
    let typus = if t2 > 0.5 {
        Typus::Stossend
    } else if t1 > 0.5 {
        Typus::Rollend
    } else {
        Typus::Spuelend
    };
    // Wölbung und Röhre — nur die Walze wölbt.
    let woelbung = rollend;
    let roehrenlaenge = if cfg.wellenhoehe > 0.0 && woelbung > 0.0 {
        ROEHR_FAKTOR * cfg.wellenhoehe * woelbung
    } else {
        0.0
    };
    let roehrenhoehe = if cfg.wellenhoehe > 0.0 && woelbung > 0.0 {
        LICHT_ANTAIL * cfg.wellenhoehe * woelbung
    } else {
        0.0
    };
    Ok(Walze {
        rel,
        typus,
        spuelend,
        rollend,
        stossend,
        woelbung,
        roehrenlaenge,
        roehrenhoehe,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(anpass: impl FnOnce(&mut WalzenCfg)) -> WalzenCfg {
        let mut c = WalzenCfg::default();
        anpass(&mut c);
        c
    }

    #[test]
    fn zelt_mittelt_drei_typen() {
        // Tiefe See, niedrige Welle: spülend. Mittlere relative
        // Tiefe: rollend mit voller Wölbung. Sehr seicht: stoßend.
        let tief = walze(&cfg(|c| {
            c.wellenhoehe = 1.0;
            c.wassertiefe = 10.0;
        }))
        .unwrap();
        assert_eq!(tief.typus, Typus::Spuelend);
        assert_eq!(tief.woelbung, 0.0);
        assert_eq!(tief.roehrenlaenge, 0.0);
        // rel = 1.0 (2 m See in 2 m Wasser) sitzt exakt auf der
        // Zeltmitte (REL_SPIEL + BREITE = 0.5 + ... ): volle Walze.
        let walzebild = walze(&cfg(|c| {
            c.wellenhoehe = 2.0;
            c.wassertiefe = 3.0;
        }))
        .unwrap();
        assert_eq!(walzebild.typus, Typus::Rollend);
        assert_eq!(walzebild.rollend, 1.0);
        assert_eq!(walzebild.woelbung, 1.0);
        assert!(walzebild.roehrenlaenge > 2.0, "{walzebild:?}");
        let flach = walze(&cfg(|c| {
            c.wellenhoehe = 3.0;
            c.wassertiefe = 0.6;
        }))
        .unwrap();
        assert_eq!(flach.typus, Typus::Stossend);
        assert_eq!(flach.woelbung, 0.0);
        assert_eq!(flach.roehrenhoehe, 0.0);
    }

    #[test]
    fn schwellen_und_zeltgrenzen() {
        // Die Typus-Schwelle liegt bei t1 = t2 = 0.5, also bei
        // rel = REL_SPIEL + BREITE/2 bzw. + 2·BREITE + BREITE/2.
        let grenze1 = REL_SPIEL + BREITE * 0.5; // 0.40
        let grenze2 = REL_SPIEL + 2.0 * BREITE + BREITE * 0.5; // 0.90
        let knapp_davor = walze(&cfg(|c| {
            c.wellenhoehe = grenze1 * 0.99;
            c.wassertiefe = 1.0;
        }))
        .unwrap();
        assert_eq!(knapp_davor.typus, Typus::Spuelend);
        let knapp_danach = walze(&cfg(|c| {
            c.wellenhoehe = grenze1 * 1.01;
            c.wassertiefe = 1.0;
        }))
        .unwrap();
        assert_eq!(knapp_danach.typus, Typus::Rollend);
        let uberdurch = walze(&cfg(|c| {
            c.wellenhoehe = grenze2 * 1.01;
            c.wassertiefe = 1.0;
        }))
        .unwrap();
        assert_eq!(uberdurch.typus, Typus::Stossend);
    }

    #[test]
    fn roehrenlaenge_halbiert_bitgenau() {
        // Linear in der See bei fester Tiefe: halbe Höhe, halbe
        // Röhre — eine Halbierung rundet im Binären exakt. (Vorsicht:
        // halbe Höhe HALBIERT auch rel — hier bei fester rel durch
        // gleiche Skalierung von Höhe und Tiefe halten.)
        let gross = walze(&cfg(|c| {
            c.wellenhoehe = 4.0;
            c.wassertiefe = 6.0;
        }))
        .unwrap();
        let klein = walze(&cfg(|c| {
            c.wellenhoehe = 2.0;
            c.wassertiefe = 3.0;
        }))
        .unwrap();
        assert_eq!(klein.rel.to_bits(), gross.rel.to_bits(), "rel bleibt");
        assert_eq!(
            (klein.roehrenlaenge * 2.0).to_bits(),
            gross.roehrenlaenge.to_bits()
        );
        assert_eq!(
            (klein.roehrenhoehe * 2.0).to_bits(),
            gross.roehrenhoehe.to_bits()
        );
    }

    #[test]
    fn ruhige_welt_steht_nicht_als_walze() {
        // Glatte See: spülend, Wölbung und Röhre bitgenau null.
        let s = walze(&cfg(|c| c.wellenhoehe = 0.0)).unwrap();
        assert_eq!(s.typus, Typus::Spuelend);
        assert_eq!(s.woelbung, 0.0);
        assert_eq!(s.rollend, 0.0);
        assert_eq!(s.roehrenlaenge, 0.0);
        assert_eq!(s.roehrenhoehe, 0.0);
    }

    #[test]
    fn waechter_wehren_unfug() {
        for feld in ["wellenhoehe", "wassertiefe"] {
            let kaputt = match feld {
                "wellenhoehe" => cfg(|c| c.wellenhoehe = 31.0),
                _ => cfg(|c| c.wassertiefe = 0.1),
            };
            let e = walze(&kaputt).expect_err("muss ablehnen");
            assert!(e.contains(feld), "{e}");
        }
        assert!(walze(&cfg(|c| c.wassertiefe = f32::NAN)).is_err());
        assert!(walze(&cfg(|c| c.wellenhoehe = -0.5)).is_err());
        assert!(walze(&cfg(|c| c.wassertiefe = 101.0)).is_err());
    }

    #[test]
    fn zweimal_dieselbe_stelle_bitgleich() {
        let c = cfg(|c| {
            c.wellenhoehe = 2.75;
            c.wassertiefe = 3.25;
        });
        let a = walze(&c).unwrap();
        let b = walze(&c).unwrap();
        assert_eq!(a.rel.to_bits(), b.rel.to_bits());
        assert_eq!(a.typus, b.typus);
        assert_eq!(a.spuelend.to_bits(), b.spuelend.to_bits());
        assert_eq!(a.rollend.to_bits(), b.rollend.to_bits());
        assert_eq!(a.stossend.to_bits(), b.stossend.to_bits());
        assert_eq!(a.roehrenlaenge.to_bits(), b.roehrenlaenge.to_bits());
        assert_eq!(a.roehrenhoehe.to_bits(), b.roehrenhoehe.to_bits());
    }
}
