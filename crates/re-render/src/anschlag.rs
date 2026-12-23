//! M25 Brandung-an-Wänden-Kiste — erster Schlag: Anschlag-Kern (f32).
//!
//! Wo eine laufende Welle auf Mauer, Buhnkopf oder Rumpf trifft,
//! schlägt sie auf: das Wasser steigt die Wand hinauf (Sprunghöhe),
//! und der zerstäubende Schaum fällt später auf dieselbe Matte wie
//! der Brecher-Schaum. Dieser Kern hält die Wirkungen in
//! Haus-Arithmetik zusammen (nur `+ - * / sqrt`, `abs`, `floor`,
//! Clamp und Literale — keine Transzendente, keine Bibliotheks-Laune),
//! damit derselbe Punkt auf jeder Maschine denselben Anschlag meldet.
//!
//! Die Rechnung, Tap für Tap:
//!
//! * **Kamm-Ankunft** — die Welle wandert mit Periode `T = 2π/ω`,
//!   `ω = sqrt(G·k)`, `k = 2π/λ` (Tiefe-Wasser-Relation, dieselbe wie
//!   im Strom-Kern). Wann die Kammlinie die Mauer streift, meldet ein
//!   Dreieck `|2p − 1|` über der Phase `p = bruch(zeit/T)` — Spitze
//!   bei `p = 0`, Null bei halber Periode. Kein Sinus weit und breit;
//!   `floor` ist Rundung, kein Bibliotheksgang.
//! * **Einfall** — nur wer trifft, schlägt: `|strich·norm|` zwischen
//!   Ausbreitungsrichtung und Wandsicht (beide normiert). Parallel
//!   streift die See, senkrecht steht der volle Schlag.
//! * **Schlag** — Kronen-Hinweg (`Kamm − KRONE`, gesättigt) mal
//!   Einfall, nie über eins.
//! * **Sprunghöhe** — `ANLAUF · wellenhoehe · schlag`: die läuft-
//!   Welle-Energie steckt quadratisch im Brechen, aber die Höhe wächst
//!   linear mit der See — gedämpft durch den Anlauf-Faktor, gesättigt,
//!   nie über das Ziel hinausschießend.
//! * **Treffer** — ein Punkt `ueber_wasser` Meter über der Wasserlinie
//!   wird nur benetzt, bis wohin der Sprung reicht: rationale Rampe
//!   über ein Viertel der Sprunghöhe (mit Zehenbreit `KRIECH` für die
//!   Sprühgrenze), jenseits bleibt er trocken.
//! * **Schaum** — `schlag · treffer` (0..=1): die Zahl, die der
//!   Verbraucher auf dieselbe Matte legt wie den Brecher-Schaum.
//!
//! Bewusste, dokumentierte Vereinfachungen dieser Kiste: eine laufende
//! Welle, keine Kreuzsee; senkrechte Wand (Schrägmauern brechen
//! milder); die Sprunghöhe als Mittelwert ihrer Zeit, nicht ihr
//! Spitzen-Aufschlag; kein Rückprall-Feld. Der Verbraucher
//! (Schaum-Matte, Autor-Routine, WGSL-Spiegel) zapft später dieselbe
//! Rechnung.
//!
//! Die Tür `meer.anschlag` meldet den Anschlag Maus und Agentin durch
//! dieselbe Hand. Ein WGSL-Spiegel gehört nicht zum ersten Schlag.

/// Gravitation — derselbe Hauswert wie im Strom-Kern und im
/// Flachwasser-Löser, als Literal, kein Bibliotheksgang.
pub const G: f32 = 9.81;

/// Kreiszahl als Konstante (kein Transzendent-Aufruf).
pub const PI: f32 = core::f32::consts::PI;

/// Die Krone, ab der ein Kamm zu schlagen beginnt: unterhalb dieser
/// Dreieckshöhe hebt die Welle nur still Wasser.
pub const KRONE: f32 = 0.5;

