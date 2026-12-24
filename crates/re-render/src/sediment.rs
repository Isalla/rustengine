//! M25 Strand-Sediment-Kiste — erster Schlag: Sediment-Kern (f32).
//!
//! Die Brandung schiebt Sand und Muscheln hin und her (Grundlast),
//! Brecher über Sandboden wirbeln Fahnen auf (Resuspension), und die
//! Fahne wandert langsam zu Boden, wo das Wasser ruht, und baut den
//! Grund wieder auf (grobe Ablagerung). Die Kern-Idee des Vertrags:
//! **das Konzentrations-Feld IST die Trübung** — eine Wahrheit, nicht
//! zwei Regler. Der Kern meldet deshalb aus der berechneten
//! Konzentration unmittelbar die `klarheit`-Zahl, die die Tür
//! `meer.truebung` als 'klarheit' nimmt: wer trübes Wasser will,
//! findet den Wert hier, nicht am eigenen Drehknopf.
//!
//! Die Rechnung, Tap für Tap (Haus-Arithmetik: nur `+ - * /`, `min`,
//! `max`/Clamp und Literale — keine Transzendente):
//!
//! * **Brechen-Gewicht** — `brandung = rollend + stossend` aus
//!   [`crate::walze`] (dieselbe Zelt-Rechnung, keine zweite Scheide):
//!   nur wo die See bricht, wirbelt sie auf; spülende Dünung und
//!   glatte See wirbeln bitgenau nichts auf.
//! * **Resuspension** — `RESUSP · boden_sandig · brandung ·
//!   wellenhoehe`: Felsboden (anteil 0) wirbelt nie, hohe See wirbelt
//!   mehr (bei gleicher relativer Tiefe streng linear — die Hälfte
//!   halbiert bitgenau).
//! * **Absetzen** — `SETTLE · (1 − min(1, strom/RUHE))`: wo das
//!   Wasser ruht, sinkt die Fahne; ab der Ruhe-Geschwindigkeit setzt
//!   nichts mehr ab.
//! * **Konzentration** — stationäre Lösung aus Nachschub und Verlust
//!   mit Verdünnung: `resusp / (resusp + absetz + KLAR)` — immer
//!   wohldefiniert, immer unter eins, und bei glatter See BITGENAU
//!   null (klarheit dann bitgenau 1.0).
//! * **Grundlast** — `GRUND · boden_sandig · strom · strom`, geclampet
//!   auf volle Last: der Schubbetrag, mit dem die Strömung Sand
//!   hin- und herträgt (Richtung: mit dem Strom, ehrlich als Betrag).
//! * **Aufbau** — `absetz · konzentration`: was sich absetzt, baut
//!   den Grund wieder auf.
//!
//! Ehrlich als grobe Stufe (so trägt die Kiste ihren Namen im
//! Roadmap): keine über die Zeit geführte Konzentrations-Karte, kein
//! Korn-für-Korn-Transport, keine Sortierung nach Korngröße; die
//! stationäre Lösung steht für den Moment, der Verbraucher führt die
//! Zeit. Die Tür `meer.sediment` meldet dieselbe Handvoll Zahlen aus
//! derselben Rechnung. Ein WGSL-Spiegel gehört nicht zum ersten
//! Schlag.

use crate::walze::{walze, WalzenCfg};

/// Wirbel-Stärke je Meter See über Sand bei vollem Brechen-Gewicht.
pub const RESUSP: f32 = 0.35;

/// Geschwindigkeit (m/s), ab der die Fahne nicht mehr absetzt —
/// ehrlich als grobe Stufe für feinen Sand in der Brandungszone.
pub const RUHE: f32 = 0.25;

/// Absetzrate ins Ruhewasser (pro Sekunde, Anteile).
pub const SETTLE: f32 = 0.5;

/// Verdünnung durch Gezeit- und Wellenmischung (pro Sekunde) — hält
/// den Nenner immer über null und die Konzentration immer unter eins.
pub const KLAR: f32 = 0.15;

