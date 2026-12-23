//! M25 Strömungs-Kiste — erster Schlag: Driftfeld-Kern (f32).
//!
//! Wasser bewegt sich langsam — und diese Bewegung soll man *fühlen*
//! können: eine Oberflächenströmung, die Schwimmer und Treibgut
//! treibt, ein Sog, der nach unten zieht, und ein Riss, der in der
//! Brandungszone seewärts durch die Brecher trägt. Der Kern hält die
//! drei Wirkungen in Haus-Arithmetik zusammen (nur `+ - * / sqrt`,
//! Clamp und Literale — keine Transzendente, keine Bibliotheks-Laune),
//! damit dieselbe Stelle auf jeder Maschine denselben Strom gibt.
//!
//! Die drei Anteile:
//!
//! * **Wind-Drift** — `wind · STROM_FAKTOR`, dieselbe Wahrheit wie
//!   M14s grober Wind-Faktor in `schwimmen`: eine Windhose schiebt
//!   die Deckwasserschicht, Richtung frei.
//! * **Wellen-Drift** (Stokes-Drift erster Ordnung) — `a²·ω·k` mit
//!   `a = wellenhoehe/2`, `ω = sqrt(G·k)`, `k = 2π/wellenlaenge`:
//!   die wandernden Wellen werfen die Oberfläche in Ausbreitungs-
//!   richtung, also an Land. Quadratisch in der Höhe — doppelte
//!   Dünung, vierfacher Schubs.
//! * **Riss** — die Rückkehr des Wassers zum weiten Meer sucht sich
//!   Kanäle durch die Brandung: `RISS_MAX · riss_dichte ·
//!   (1 − fetch_faktor)`, gerichtet seewärts; auf offener See
//!   verweht er sich, am Strand steht er.
//!
//! Dazu der **Sog**: ein Abwärts-Zug, der mit dem Fetch wächst —
//! klein an der Brandung, am stärksten auf offener See (Benutzer-
//! wunsch 2026-12-23, ehrlich als grobe Stufe: ein echtes
//! Wirbelfeld ist nicht dieses Kerns Sache). Der **Fetch-Faktor**
//! `abstand/(abstand + FETCH_HALB)` ist die rationale Sättigungskurve
//! — bei der halben Zielstärke steht man [`FETCH_HALB`] Meter vor dem
//! Land, und näher als ein Zehenbreit Land heißt: keine offene See.
//!
//! Bewusste, dokumentierte Vereinfachungen dieser Kiste: flach-
//! wasserkorrektur fehlt (die tiefe-Wasser-Relation `ω = sqrt(G·k)`
//! gilt bis etwa halbe Wellenlänge Wassertiefe), der Stokes-Drift
//! erster Ordnung fehlt der Verstärkungs-Faktor höherer Ordnung
//! (`~1,5` in steiler Dünung), und der Sog ist eine gemeldete Zahl,
//! kein gewirbeltes Feld. Der Verbraucher (`schwimmen`, die
//! Treiber-Kiste) zapft später dieselbe Rechnung.
//!
//! Die Tür `meer.stroemung` meldet dieses Feld Maus und Agentin durch
//! dieselbe Hand. Ein WGSL-Spiegel gehört nicht zum ersten Schlag und
//! bleibt dem Verbraucher-Schritt vorbehalten.

/// Gravitation — derselbe Hauswert wie im Flachwasser-Löser
/// (`re_editor::flachwasser::G`), als Literal, kein Bibliotheksgang.
pub const G: f32 = 9.81;

/// Kreiszahl als Konstante (kein Transzendent-Aufruf).
pub const PI: f32 = core::f32::consts::PI;

/// Fetch-Halbweite in Metern: bei diesem Abstand vom Land trägt die
/// offene See schon die Hälfte ihrer vollen Strömungs-Wirkung.
pub const FETCH_HALB: f32 = 250.0;

/// Wind zu Oberflächen-Drift — derselbe Faktor wie M14s grobe
/// Wind-Schiebung in `schwimmen` (eine Wahrheit, nicht zwei Regler).
pub const STROM_FAKTOR: f32 = 0.02;

/// Der größte Abwärts-Sog (m/s) auf ganz offener See bei voller
/// Bemesse-Welle [`SOG_BEMESSUNG`].
pub const SOG_MAX: f32 = 0.15;

/// Wellenhöhe (Meter), ab der der Sog seine volle Stärke erreicht.
pub const SOG_BEMESSUNG: f32 = 3.0;