/// Sprunghöhe je Meter See bei vollem senkrechtem Anschlag — ehrlich
/// als grobe Stufe (Lotswände laufen bis ~0,8 · H an, seichte Strände
/// weit weniger; die Mauer steht hier lotrecht im Meer).
pub const ANLAUF: f32 = 0.8;

/// Zehenbreit über der Sprunggrenze reicht die Sprühfahrt noch.
pub const KRIECH: f32 = 0.05;

/// Die Bauvorschrift des Anschlags.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnschlagCfg {
    /// Signifikante Wellenhöhe in Metern (0..=30, Vorgabe 1.5).
    pub wellenhoehe: f32,
    /// Wellenlänge in Metern (1..=20000, Vorgabe 120).
    pub wellenlaenge: f32,
    /// Weltzeit in Sekunden (0..=1e6, Vorgabe 0).
    pub zeit: f32,
    /// Ausbreitungsrichtung der laufenden Welle (x, z) — kein
    /// Nullvektor; der Kern normiert sie selbst.
    pub wellenrichtung: [f32; 2],
    /// Sicht der Wand (x, z), vom Wasser in die Luft zeigend — kein
    /// Nullvektor; senkrecht zum Anschlag steht der volle Schlag,
    /// parallel streift die See. Vorgabe [0, -1].
    pub wandnormal: [f32; 2],
    /// Höhe des gemeldeten Wandpunkts über der Wasserlinie in Metern
    /// (0..=100, Vorgabe 0 — die Wasserlinie selbst).
    pub ueber_wasser: f32,
}

impl Default for AnschlagCfg {
    fn default() -> Self {
        Self {
            wellenhoehe: 1.5,
            wellenlaenge: 120.0,
            zeit: 0.0,
            wellenrichtung: [0.0, 1.0],
            wandnormal: [0.0, -1.0],
            ueber_wasser: 0.0,
        }
    }
}

impl AnschlagCfg {
    /// Güteprüfung — die eine Schranke für Kern und Türen. Meldet den
    /// ersten Übeltäter beim Namen; jede Zahl muss endlich sein.
    pub fn pruefe(&self, name: &str) -> Result<(), String> {
        for (feld, wert) in [
            ("wellenhoehe", self.wellenhoehe),
            ("wellenlaenge", self.wellenlaenge),
            ("zeit", self.zeit),
            ("wellenrichtung.x", self.wellenrichtung[0]),
            ("wellenrichtung.z", self.wellenrichtung[1]),
            ("wandnormal.x", self.wandnormal[0]),
            ("wandnormal.z", self.wandnormal[1]),
            ("ueber_wasser", self.ueber_wasser),
        ] {
            if !wert.is_finite() {
                return Err(format!("{name}: '{feld}' nicht endlich"));
            }
        }
        if !(0.0..=30.0).contains(&self.wellenhoehe) {
            return Err(format!("{name}: 'wellenhoehe' außerhalb 0..=30"));
        }
        if !(1.0..=20000.0).contains(&self.wellenlaenge) {
            return Err(format!("{name}: 'wellenlaenge' außerhalb 1..=20000"));
        }
        if !(0.0..=1_000_000.0).contains(&self.zeit) {
            return Err(format!("{name}: 'zeit' außerhalb 0..=1000000"));
        }
        if !(0.0..=100.0).contains(&self.ueber_wasser) {
            return Err(format!("{name}: 'ueber_wasser' außerhalb 0..=100"));
        }
        if self.wellenrichtung == [0.0, 0.0] {
            return Err(format!("{name}: 'wellenrichtung' ist kein Zeiger"));
        }
        if self.wandnormal == [0.0, 0.0] {
            return Err(format!("{name}: 'wandnormal' ist kein Zeiger"));
        }
        Ok(())
    }
}

