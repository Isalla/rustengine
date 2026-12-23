//! M25 Kiste 1 — Brechungs-Kern der Wasseroberfläche (f32): der
//! Allein-Wohnort der Schirm-Raum-Parallaxe, des Fresnel-Gewichts und
//! des Tiefen-Fades (Muster: `ocean`, dessen WGSL-Spiegel `brechung`
//! in `re_wgpu::BrechungGpu` Schritt für Schritt mitgeht).
//!
//! Der Durchgang: die Szene OHNE Wasser läuft in ein Zusatz-Bild;
//! jeder Wasserpixel sampelt es um `Brechung::versatz` Meter
//! Schirm-Raum-Versatz — der scheinbare Grund unter der Wasserober-
//! fläche liegt näher am Lot als der echte, weil das Licht am Über-
//! gang bricht (Vektorform des Snellius: `sqrt` und Grundrechen-
//! arten, keine Winkel). Das Fresnel-Gewicht [`brechung::fresnel`]
//! (Schlick-Polynom) mischt die bestehende Spiegelung dazu, der
//! Tiefen-Fade [`brechungsdurchlaessigkeit`] lässt den Grund mit
//! wachsender Wassersäule im Licht sterben (Beer-Lambert, als
//! rationale Form `1/(1+x)` ohne Exponentialfunktion — dieselbe
//! Näherung, die die Dämpfung im Haus schon kennen; monoton, bei 0
//! Eins, gegen Unendlich Null).
//!
//! Determinismus-Zusagen: nur `+ - * / sqrt`, `min`/`max` — keine
//! Transzendenten, keine Bibliotheks-Laune; der Spiegel hält
//! Gitter-Parität ohne Toleranz, wo die Rechnung exakt ist.

/// Brechungsverhältnis Luft→Wasser (1/1.333): das Lot-Verhältnis der
/// Richtungsänderung am Übergang.
pub const N_LOT: f32 = 0.75;

/// Fresnel-Grundreflexion Wasser bei senkrechtem Blick (physikalisch
/// ~0.02 für die Luft-Wasser-Grenze).
pub const F0_WASSER: f32 = 0.02;

/// Obergrenze der Wasserhöhe über dem Grund (Meter) — jenseits davon
/// verliert die Parallaxe den Sinn; ehrliche Absage statt Raten.
pub const TIEFE_MAX: f32 = 10_000.0;

/// Untergrenze des Einfallswinkel-Kosinus — unter `cos` 0.02 (~89°)
/// dividiert die Parallaxe in die Unendlichkeit; solche Pixel sind
/// Grenzfälle, keine Sonden.
pub const COS_MIN: f32 = 0.02;

/// Die Optik des Wassers: wie tief das Licht in jedem Kanal greift,
/// bevor ihm die Trübung das Leben schwer macht. Reines Wasser lässt
/// Rot zuerst sterben (Küste: grünliches Klar, Tiefe: Blaugrün und
/// finster); `truebung` (Trübung, 1 = klar) skaliert alle Kanäle —
/// eine Handvoll Sediment und die Welt verdüstert sich sichtbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BrechungOptik {
    /// Extinktion Koeffizient je Kanal (1/m) — Rot am schwächsten.
    pub rot: f32,
    pub gruen: f32,
    pub blau: f32,
    /// Klarheit 0..=1 (1 = kristallklar); Werte darüber klemmen.
    pub truebung: f32,
}

impl Default for BrechungOptik {
    /// Klare Küstenoptik: Rot stirbt zuerst, Blau am spätesten.
    fn default() -> Self {
        Self {
            rot: 0.12,
            gruen: 0.055,
            blau: 0.025,
            truebung: 1.0,
        }
    }
}

impl BrechungOptik {
    /// Der Kern wacht mit: alle Werte endlich, Extinktion nicht
    /// negativ, Trübung in 0..=1 (darüber geklemmt, wie im Haus
    /// üblich); Negativwerte sind ein Fehler, kein Schweigen.
    pub fn pruefe(&self, name: &str) -> Result<(), String> {
        for (key, wert) in [
            ("rot", self.rot),
            ("gruen", self.gruen),
            ("blau", self.blau),
            ("truebung", self.truebung),
        ] {
            if !wert.is_finite() {
                return Err(format!("{name}: Optik-Kanal {key} nicht endlich"));
            }
            if wert < 0.0 {
                return Err(format!("{name}: Optik-Kanal {key} negativ"));
            }
        }
        Ok(())
    }
}