/// Der stärkste Riss (m/s, seewärts) direkt an der Brandungslinie
/// bei `riss_dichte` 1 — ehrlich als grobe Stufe (echte Risse
/// reißen bis zwei Meter je Sekunde).
pub const RISS_MAX: f32 = 0.9;

/// Die Bauvorschrift des Strömungsfeldes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StroemCfg {
    /// Abstand vom Land in Metern (0 = an der Brandungslinie).
    pub abstand: f32,
    /// Signifikante Wellenhöhe in Metern (0..=30, Vorgabe 1.0).
    pub wellenhoehe: f32,
    /// Wellenlänge in Metern (0..=20000, Vorgabe 120).
    pub wellenlaenge: f32,
    /// Windvektor (x, z) in m/s, je Komponente |·| ≤ 100.
    pub wind: [f32; 2],
    /// Richtungszeiger aufs offene Meer (x, z) — kein Nullvektor;
    /// der Kern normalisiert ihn selbst.
    pub seewaerts: [f32; 2],
    /// Riss-Dichte 0..=1 (Vorgabe 0.3): wie viel Rückstrom hier
    /// kanalisiert durch die Brecher geht — 0 = glatter Sandstrand.
    pub riss_dichte: f32,
}

impl Default for StroemCfg {
    fn default() -> Self {
        Self {
            abstand: 0.0,
            wellenhoehe: 1.0,
            wellenlaenge: 120.0,
            wind: [0.0, 0.0],
            seewaerts: [0.0, 1.0],
            riss_dichte: 0.3,
        }
    }
}

impl StroemCfg {
    /// Güteprüfung — die eine Schranke für Kern und Türen. Meldet den
    /// ersten Übeltäter beim Namen; jede Zahl muss endlich sein.
    pub fn pruefe(&self, name: &str) -> Result<(), String> {
        for (feld, wert) in [
            ("abstand", self.abstand),
            ("wellenhoehe", self.wellenhoehe),
            ("wellenlaenge", self.wellenlaenge),
            ("wind.x", self.wind[0]),
            ("wind.z", self.wind[1]),
            ("seewaerts.x", self.seewaerts[0]),
            ("seewaerts.z", self.seewaerts[1]),
            ("riss_dichte", self.riss_dichte),
        ] {
            if !wert.is_finite() {
                return Err(format!("{name}: '{feld}' nicht endlich"));
            }
        }
        if !(0.0..=1_000_000.0).contains(&self.abstand) {
            return Err(format!("{name}: 'abstand' außerhalb 0..=1000000"));
        }
        if !(0.0..=30.0).contains(&self.wellenhoehe) {
            return Err(format!("{name}: 'wellenhoehe' außerhalb 0..=30"));
        }
        if !(1.0..=20000.0).contains(&self.wellenlaenge) {
            return Err(format!("{name}: 'wellenlaenge' außerhalb 1..=20000"));
        }
        if self.wind[0].abs() > 100.0 || self.wind[1].abs() > 100.0 {
            return Err(format!("{name}: 'wind' Komponente über 100 m/s"));
        }
        if self.riss_dichte < 0.0 || self.riss_dichte > 1.0 {
            return Err(format!("{name}: 'riss_dichte' außerhalb 0..=1"));
        }
        if self.seewaerts[0] == 0.0 && self.seewaerts[1] == 0.0 {
            return Err(format!("{name}: 'seewaerts' ist kein Zeiger"));
        }
        Ok(())
    }
}

/// Das Strombild an der Stelle: alle Melde-Zahlen des Kerns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroemung {
    /// Fetch-Faktor 0..=1 — die rationale Sättigungskurve.
    pub fetch_faktor: f32,
    /// Wind-Drift (x, z) in m/s — windgetriebene Deckwasserschicht.
    pub wind_drift: [f32; 2],
    /// Stokes-Drift-Betrag (m/s) — immer wellenausbreitungsricht,
    /// also an Land; als Betrag, das Minus steckt in `strom`.
    pub wellen_drift: f32,
    /// Riss (m/s, seewärts) — nur in Brandungsnähe.
    pub riss: f32,
    /// Der Wasserstrom (x, z) in m/s: Wind-Drift plus der seewärts
    /// gerichtete Überschuß aus Riss minus Wellen-Drift.
    pub strom: [f32; 2],
    /// Abwärts-Sog (m/s, ≥ 0) — wächst mit dem Fetch.
    pub sog: f32,
}