/// Das Anschlagbild am Wandpunkt: alle Melde-Zahlen des Kerns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anschlag {
    /// Wellenperiode (Sekunden) — die Kammankunft teilt die Zeit.
    pub periode: f32,
    /// Kamm-Ankunft 0..=1 — Dreiecksspitze, wenn die Kammlinie die
    /// Mauer streift, null bei halber Periode.
    pub kamm: f32,
    /// Einfall 0..=1 — Trefferwinkel: 1 senkrecht, 0 Streifen.
    pub einfall: f32,
    /// Schlag 0..=1 — die gesättigte Wucht des Anlaufs.
    pub schlag: f32,
    /// Sprunghöhe (Meter) — wie hoch das Wasser die Wand anlauft.
    pub sprunghoehe: f32,
    /// Treffer 0..=1 — ob der gemeldete Punkt im Sprung liegt.
    pub treffer: f32,
    /// Schaum 0..=1 — die Matte, die der Verbraucher füllt.
    pub schaum: f32,
}

/// Normiert einen Zeiger (sqrt ist Haus-Arithmetik). Muell fängt
/// bereits die Güteprüfung ab.
fn normiere(z: [f32; 2]) -> [f32; 2] {
    let l = (z[0] * z[0] + z[1] * z[1]).sqrt();
    [z[0] / l, z[1] / l]
}