/// Grundlast-Faktor je (m/s)² Schub über Sand, bei voller Last
/// geclampt.
pub const GRUND: f32 = 0.05;

/// Die Bauvorschrift des Sediments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SedimentCfg {
    /// Signifikante Wellenhöhe in Metern (0..=30, Vorgabe 2.0).
    pub wellenhoehe: f32,
    /// Wassertiefe am Punkt in Metern (0.2..=100, Vorgabe 3.5).
    pub wassertiefe: f32,
    /// Sandiger Anteil des Grundes 0..=1 (Vorgabe 1.0 — 0 = Fels,
    /// wirbelt bitgenau nichts auf).
    pub boden_sandig: f32,
    /// Schubbetrag des Stromes am Grund in m/s (0..=10, Vorgabe 0 —
    /// die Tür `meer.stroemung` meldet denselben Betrag unter
    /// `betrag`: eine Wahrheit, nicht zwei Regler).
    pub strom_betrag: f32,
}

impl Default for SedimentCfg {
    fn default() -> Self {
        Self {
            wellenhoehe: 2.0,
            wassertiefe: 3.5,
            boden_sandig: 1.0,
            strom_betrag: 0.0,
        }
    }
}

impl SedimentCfg {
    /// Güteprüfung — die eine Schranke für Kern und Türen. Meldet den
    /// ersten Übeltäter beim Namen; jede Zahl muss endlich sein.
    pub fn pruefe(&self, name: &str) -> Result<(), String> {
        for (feld, wert) in [
            ("wellenhoehe", self.wellenhoehe),
            ("wassertiefe", self.wassertiefe),
            ("boden_sandig", self.boden_sandig),
            ("strom_betrag", self.strom_betrag),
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
        if !(0.0..=1.0).contains(&self.boden_sandig) {
            return Err(format!("{name}: 'boden_sandig' außerhalb 0..=1"));
        }
        if !(0.0..=10.0).contains(&self.strom_betrag) {
            return Err(format!("{name}: 'strom_betrag' außerhalb 0..=10"));
        }
        Ok(())
    }
}

/// Das Sedimentbild am Punkt: alle Melde-Zahlen des Kerns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sediment {
    /// Brechen-Gewicht 0..=1 (rollend + stossend aus der Walze).
    pub brandung: f32,
    /// Nachschub an Fahne (pro Sekunde, Anteile).
    pub resuspension: f32,
    /// Absetzrate ins Ruhewasser (pro Sekunde, Anteile).
    pub absetzrate: f32,
    /// Stationäre Konzentration 0..1 — DIE Wahrheit der Trübung.
    pub konzentration: f32,
    /// Klarheit 0..=1 — derselbe Wert, den `meer.truebung` als
    /// 'klarheit' nimmt: `1 − konzentration`, exakt komplementär.
    pub klarheit: f32,
    /// Grundlast-Schub 0..=1 (volle Last geclampt) — die Marke, mit
    /// der die Strömung Sand hin- und herträgt.
    pub grundlast: f32,
    /// Aufbau des Grundes (pro Sekunde, Anteile) — was absetzt,
    /// baut auf.
    pub aufbau: f32,
}

