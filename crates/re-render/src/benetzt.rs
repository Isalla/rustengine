//! M25 Kiste 5 — Befeuchtungs-Kern (f32): der dunkler werdende Grund.
//!
//! Volle Erde, Sand und Beton sind oben offen: zwischen den Körnern
//! sitzt Luft, und jedes Korn wirft einen Teil des Lichts zurück, ehe
//! es verschluckt wird — darum ist trockener Sand hell. Ein Wasserfilm
//! schließt die Lücken: das Licht bricht in den Film ein, trifft ein
//! zweites Mal auf ein Korn, ein drittes, und ein Gutteil kehrt nicht
//! mehr heraus (Totalreflexion im Film hält es gefangen). Der Grund
//! dunkelt; und weil der Film obenauf liegt, spiegelt er dazu noch
//! das Himmelslicht — nasser Sand ist dunkler *und* glatter.
//!
//! Dieser Kern hält diese zwei Wirkungen in Haus-Arithmetik zusammen:
//! ein Dämpfungs-Faktor `1 − DUNKEL_MAX · saugkraft · feuchte`, eine
//! kühle Beimischung des Films und ein Glanz, der mit der Nässe
//! linear aus der trockenen Haut tritt. Keine Transzendente, keine
//! Wurzel, keine Rundungs-Laune — nur `+ - * /` und `clamp` in fester
//! Zug-Reihenfolge, damit dieselbe Nässe auf jeder Maschine dasselbe
//! Grau gibt.
//!
//! Die Tür `meer.befeuchtung` meldet diese Zahlen Maus und Agentin
//! durch dieselbe Hand; verbraucht wird sie in M16s Material-Graph
//! (der Szenen-Eingang `feuchte` zapft dieselbe Matte). Der Ehrlich-
//! keit halber: die *Farbe* des nassen Grunds ist hier ein Look-Modell
//! mit gemessenen Konstanten, keine gemessene BRDF, und Eigenlicht-
//! Brechung im Film steckt nur als Beimischung drin.

/// Der größte Anteil des Lichts, den ein ganz nasser, ganz saugender
/// Grund verliert (`saugkraft` 1, `feuchte` 1): 75 % weniger Rückwurf.
/// Sand verliert so viel, Fels weniger — die Skala liegt bei
/// [`BenetzCfg::saugkraft`].
pub const DUNKEL_MAX: f32 = 0.75;

/// Die kühle Farbe des Wasserfilms selbst (linear, 0..=1): Licht, das
/// den Film durchgelaufen hat, kommt blaugrün zurück — die Pfütze, die
/// den Himmel holt.
pub const FILM_TINT: [f32; 3] = [0.10, 0.24, 0.28];

/// Die Bauvorschrift der Benetzung.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BenetzCfg {
    /// Nässe 0..=1 (Vorgabe 0): 0 = staubtrocken, 1 = Film steht.
    pub feuchte: f32,
    /// Saugkraft 0..=1 (Vorgabe 0.55): wie tief der Grund die Nässe
    /// schluckt — Sand 0.7, Fels 0.4, lackiertes Holz 0.05.
    pub saugkraft: f32,
    /// Beimischung des Films 0..=1 (Vorgabe 0.12): wie stark das
    /// kühle Pfützenlicht in die Albedo zieht.
    pub beimischung: f32,
    /// Film-Glanz 0..=1 (Vorgabe 0.4): die Spiegelschicht, die die
    /// nasse Haut über die raue trockene legt.
    pub film_glanz: f32,
}

impl Default for BenetzCfg {
    fn default() -> Self {
        Self {
            feuchte: 0.0,
            saugkraft: 0.55,
            beimischung: 0.12,
            film_glanz: 0.4,
        }
    }
}

impl BenetzCfg {
    /// Güteprüfung: jede Zahl endlich und in 0..=1 — die eine Schranke
    /// für Kern und Türen. Meldet den ersten Übeltäter beim Namen.
    pub fn pruefe(&self, name: &str) -> Result<(), String> {
        for (feld, wert) in [
            ("feuchte", self.feuchte),
            ("saugkraft", self.saugkraft),
            ("beimischung", self.beimischung),
            ("film_glanz", self.film_glanz),
        ] {
            if !wert.is_finite() {
                return Err(format!("{name}: '{feld}' nicht endlich"));
            }
            if !(0.0..=1.0).contains(&wert) {
                return Err(format!("{name}: '{feld}' ausserhalb 0..=1"));
            }
        }
        Ok(())
    }
}