/// Das Strombild an einer Stelle: setzt Wind-Drift, Stokes-Drift und
/// Riss zum Wasserstrom zusammen und meldet den Fetch-Sog dazu.
/// Zug-Reihenfolge ist Teil des Vertrags: erst Richtungs-Normierung,
/// dann `k`, `ω`, `a²·ω·k`, dann die Überlagerung — Tap für Tap.
///
/// Bei Wind 0, glatter See (`wellenhoehe` 0) und `riss_dichte` 0
/// liegt der Strom BITGENAU bei `[0, 0]` und der Sog bei exakt 0:
/// eine ruhige Welt wird durch diese Rechnung nicht bewegt.
pub fn stroemung(cfg: &StroemCfg) -> Result<Stroemung, String> {
    cfg.pruefe("stroemung")?;
    // Seewärtser Richtungszeiger normieren (sqrt ist Haus-arithmetik).
    let lz = (cfg.seewaerts[0] * cfg.seewaerts[0] + cfg.seewaerts[1] * cfg.seewaerts[1]).sqrt();
    let n = [cfg.seewaerts[0] / lz, cfg.seewaerts[1] / lz];
    // Fetch-Sättigung: bei 0 Abstand null, bei FETCH_HALB exakt eine
    // Hälfte, auf großer See gegen 1 — rationale Kurve, kein Wachsen-
    // über-die-Vorgabe-Hinaus.
    let fetch = (cfg.abstand / (cfg.abstand + FETCH_HALB)).clamp(0.0, 1.0);
    // Stokes-Drift erster Ordnung (Tiefe-Wasser-Relation):
    // u_s = a²·ω·k, a = H/2.
    let k = 2.0 * PI / cfg.wellenlaenge;
    let omega = (G * k).sqrt();
    let a = 0.5 * cfg.wellenhoehe;
    let wellen_drift = (a * a * omega * k).clamp(0.0, 5.0);
    // Wind-Drift, Komponente für Komponente.
    let wind_drift = [cfg.wind[0] * STROM_FAKTOR, cfg.wind[1] * STROM_FAKTOR];
    // Der Riss steht nur in Brandungsnähe; auf großer See verweht er.
    let riss = (RISS_MAX * cfg.riss_dichte * (1.0 - fetch)).clamp(0.0, RISS_MAX);
    // Der Wasserstrom: seewärts zählt der Riss, landwärts der
    // Wellen-Drift (als negativer seewärtser Anteil).
    let saum = riss - wellen_drift;
    let strom = [wind_drift[0] + n[0] * saum, wind_drift[1] + n[1] * saum];
    // Sog: wächst mit dem Fetch und mit der Höhe, gesättigt.
    let sog =
        (SOG_MAX * fetch * (cfg.wellenhoehe / SOG_BEMESSUNG).clamp(0.0, 1.0)).clamp(0.0, SOG_MAX);
    Ok(Stroemung {
        fetch_faktor: fetch,
        wind_drift,
        wellen_drift,
        riss,
        strom,
        sog,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(anpass: impl FnOnce(&mut StroemCfg)) -> StroemCfg {
        let mut c = StroemCfg::default();
        anpass(&mut c);
        c
    }

    #[test]
    fn fetch_halbe_weide_bei_halber_weite() {
        // Die rationale Sättigungskurve: bei FETCH_HALB Metern steht
        // genau die Hälfte (250/500 ist im Binären exakt), bei 0 null,
        // und nie über eins.
        let nahe = stroemung(&cfg(|c| c.abstand = 0.0)).unwrap();
        assert_eq!(nahe.fetch_faktor, 0.0);
        let halb = stroemung(&cfg(|c| c.abstand = FETCH_HALB)).unwrap();
        assert_eq!(halb.fetch_faktor, 0.5);
        let weit = stroemung(&cfg(|c| c.abstand = 1_000_000.0)).unwrap();
        assert!(weit.fetch_faktor > 0.9995 && weit.fetch_faktor <= 1.0);
    }

    #[test]
    fn sog_waechst_mit_dem_fetch_und_der_hoehe() {
        // Benutzerwunsch: auf offener See ist der Sog am stärksten —
        // monoton mit dem Abstand, und monoton mit der Höhe.
        let mut letzter = -1.0f32;
        for abstand in [0.0f32, 60.0, 250.0, 1000.0, 20000.0] {
            let s = stroemung(&cfg(|c| {
                c.abstand = abstand;
                c.wellenhoehe = 2.0;
            }))
            .unwrap();
            assert!(s.sog > letzter, "Sog muss mit dem Fetch wachsen: {abstand}");
            letzter = s.sog;
        }
        let flach = stroemung(&cfg(|c| {
            c.abstand = 5000.0;
            c.wellenhoehe = 0.5;
        }))
        .unwrap();
        let hoch = stroemung(&cfg(|c| {
            c.abstand = 5000.0;
            c.wellenhoehe = 3.0;
        }))
        .unwrap();
        assert!(hoch.sog > flach.sog, "höhere See, mehr Sog");
        // Bemesse-Saettigung: bei gleicher Seehoehen jenseits der
        // Bemesse bleibt der Sog gleich — dieselbe Stelle, 3 und 20 m.
        let voll = stroemung(&cfg(|c| {
            c.abstand = 5000.0;
            c.wellenhoehe = 3.0;
        }))
        .unwrap();
        let ueber = stroemung(&cfg(|c| {
            c.abstand = 5000.0;
            c.wellenhoehe = 20.0;
        }))
        .unwrap();
        assert_eq!(ueber.sog, voll.sog, "bei voller Höhe gesättigt");
        // Und auf ganzer See darf er an SOG_MAX heran, nie darüber.
        let offen = stroemung(&cfg(|c| {
            c.abstand = 1_000_000.0;
            c.wellenhoehe = 3.0;
        }))
        .unwrap();
        assert!(
            offen.sog > 0.999 * SOG_MAX && offen.sog <= SOG_MAX,
            "{offen:?}"
        );
    }

    #[test]
    fn riss_steht_an_der_brandung_und_verweht_auf_see() {
        let rand = stroemung(&cfg(|c| {
            c.abstand = 0.0;
            c.riss_dichte = 1.0;
        }))
        .unwrap();
        assert_eq!(rand.riss, RISS_MAX);
        let fern = stroemung(&cfg(|c| {
            c.abstand = 1_000_000.0;
            c.riss_dichte = 1.0;
        }))
        .unwrap();
        assert!(
            fern.riss < 0.001 * RISS_MAX,
            "auf See verweht: {}",
            fern.riss
        );
        // Die Dichte skaliert linear — die Hälfte ist im Binären exakt.
        let ganz = stroemung(&cfg(|c| {
            c.abstand = 0.0;
            c.riss_dichte = 1.0;
        }))
        .unwrap();
        let halb = stroemung(&cfg(|c| {
            c.abstand = 0.0;
            c.riss_dichte = 0.5;
        }))
        .unwrap();
        assert_eq!((halb.riss * 2.0).to_bits(), ganz.riss.to_bits());
    }

    #[test]
    fn wellen_drift_viertelt_mit_der_hoehe() {
        // a² ist quadratisch: halbe Höhe heißt viertel Drift — und
        // eine Halbierung zweimal rundet im Binären exakt.
        let voll = stroemung(&cfg(|c| c.wellenhoehe = 2.0)).unwrap();
        let halb = stroemung(&cfg(|c| c.wellenhoehe = 1.0)).unwrap();
        assert_eq!(
            (halb.wellen_drift * 4.0).to_bits(),
            voll.wellen_drift.to_bits()
        );
        // Glatte See treibt nicht.
        let glatt = stroemung(&cfg(|c| c.wellenhoehe = 0.0)).unwrap();
        assert_eq!(glatt.wellen_drift, 0.0);
        // Längere Welle, kleinerer Drift (kleineres k, kleineres ω).
        let kurz = stroemung(&cfg(|c| c.wellenlaenge = 60.0)).unwrap();
        let lang = stroemung(&cfg(|c| c.wellenlaenge = 240.0)).unwrap();
        assert!(kurz.wellen_drift > lang.wellen_drift);
    }

    #[test]
    fn ruhige_welt_bleibt_bitgenau_liegen() {
        // Wind 0, glatte See, kein Riss: der Strom liegt exakt auf
        // null, der Sog exakt auf null — die Ruhe wird nicht bewegt.
        let s = stroemung(&cfg(|c| {
            c.wellenhoehe = 0.0;
            c.riss_dichte = 0.0;
        }))
        .unwrap();
        assert_eq!(s.strom, [0.0, 0.0]);
        assert_eq!(s.sog, 0.0);
        assert_eq!(s.wellen_drift, 0.0);
        assert_eq!(s.riss, 0.0);
    }

    #[test]
    fn wind_halbiert_bitgenau_und_zieht_mit() {
        let voll = stroemung(&cfg(|c| {
            c.wind = [12.0, -5.0];
            c.wellenhoehe = 0.0;
            c.riss_dichte = 0.0;
        }))
        .unwrap();
        let halb = stroemung(&cfg(|c| {
            c.wind = [6.0, -2.5];
            c.wellenhoehe = 0.0;
            c.riss_dichte = 0.0;
        }))
        .unwrap();
        for i in 0..2 {
            assert_eq!(
                (halb.wind_drift[i] * 2.0).to_bits(),
                voll.wind_drift[i].to_bits()
            );
            assert_eq!((halb.strom[i] * 2.0).to_bits(), voll.strom[i].to_bits());
        }
        // Ohne Seewind-Anteil zeigt der Strom mit dem Wind.
        assert!(voll.strom[0] > 0.0 && voll.strom[1] < 0.0, "{voll:?}");
    }

    #[test]
    fn richtung_seewaerts_und_landwaerts_im_strom() {
        // Am Brandungsrand mit vollem Riss gegen null Wellen-Drift:
        // der Strom zeigt seewärts. Auf See ohne Wind: landwärts.
        let rissig = stroemung(&cfg(|c| {
            c.abstand = 0.0;
            c.wellenhoehe = 0.0;
            c.riss_dichte = 1.0;
            c.seewaerts = [0.0, 1.0];
        }))
        .unwrap();
        assert!(rissig.strom[1] > 0.0, "Riss drückt seewärts: {rissig:?}");
        assert_eq!(rissig.strom[0], 0.0);
        let see = stroemung(&cfg(|c| {
            c.abstand = 2000.0;
            c.riss_dichte = 0.0;
            c.seewaerts = [3.0, 4.0];
        }))
        .unwrap();
        // Wellen-Drift ist landwärts — gegen den seewärtser Zeiger.
        assert!(
            see.strom[0] < 0.0 && see.strom[1] < 0.0,
            "landwärts: {see:?}"
        );
        // Und die Zeiger-Länge ändert die Richtung nicht: [3,4] und
        // [0.6, 0.8] zeigen dieselbe Wahrheit (normierter Zeiger).
        let gleich = stroemung(&cfg(|c| {
            c.abstand = 2000.0;
            c.riss_dichte = 0.0;
            c.seewaerts = [0.6, 0.8];
        }))
        .unwrap();
        assert_eq!(see.strom, gleich.strom);
    }

    #[test]
    fn waechter_wehren_unfug() {
        for feld in [
            "abstand",
            "wellenhoehe",
            "wellenlaenge",
            "wind",
            "seewaerts",
            "riss_dichte",
        ] {
            let kaputt = match feld {
                "abstand" => cfg(|c| c.abstand = -0.5),
                "wellenhoehe" => cfg(|c| c.wellenhoehe = 31.0),
                "wellenlaenge" => cfg(|c| c.wellenlaenge = 0.0),
                "wind" => cfg(|c| c.wind = [f32::NAN, 0.0]),
                "seewaerts" => cfg(|c| c.seewaerts = [0.0, 0.0]),
                _ => cfg(|c| c.riss_dichte = 1.5),
            };
            let e = stroemung(&kaputt).expect_err("muss ablehnen");
            assert!(e.contains(feld), "{e}");
        }
        // Riesenwind jenseits 100 m/s ist Sturm-Müll, keine Rechnung.
        assert!(stroemung(&cfg(|c| c.wind = [101.0, 0.0])).is_err());
        assert!(stroemung(&cfg(|c| c.abstand = 1e7)).is_err());
        assert!(stroemung(&cfg(|c| c.wellenlaenge = 30000.0)).is_err());
    }

    #[test]
    fn zweimal_dieselbe_stelle_bitgleich() {
        let c = cfg(|c| {
            c.abstand = 777.0;
            c.wellenhoehe = 2.5;
            c.wellenlaenge = 133.0;
            c.wind = [7.5, -3.25];
            c.seewaerts = [-1.0, 2.5];
            c.riss_dichte = 0.42;
        });
        let a = stroemung(&c).unwrap();
        let b = stroemung(&c).unwrap();
        assert_eq!(a.fetch_faktor.to_bits(), b.fetch_faktor.to_bits());
        assert_eq!(a.wind_drift, b.wind_drift);
        assert_eq!(a.wellen_drift.to_bits(), b.wellen_drift.to_bits());
        assert_eq!(a.riss.to_bits(), b.riss.to_bits());
        assert_eq!(a.strom, b.strom);
        assert_eq!(a.sog.to_bits(), b.sog.to_bits());
    }
}