/// Das Sedimentbild am Punkt: Brechen-Gewicht, Nachschub, Verlust,
/// stationäre Konzentration, Klarheit, Grundlast und Aufbau.
/// Zug-Reihenfolge ist Teil des Vertrags: erst die Walze lesen
/// (derselbe Zelt-Kern, keine zweite Scheide), dann Nachschub und
/// Verlust, dann die stationäre Lösung, dann Grundlast und Aufbau —
/// Tap für Tap.
///
/// Bei glatter See (`wellenhoehe` 0) oder über Fels (`boden_sandig`
/// 0) wirbelt der Kern BITGENAU nichts auf: Konzentration null,
/// Klarheit bitgenau 1.0 — das ruhige Wasser bleibt so klar, wie es
/// war.
pub fn sediment(cfg: &SedimentCfg) -> Result<Sediment, String> {
    cfg.pruefe("sediment")?;
    let w = walze(&WalzenCfg {
        wellenhoehe: cfg.wellenhoehe,
        wassertiefe: cfg.wassertiefe,
    })
    .map_err(|e| e.replace("walze:", "sediment"))?;
    let brandung = w.rollend + w.stossend;
    // Nachschub und Verlust — erst die Quelle, dann die Senke.
    let resuspension = RESUSP * cfg.boden_sandig * brandung * cfg.wellenhoehe;
    let ruh = (cfg.strom_betrag / RUHE).clamp(0.0, 1.0);
    let absetzrate = SETTLE * (1.0 - ruh);
    // Stationäre Lösung mit Verdünnung: immer wohldefiniert (KLAR
    // hält den Nenner über null), immer unter eins, bei glatter See
    // bitgenau null.
    let konzentration = resuspension / (resuspension + absetzrate + KLAR);
    // Grundlast: quadratisch im Schub, nie über volle Last.
    let grundlast = (GRUND * cfg.boden_sandig * cfg.strom_betrag * cfg.strom_betrag).min(1.0);
    Ok(Sediment {
        brandung,
        resuspension,
        absetzrate,
        konzentration,
        klarheit: 1.0 - konzentration,
        grundlast,
        aufbau: absetzrate * konzentration,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(anpass: impl FnOnce(&mut SedimentCfg)) -> SedimentCfg {
        let mut c = SedimentCfg::default();
        anpass(&mut c);
        c
    }

    #[test]
    fn ruhige_welt_bleibt_bitgenau_klar() {
        // Glatte See: kein Wirbel, keine Fahne, Klarheit exakt 1.
        let s = sediment(&cfg(|c| c.wellenhoehe = 0.0)).unwrap();
        assert_eq!(s.brandung, 0.0);
        assert_eq!(s.resuspension, 0.0);
        assert_eq!(s.konzentration, 0.0);
        assert_eq!(s.klarheit.to_bits(), 1.0f32.to_bits());
        assert_eq!(s.aufbau, 0.0);
        // Felsboden bei Brandung: wirbelt ebenfalls nichts auf.
        let fels = sediment(&cfg(|c| c.boden_sandig = 0.0)).unwrap();
        assert!(fels.brandung > 0.0, "die See bricht trotzdem");
        assert_eq!(fels.resuspension, 0.0);
        assert_eq!(fels.konzentration, 0.0);
        assert_eq!(fels.grundlast, 0.0);
    }

    #[test]
    fn brecher_ueber_sand_wirbelt_auf() {
        // Vorgabe: 2 m See in 3,5 m Wasser steht als Walze (rollend)
        // — über Sand wirbelt sie eine Fahne auf.
        let s = sediment(&cfg(|_| {})).unwrap();
        assert_eq!(s.brandung, 1.0);
        assert!(s.resuspension > 0.0, "{s:?}");
        assert!(s.konzentration > 0.0 && s.konzentration < 1.0, "{s:?}");
        assert!((s.klarheit + s.konzentration - 1.0).abs() < 1e-7, "{s:?}");
        // Spülende Dünung auf tiefer See wühlt den Grund nicht auf.
        let tief = sediment(&cfg(|c| {
            c.wellenhoehe = 1.0;
            c.wassertiefe = 30.0;
        }))
        .unwrap();
        assert_eq!(tief.resuspension, 0.0);
        assert_eq!(tief.konzentration, 0.0);
    }

    #[test]
    fn hoehere_see_truebt_staerker_und_saettigt() {
        // Mehr See, gleiche relative Tiefe: mehr Fahne, aber die
        // Konzentration bleibt unter eins und wächst streng.
        let mittel = sediment(&cfg(|c| {
            c.wellenhoehe = 2.0;
            c.wassertiefe = 3.5;
        }))
        .unwrap();
        let hoch = sediment(&cfg(|c| {
            c.wellenhoehe = 4.0;
            c.wassertiefe = 7.0;
        }))
        .unwrap();
        assert!((hoch.resuspension / 2.0).to_bits() == mittel.resuspension.to_bits());
        assert!(hoch.konzentration > mittel.konzentration);
        assert!(hoch.konzentration < 1.0);
    }

    #[test]
    fn ruhiges_wasser_setzt_ab_und_baut_auf() {
        // Strom 0: volle Absetzrate, die Fahne sinkt — Aufbau > 0.
        let ruh = sediment(&cfg(|_| {})).unwrap();
        assert_eq!(ruh.absetzrate, SETTLE);
        assert!(ruh.aufbau > 0.0, "{ruh:?}");
        // Ab Ruhe-Geschwindigkeit setzt nichts mehr ab und nichts
        // baut auf; die Fahne bleibt länger in der Schwebe, also ist
        // die Konzentration höher als im Ruhigen.
        let zieht = sediment(&cfg(|c| c.strom_betrag = RUHE)).unwrap();
        assert_eq!(zieht.absetzrate, 0.0);
        assert_eq!(zieht.aufbau, 0.0);
        assert!(zieht.konzentration > ruh.konzentration, "{zieht:?} {ruh:?}");
    }

    #[test]
    fn grundlast_verdoppelt_viertel_bitgenau() {
        // Quadratisch im Schub: doppelter Strom, vierfache Last —
        // eine Zweierpotenz, deshalb bitgenau.
        let a = sediment(&cfg(|c| c.strom_betrag = 1.0)).unwrap();
        let b = sediment(&cfg(|c| c.strom_betrag = 2.0)).unwrap();
        assert_eq!((a.grundlast * 4.0).to_bits(), b.grundlast.to_bits());
        // Volle Last als Deckel: Sturmflut trägt nicht mehr als voll.
        let sturm = sediment(&cfg(|c| c.strom_betrag = 10.0)).unwrap();
        assert_eq!(sturm.grundlast, 1.0);
    }

    #[test]
    fn waechter_wehren_unfug() {
        for feld in ["wellenhoehe", "wassertiefe", "boden_sandig", "strom_betrag"] {
            let kaputt = match feld {
                "wellenhoehe" => cfg(|c| c.wellenhoehe = 31.0),
                "wassertiefe" => cfg(|c| c.wassertiefe = 0.1),
                "boden_sandig" => cfg(|c| c.boden_sandig = 1.5),
                _ => cfg(|c| c.strom_betrag = 11.0),
            };
            let e = sediment(&kaputt).expect_err("muss ablehnen");
            assert!(e.contains(feld), "{e}");
        }
        assert!(sediment(&cfg(|c| c.strom_betrag = f32::NAN)).is_err());
        assert!(sediment(&cfg(|c| c.boden_sandig = -0.5)).is_err());
        assert!(sediment(&cfg(|c| c.wassertiefe = 101.0)).is_err());
    }

    #[test]
    fn zweimal_dieselbe_stelle_bitgleich() {
        let c = cfg(|c| {
            c.wellenhoehe = 2.75;
            c.wassertiefe = 4.25;
            c.boden_sandig = 0.6;
            c.strom_betrag = 0.75;
        });
        let a = sediment(&c).unwrap();
        let b = sediment(&c).unwrap();
        assert_eq!(a.brandung.to_bits(), b.brandung.to_bits());
        assert_eq!(a.resuspension.to_bits(), b.resuspension.to_bits());
        assert_eq!(a.absetzrate.to_bits(), b.absetzrate.to_bits());
        assert_eq!(a.konzentration.to_bits(), b.konzentration.to_bits());
        assert_eq!(a.klarheit.to_bits(), b.klarheit.to_bits());
        assert_eq!(a.grundlast.to_bits(), b.grundlast.to_bits());
        assert_eq!(a.aufbau.to_bits(), b.aufbau.to_bits());
    }
}