/// Der genässte Grund: die Albedo, die der Shader zeigt, der Glanz,
/// den der Film dazu legt, und der Dämpfungs-Faktor, der beides
/// zusammenhält (Melde- und Debug-Zahl in einer).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Benetzt {
    /// Lineare Albedo des nassen Grunds (je Kanal 0..=1).
    pub albedo: [f32; 3],
    /// Glanz 0..=1 des Films (0 = so rauh wie trocken).
    pub glanz: f32,
    /// Dämpfungs-Faktor 0..=1, mit dem die Basis gedämpft wurde.
    pub dunkel: f32,
}

/// Der dunkler werdende Grund: `basis` ist die trockene lineare Albedo
/// (je Kanal 0..=1), `cfg` die Nässe und ihr Charakter. Erst dämpft
/// der Faktor, dann mischt der Film kühl bei, zuletzt klemmt jede
/// Spalte auf 0..=1 — in dieser Reihenfolge, auf jeder Maschine.
///
/// Bei `feuchte` 0 bleibt die Basis BITGENAU liegen (Faktor 1,
/// Mischung 0), der Glanz fällt auf exakt 0: eine trockene Welt wird
/// durch diese Rechnung nicht um eine Bitstelle bewegt.
pub fn benetzt(basis: [f32; 3], cfg: &BenetzCfg) -> Result<Benetzt, String> {
    cfg.pruefe("benetzt")?;
    for (feld, wert) in basis.iter().enumerate() {
        if !wert.is_finite() {
            return Err(format!("benetzt: Basis-Kanal {feld} nicht endlich"));
        }
        if !(0.0..=1.0).contains(wert) {
            return Err(format!("benetzt: Basis-Kanal {feld} ausserhalb 0..=1"));
        }
    }
    let dunkel = (1.0 - DUNKEL_MAX * cfg.saugkraft * cfg.feuchte).clamp(0.0, 1.0);
    let mischung = (cfg.beimischung * cfg.feuchte).clamp(0.0, 1.0);
    let albedo = [
        ((basis[0] * dunkel) * (1.0 - mischung) + FILM_TINT[0] * mischung).clamp(0.0, 1.0),
        ((basis[1] * dunkel) * (1.0 - mischung) + FILM_TINT[1] * mischung).clamp(0.0, 1.0),
        ((basis[2] * dunkel) * (1.0 - mischung) + FILM_TINT[2] * mischung).clamp(0.0, 1.0),
    ];
    Ok(Benetzt {
        albedo,
        glanz: (cfg.film_glanz * cfg.feuchte).clamp(0.0, 1.0),
        dunkel,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sand() -> [f32; 3] {
        [0.62, 0.55, 0.42]
    }

    #[test]
    fn staubtrocken_bleibt_bitgenau() {
        // Nässe 0 darf die Welt nicht anfassen: Albedo unverändert Bit
        // für Bit, Glanz exakt null, Faktor exakt eins.
        let b = benetzt(sand(), &BenetzCfg::default()).unwrap();
        assert_eq!(b.albedo, sand());
        assert_eq!(b.glanz, 0.0);
        assert_eq!(b.dunkel, 1.0);
    }

    #[test]
    fn nasser_sand_dunkelt_und_glaenzt() {
        let nass = benetzt(
            sand(),
            &BenetzCfg {
                feuchte: 1.0,
                ..Default::default()
            },
        )
        .unwrap();
        let summe_trocken: f32 = sand().iter().sum();
        let summe_nass: f32 = nass.albedo.iter().sum();
        assert!(
            summe_nass < summe_trocken,
            "nasser Sand muss dunkler sein: {nass:?}"
        );
        assert!(nass.albedo.iter().all(|w| (0.0..=1.0).contains(w)));
        assert_eq!(nass.glanz, 0.4);
        // Der Film zieht kuehl bei: relativ zum Rot hebt der Blauanteil
        // sich ueber die trockene Haut (absolut bleibt Sand braun).
        let trocken = benetzt(sand(), &BenetzCfg::default()).unwrap();
        assert!(
            nass.albedo[2] * trocken.albedo[0] > nass.albedo[0] * trocken.albedo[2],
            "pfützenkühl: {nass:?}"
        );
    }

    #[test]
    fn mehr_nässe_dunkelt_mehr_und_glättert() {
        let vorher = sand();
        for paar in [(0.1f32, 0.4f32), (0.4, 0.8), (0.8, 1.0)] {
            let leicht = benetzt(
                vorher,
                &BenetzCfg {
                    feuchte: paar.0,
                    ..Default::default()
                },
            )
            .unwrap();
            let schwer = benetzt(
                vorher,
                &BenetzCfg {
                    feuchte: paar.1,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(schwer.dunkel < leicht.dunkel, "monoton dunkler");
            assert!(schwer.glanz > leicht.glanz, "monoton glatter");
        }
    }

    #[test]
    fn halbe_nässe_halbiert_den_glattzug() {
        // Der Glanz ist linear in der Nässe — und eine Hälfte ist im
        // Binären exakt: bitgenaue Hälfte des vollen Film-Glanzes.
        let voll = benetzt(
            sand(),
            &BenetzCfg {
                feuchte: 1.0,
                ..Default::default()
            },
        )
        .unwrap();
        let halb = benetzt(
            sand(),
            &BenetzCfg {
                feuchte: 0.5,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(halb.glanz.to_bits(), (0.5f32 * 0.4f32).to_bits());
        assert_eq!((voll.glanz * 0.5).to_bits(), halb.glanz.to_bits());
    }

    #[test]
    fn saugkraft_unterscheidet_sand_und_fels() {
        let cfg = |saugkraft: f32| BenetzCfg {
            feuchte: 1.0,
            saugkraft,
            ..Default::default()
        };
        let kies = benetzt(sand(), &cfg(0.7)).unwrap();
        let fels = benetzt(sand(), &cfg(0.2)).unwrap();
        assert!(
            kies.dunkel < fels.dunkel,
            "Sand schluckt mehr: {kies:?} {fels:?}"
        );
        // Holz mit Saugkraft 0.05 bleibt nahe an der trockenen Haut.
        let lack = benetzt(sand(), &cfg(0.05)).unwrap();
        assert!(lack.dunkel > 0.95, "fast ungenässt: {lack:?}");
    }

    #[test]
    fn weisse_wand_klemmt_nicht_ueber_eins() {
        let b = benetzt(
            [1.0, 1.0, 1.0],
            &BenetzCfg {
                feuchte: 1.0,
                saugkraft: 0.0,
                beimischung: 1.0,
                film_glanz: 1.0,
            },
        )
        .unwrap();
        assert!(b.albedo.iter().all(|w| *w <= 1.0), "{b:?}");
        assert_eq!(b.glanz, 1.0);
        assert_eq!(b.dunkel, 1.0);
    }

    #[test]
    fn waechter_wehren_unfug() {
        for feld in ["feuchte", "saugkraft", "beimischung", "film_glanz"] {
            let mut cfg = BenetzCfg {
                feuchte: 0.5,
                ..Default::default()
            };
            match feld {
                "feuchte" => cfg.feuchte = 1.5,
                "saugkraft" => cfg.saugkraft = -0.1,
                "beimischung" => cfg.beimischung = f32::NAN,
                _ => cfg.film_glanz = f32::INFINITY,
            }
            let e = benetzt(sand(), &cfg).expect_err("muss ablehnen");
            assert!(e.contains(feld), "{e}");
        }
        for basis in [[f32::NAN, 0.5, 0.5], [0.5, 1.2, 0.5], [0.5, 0.5, -0.01]] {
            assert!(benetzt(basis, &BenetzCfg::default()).is_err());
        }
    }

    #[test]
    fn zweimal_dieselbe_nässe_bitgleich() {
        let cfg = BenetzCfg {
            feuchte: 0.37,
            saugkraft: 0.66,
            beimischung: 0.21,
            film_glanz: 0.53,
        };
        let a = benetzt(sand(), &cfg).unwrap();
        let b = benetzt(sand(), &cfg).unwrap();
        assert_eq!(a.albedo[0].to_bits(), b.albedo[0].to_bits());
        assert_eq!(a.albedo[1].to_bits(), b.albedo[1].to_bits());
        assert_eq!(a.albedo[2].to_bits(), b.albedo[2].to_bits());
        assert_eq!(a.glanz.to_bits(), b.glanz.to_bits());
        assert_eq!(a.dunkel.to_bits(), b.dunkel.to_bits());
    }
}