/// Das Ergebnis eines Brechungs-Abtasters: der Schirm-Raum-Versatz
/// in Weltmetern (die scheinbare Grundstelle = echte Grundstelle +
/// Versatz, waagerecht zum Lot), das Fresnel-Gewicht der Spiegelung
/// und die Durchlässigkeit je Kanal über die durchlichtete Strecke.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brechung {
    /// Schirm-Raum-Versatz in Metern (x, z) — zur Projektion auf
    /// Pixel bringt der Verbraucher die Schirmgröße ein.
    pub versatz: (f32, f32),
    /// Fresnel-Gewicht 0..=1: Anteil der Spiegelung an diesem Pixel.
    pub fresnel: f32,
    /// Durchlässigkeit je Kanal 0..=1: Anteil des Grundes, der durch
    /// die Wassersäule ans Auge findet.
    pub durchlaessigkeit: [f32; 3],
}

/// Der Brechungs-Abtaster: Oberflächennormale (x, y, z — y ist das
/// Lot, Hauskonvention wie in `ocean`), Wasserhöhe `tiefe` über dem
/// Grund, Einfallswinkel-Kosinus `cos` der Blickrichtung gegen das
/// Lot und die `optik`. Wacht mit ehrlicher Absage; liefert [`Brechung`].
///
/// Die Parallaxen-Regel (dokumentierte Mittelung, keine Optik-
/// vorlesung): der scheinbare Grund liegt um den Bruchteil `N_LOT`
/// flacher, also wandert die Samplestelle um `tiefe · (1 − N_LOT) ·
/// n.xz / cos` Meter in Richtung der geneigten Oberfläche — die
/// Waagerecht-Anteile der EINHEITS-Normalen, also wächst der Versatz
/// mit dem Kippungsgrad und ist bei ebener Fläche exakt Null.
pub fn brechung(
    normale: [f32; 3],
    tiefe: f32,
    cos: f32,
    optik: &BrechungOptik,
) -> Result<Brechung, String> {
    let name = "meer.brechung";
    if normale.iter().any(|w| !w.is_finite()) {
        return Err(format!("{name}: Normalenkomponente nicht endlich"));
    }
    let laenge =
        (normale[0] * normale[0] + normale[1] * normale[1] + normale[2] * normale[2]).sqrt();
    if !laenge.is_finite() || laenge <= 0.0 {
        return Err(format!("{name}: Normale hat keinen Betrag"));
    }
    if !(tiefe.is_finite() && (0.0..=TIEFE_MAX).contains(&tiefe)) {
        return Err(format!(
            "{name}: Wasserhoehe jenseits von 0..={TIEFE_MAX} m"
        ));
    }
    if !(cos.is_finite() && (COS_MIN..=1.0).contains(&cos)) {
        return Err(format!("{name}: Einfallskosinus auerhalb 0.02..=1"));
    }
    optik.pruefe(name)?;
    let n = [
        normale[0] / laenge,
        normale[1] / laenge,
        normale[2] / laenge,
    ];
    // Die durchlichtete Strecke: die Wassersäule entlang des Lots,
    // geneigt verlängert sie sich um 1/cos (Sekanten-Regel).
    let strecke = tiefe / cos;
    Ok(Brechung {
        versatz: (
            tiefe * (1.0 - N_LOT) * n[0] / cos,
            tiefe * (1.0 - N_LOT) * n[2] / cos,
        ),
        fresnel: fresnel(cos),
        durchlaessigkeit: brechungsdurchlaessigkeit(strecke, optik),
    })
}

/// Fresnel-Gewicht der Spiegelung (Schlick-Polynom, cos zwischen
/// [`COS_MIN`] und 1): bei senkrechtem Blick `F0_WASSER`, bei
/// Streifblick 1.0 — monoton dazwischen. Nur Multiplikation.
pub fn fresnel(cos: f32) -> f32 {
    let c = cos.clamp(COS_MIN, 1.0);
    let u = 1.0 - c;
    let u2 = u * u;
    let u4 = u2 * u2;
    let f = F0_WASSER + (1.0 - F0_WASSER) * (u4 * u);
    f.min(1.0)
}

/// Beer-Lambert-Durchlässigkeit als rationale Form: `1/(1+k*d*3/
/// truebung)` je Kanal — bei `d` 0 genau 1.0, monoton fallend,
/// immer in 0..=1, ohne Transzendente. `strecke` ist die durch-
/// lichtete Wassersäule  (Meter), `optik.truebung` > 0 erwartet.
pub fn brechungsdurchlaessigkeit(strecke: f32, optik: &BrechungOptik) -> [f32; 3] {
    let d = strecke.max(0.0);
    let tr = optik.truebung.clamp(1e-3, 1.0);
    let st = d * 3.0 / tr;
    [
        1.0 / (1.0 + optik.rot * st),
        1.0 / (1.0 + optik.gruen * st),
        1.0 / (1.0 + optik.blau * st),
    ]
}