/// Das Anschlagbild an einem Wandpunkt: Kamm-Ankunft, Einfall und
/// Schlag, Sprunghöhe und Schaum-Anteil. Zug-Reihenfolge ist Teil des
/// Vertrags: erst Periode, dann Phase und Krone, dann die Zeiger-Norm,
/// dann Einfall, Schlag und die Rampe — Tap für Tap.
///
/// Bei glatter See (`wellenhoehe` 0) liegt der Schlag BITGENAU auf
/// null, Sprunghöhe und Schaum ebenfalls: eine ruhige Welt schlägt
/// nicht an.
pub fn anschlag(cfg: &AnschlagCfg) -> Result<Anschlag, String> {
    cfg.pruefe("anschlag")?;
    // Tiefe-Wasser-Relation, dieselbe wie im Strom-Kern.
    let k = 2.0 * PI / cfg.wellenlaenge;
    let omega = (G * k).sqrt();
    let periode = 2.0 * PI / omega;
    // Phase 0..1 (floor ist Rundung, kein Transzendenter), Dreieck
    // mit Spitze bei Kamm-Ankunft.
    let p = cfg.zeit / periode;
    let p = p - p.floor();
    let dreieck = (2.0 * p - 1.0).abs();
    let kamm = ((dreieck - KRONE) / (1.0 - KRONE)).clamp(0.0, 1.0);
    // Einfall: Betrag des Skalarprodukts normierter Zeiger.
    let r = normiere(cfg.wellenrichtung);
    let n = normiere(cfg.wandnormal);
    let einfall = (r[0] * n[0] + r[1] * n[1]).abs().clamp(0.0, 1.0);
    // Der Schlag: Krone mal Einfall, gesättigt — aber nur, wenn
    // überhaupt Wasser läuft: glatte See schlägt nicht an.
    let schlag = if cfg.wellenhoehe > 0.0 {
        (kamm * einfall).clamp(0.0, 1.0)
    } else {
        0.0
    };
    // Sprunghöhe linear in der See, gedämpft, nie über das Ziel.
    let sprunghoehe = (ANLAUF * cfg.wellenhoehe * schlag).clamp(0.0, ANLAUF * 30.0);
    // Treffer-Rampe: volle Fahrt eine Viertel-Sprungbreit unter der
    // Grenze, null jenseits von Grenze plus Zehenbreit. Ohne Sprung
    // (ruhige See, streifender Einfall) benetzt die Wand nicht.
    let band = 0.25 * sprunghoehe + KRIECH;
    let treffer = if sprunghoehe > 0.0 {
        ((sprunghoehe + KRIECH - cfg.ueber_wasser) / band).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let schaum = (schlag * treffer).clamp(0.0, 1.0);
    Ok(Anschlag {
        periode,
        kamm,
        einfall,
        schlag,
        sprunghoehe,
        treffer,
        schaum,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(anpass: impl FnOnce(&mut AnschlagCfg)) -> AnschlagCfg {
        let mut c = AnschlagCfg::default();
        anpass(&mut c);
        c
    }

    #[test]
    fn kamm_kommt_und_geht_wieder() {
        // Bei zeit 0 steht die Spitze (p = 0), bei halber Periode
        // (T/2 ist im Binären exakt) herrscht Ruhe — das Dreieck kann
        // der Kern ohne jeden Sinus melden.
        let rand = anschlag(&cfg(|c| c.zeit = 0.0)).unwrap();
        assert_eq!(rand.kamm, 1.0);
        assert_eq!(rand.schlag, 1.0, "senkrechter Anschlag, volle Krone");
        let stille = anschlag(&cfg(|c| c.zeit = rand.periode / 2.0)).unwrap();
        assert_eq!(stille.kamm, 0.0);
        assert_eq!(stille.schlag, 0.0);
        assert_eq!(stille.schaum, 0.0);
        // Und die Periode stimmt mit der Tiefe-Wasser-Relation:
        // λ = 120 m heißt T ≈ 8,77 s — als Schranke, nicht als Zauber.
        assert!(rand.periode > 8.5 && rand.periode < 9.0, "{}", rand.periode);
    }

    #[test]
    fn einfall_streifen_und_volle_wucht() {
        // Parallel streift die See: Einfall und Schlag liegen exakt
        // auf null (das Skalarprodukt orthogonaler Einheitszeiger).
        let streif = anschlag(&cfg(|c| {
            c.wellenrichtung = [1.0, 0.0];
            c.wandnormal = [0.0, -1.0];
        }))
        .unwrap();
        assert_eq!(streif.einfall, 0.0);
        assert_eq!(streif.schlag, 0.0);
        assert_eq!(streif.schaum, 0.0);
        // Die Laenge der Zeiger darf die Richtung nicht aendern:
        // [0,2] gegen [0,-8] ist senkrechter Anlauf wie [0,1] gegen
        // [0,-1] — dieselbe Wucht, auf null Stellen exakt.
        let senkrecht = anschlag(&cfg(|c| {
            c.wellenrichtung = [0.0, 2.0];
            c.wandnormal = [0.0, -8.0];
        }))
        .unwrap();
        assert_eq!(senkrecht.schlag, 1.0);
        assert!(senkrecht.einfall > 0.999 && senkrecht.einfall <= 1.0);
    }

    #[test]
    fn sprunghoehe_halbiert_bitgenau() {
        // Linear in der See: halbe Höhe, halbe Sprunghöhe — eine
        // Halbierung rundet im Binären exakt.
        let voll = anschlag(&cfg(|c| c.wellenhoehe = 3.0)).unwrap();
        let halb = anschlag(&cfg(|c| c.wellenhoehe = 1.5)).unwrap();
        assert_eq!(
            (halb.sprunghoehe * 2.0).to_bits(),
            voll.sprunghoehe.to_bits()
        );
        // Und nie über das Ziel: 30 m See bei voller Wucht laufen
        // hoechstens 0,8·30 = 24 m an.
        let sturm = anschlag(&cfg(|c| c.wellenhoehe = 30.0)).unwrap();
        assert_eq!(sturm.sprunghoehe, ANLAUF * 30.0);
    }

    #[test]
    fn punkt_ueber_dem_sprung_bleibt_trocken() {
        // Volle Wucht bei 2 m See: Sprunghöhe = 0,8·2·1 = 1,6 m. Ein
        // Punkt auf der Wasserlinie trifft voll, einer knapp über der
        // Grenze ist trocken, dazwischen liegt die Rampe.
        let fuss = anschlag(&cfg(|c| c.wellenhoehe = 2.0)).unwrap();
        assert_eq!(fuss.treffer, 1.0);
        assert_eq!(fuss.schaum, 1.0);
        assert!((fuss.sprunghoehe - 1.6).abs() < 1e-6, "{fuss:?}");
        let hoch = anschlag(&cfg(|c| {
            c.wellenhoehe = 2.0;
            c.ueber_wasser = 1.6 + KRIECH;
        }))
        .unwrap();
        assert_eq!(hoch.treffer, 0.0);
        assert_eq!(hoch.schaum, 0.0);
        // Auf der Rampe dazwischen sinkt der Treffer stetig — eine
        // Viertel-Sprungbreite unter der Grenze herrscht noch volle
        // Fahrt, knapp darunter liegt die Mitte.
        assert!(hoch.treffer < fuss.treffer);
        let mitte = anschlag(&cfg(|c| {
            c.wellenhoehe = 2.0;
            c.ueber_wasser = 1.3;
        }))
        .unwrap();
        assert!(mitte.treffer > 0.0 && mitte.treffer < 1.0, "{mitte:?}");
    }

    #[test]
    fn ruhige_welt_schlaegt_nicht_an() {
        // Glatte See: Schlag, Sprung und Schaum liegen bitgenau auf
        // null — die Ruhe schlägt nicht an.
        let s = anschlag(&cfg(|c| c.wellenhoehe = 0.0)).unwrap();
        assert_eq!(s.schlag, 0.0);
        assert_eq!(s.sprunghoehe, 0.0);
        assert_eq!(s.schaum, 0.0);
        assert_eq!(s.treffer, 0.0);
    }

    #[test]
    fn schlag_waechst_mit_dem_einfall() {
        let mut letzter = -1.0f32;
        for richtung in [[1.0f32, 0.0], [0.7, 0.7], [0.3, 0.95], [0.0, 1.0]] {
            let s = anschlag(&cfg(|c| {
                c.wellenrichtung = richtung;
                c.wandnormal = [0.0, -1.0];
            }))
            .unwrap();
            // Zeit 0 heißt volle Krone — der Schlag folgt dem Einfall.
            assert!(s.schlag > letzter, "Einfall muss tragen: {richtung:?}");
            letzter = s.schlag;
        }
    }

    #[test]
    fn waechter_wehren_unfug() {
        for feld in [
            "wellenhoehe",
            "wellenlaenge",
            "zeit",
            "wellenrichtung",
            "wandnormal",
            "ueber_wasser",
        ] {
            let kaputt = match feld {
                "wellenhoehe" => cfg(|c| c.wellenhoehe = 31.0),
                "wellenlaenge" => cfg(|c| c.wellenlaenge = 0.0),
                "zeit" => cfg(|c| c.zeit = -1.0),
                "wellenrichtung" => cfg(|c| c.wellenrichtung = [0.0, 0.0]),
                "wandnormal" => cfg(|c| c.wandnormal = [f32::NAN, 0.0]),
                _ => cfg(|c| c.ueber_wasser = 101.0),
            };
            let e = anschlag(&kaputt).expect_err("muss ablehnen");
            assert!(e.contains(feld) || e.contains("wandnormal.x"), "{e}");
        }
        assert!(anschlag(&cfg(|c| c.zeit = 1e7)).is_err());
        assert!(anschlag(&cfg(|c| c.wellenlaenge = 30000.0)).is_err());
    }

    #[test]
    fn zweimal_dieselbe_mauer_bitgleich() {
        let c = cfg(|c| {
            c.wellenhoehe = 2.25;
            c.wellenlaenge = 133.0;
            c.zeit = 6.5;
            c.wellenrichtung = [-1.0, 2.5];
            c.wandnormal = [0.4, -1.2];
            c.ueber_wasser = 0.75;
        });
        let a = anschlag(&c).unwrap();
        let b = anschlag(&c).unwrap();
        assert_eq!(a.periode.to_bits(), b.periode.to_bits());
        assert_eq!(a.kamm.to_bits(), b.kamm.to_bits());
        assert_eq!(a.einfall.to_bits(), b.einfall.to_bits());
        assert_eq!(a.schlag.to_bits(), b.schlag.to_bits());
        assert_eq!(a.sprunghoehe.to_bits(), b.sprunghoehe.to_bits());
        assert_eq!(a.treffer.to_bits(), b.treffer.to_bits());
        assert_eq!(a.schaum.to_bits(), b.schaum.to_bits());
    }
}