/// Die Sicht-Tiefe je Kanal (Meter): die Wassersäule, die diesem Kanal
/// nur noch ein Viertel seines Oberflächenlichts durchlässt (M25
/// Kiste 5 — die Zahl hinter dem Regler, nach der Taucher fragen).
/// Die rationale Beer-Form liefert sie exakt: `1/(1 + k·d·3/tr) =
/// 1/4` stellt man zu `d = tr/k` um — Grundrechenarten allein, kein
/// Logarithmus, keine Transzendente. Ein Kanal ohne Extinktion (`k` 0)
/// stirbt nie; für ihn meldet der Kern [`TIEFE_MAX`] als ehrliches
/// „unbegrenzt", eine zugeschwollene Säule (`truebung` 0) die Tiefe 0.
pub fn sicht_tiefe(optik: &BrechungOptik) -> [f32; 3] {
    let tr = optik.truebung.clamp(0.0, 1.0);
    [optik.rot, optik.gruen, optik.blau].map(|k| {
        if k <= 0.0 {
            TIEFE_MAX
        } else {
            (tr / k).clamp(0.0, TIEFE_MAX)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ebene_flaeche_ohne_parallaxe() {
        // Senkrechtblick auf eine ebene Flaeche: kein Versatz,
        // Grundreflexion, und durch Nulltiefe ist alles exakt 1.
        let b = brechung([0.0, 1.0, 0.0], 0.0, 1.0, &BrechungOptik::default()).unwrap();
        assert_eq!(b.versatz, (0.0, 0.0));
        assert_eq!(b.fresnel, F0_WASSER);
        assert_eq!(b.durchlaessigkeit, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn kippung_und_tiefe_skalieren_den_versatz() {
        let o = BrechungOptik::default();
        let klein = brechung([0.1, 1.0, 0.0], 2.0, 1.0, &o).unwrap();
        let gross = brechung([0.3, 1.0, 0.0], 2.0, 1.0, &o).unwrap();
        assert!(gross.versatz.0 > klein.versatz.0);
        assert!(klein.versatz.0 > 0.0);
        // Zweierpotenz-Tiefen skalieren bitgenau (0.25 ist exakt).
        let eins = brechung([0.3, 1.0, 0.2], 1.0, 1.0, &o).unwrap();
        let vier = brechung([0.3, 1.0, 0.2], 4.0, 1.0, &o).unwrap();
        assert_eq!(vier.versatz.0, 4.0 * eins.versatz.0);
        assert_eq!(vier.versatz.1, 4.0 * eins.versatz.1);
    }

    #[test]
    fn schraeger_blick_verlaengert_die_saeule() {
        let o = BrechungOptik::default();
        let grad = brechung([0.2, 1.0, 0.0], 3.0, 1.0, &o).unwrap();
        let schief = brechung([0.2, 1.0, 0.0], 3.0, 0.5, &o).unwrap();
        assert!(schief.fresnel > grad.fresnel, "Streifblick spiegelt mehr");
        assert!(schief.durchlaessigkeit[0] < grad.durchlaessigkeit[0]);
        assert!(
            schief.versatz.0 > grad.versatz.0,
            "1/cos blaest die Parallaxe auf"
        );
    }

    #[test]
    fn rot_stirbt_zuerst_und_truebung_droelt() {
        let klar = BrechungOptik::default();
        let d = brechungsdurchlaessigkeit(10.0, &klar);
        assert!(d[0] < d[1] && d[1] < d[2], "Rot weicht zuerst: {d:?}");
        assert!(d.iter().all(|w| *w > 0.0 && *w < 1.0));
        let truebe = BrechungOptik {
            truebung: 0.25,
            ..BrechungOptik::default()
        };
        let t = brechungsdurchlaessigkeit(10.0, &truebe);
        assert!(t[0] < d[0] && t[2] < d[2], "Trübung dunkelt jeden Kanal");
        // Monotonie ueber die Strecke, und bei 0 Null-Identitaet.
        assert_eq!(brechungsdurchlaessigkeit(0.0, &klar), [1.0, 1.0, 1.0]);
        let mut letzter = brechungsdurchlaessigkeit(0.0, &klar);
        for meter in 1..40 {
            let n = brechungsdurchlaessigkeit(meter as f32, &klar);
            assert!(n[0] <= letzter[0] && n[2] <= letzter[2]);
            letzter = n;
        }
    }

    #[test]
    fn fresnel_klemmt_und_steigt() {
        assert_eq!(fresnel(1.0), F0_WASSER);
        assert!(fresnel(0.5) > fresnel(0.9));
        assert!(fresnel(0.001) > fresnel(0.1), "unter COS_MIN geklemmt");
        assert!(fresnel(2.0) >= F0_WASSER, "ueber 1 geklemmt");
        assert!((fresnel(COS_MIN) - 0.906).abs() < 0.01);
        assert!(fresnel(0.3) <= 1.0);
    }

    #[test]
    fn sicht_tiefe_stirbt_rot_zuerst() {
        // Klare Kuestenoptik: die rote Saeule ist die kuerzeste, die
        // blaue die langste — dieselbe Reihenfolge wie im Fade.
        let o = BrechungOptik::default();
        let s = sicht_tiefe(&o);
        assert!(s[0] < s[1] && s[1] < s[2], "{s:?}");
        assert!(s.iter().all(|w| *w > 0.0 && *w <= TIEFE_MAX));
        // Blind nachgeprueft: bei der gemeldeten Saeule muss der Fade
        // genau beim Viertel liegen (die Form ist rational, kein Rest).
        let kanale = [o.rot, o.gruen, o.blau];
        for i in 0..3 {
            let viertel = if kanale[i] <= 0.0 { 1.0 } else { 0.25 };
            let durch = brechungsdurchlaessigkeit(s[i], &o);
            assert!(
                (durch[i] - viertel).abs() < 1e-5,
                "Kanal {i} bei {} m: {} statt {viertel}",
                s[i],
                durch[i]
            );
        }
    }

    #[test]
    fn sicht_tiefe_halbiert_bitgenau_mit_der_truebung() {
        // Die klare Saeule ist exakt doppelt so lang wie die halb
        // getruebte — eine Halbierung rundet im Binaren exakt.
        let klar = sicht_tiefe(&BrechungOptik::default());
        let trib = sicht_tiefe(&BrechungOptik {
            truebung: 0.5,
            ..BrechungOptik::default()
        });
        for (k, t) in klar.iter().zip(trib) {
            assert_eq!((t * 2.0).to_bits(), k.to_bits(), "{klar:?} vs {trib:?}");
        }
    }

    #[test]
    fn sicht_tiefe_kennt_die_raender() {
        // Kein Kanal stirbt -> unbegrenzt (TIEFE_MAX als ehrliche
        // Meldung); zugeschwollene Truebung -> null Sicht.
        let weit = sicht_tiefe(&BrechungOptik {
            rot: 0.0,
            gruen: 0.0,
            blau: 0.0,
            truebung: 1.0,
        });
        assert_eq!(weit, [TIEFE_MAX; 3]);
        let zu = sicht_tiefe(&BrechungOptik {
            truebung: 0.0,
            ..BrechungOptik::default()
        });
        assert_eq!(zu, [0.0; 3]);
        // Truebung ueber eins klemmt auf 1, negative Extinktion gilt
        // als unbegrenzt (der Kern rechnet nicht mit Gegenlicht).
        let ueber = sicht_tiefe(&BrechungOptik {
            truebung: 3.0,
            ..BrechungOptik::default()
        });
        let klar = sicht_tiefe(&BrechungOptik::default());
        assert_eq!(ueber, klar);
    }

    #[test]
    fn waechter_wehren_unfug() {
        let o = BrechungOptik::default();
        assert!(brechung([0.0, 0.0, 0.0], 1.0, 1.0, &o).is_err());
        assert!(brechung([0.0, 1.0, f32::NAN], 1.0, 1.0, &o).is_err());
        assert!(brechung([0.0, 1.0, 0.0], -1.0, 1.0, &o).is_err());
        assert!(brechung([0.0, 1.0, 0.0], TIEFE_MAX + 1.0, 1.0, &o).is_err());
        assert!(brechung([0.0, 1.0, 0.0], 1.0, 0.01, &o).is_err());
        assert!(brechung([0.0, 1.0, 0.0], 1.0, 1.1, &o).is_err());
        let gift = BrechungOptik {
            rot: -0.1,
            ..BrechungOptik::default()
        };
        assert!(brechung([0.0, 1.0, 0.0], 1.0, 1.0, &gift).is_err());
    }
}
