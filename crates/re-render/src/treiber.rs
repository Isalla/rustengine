//! M25 Treiber-Kiste — erster Schlag: Treibgut-Kern (f32).
//!
//! Kleine Objekte, die die Strömung mitnimmt: ein Blatt schommelt
//! oben, ein schweres Körnchen sinkt langsam — die Dichte entscheidet.
//! Der Kern führt einen Treiber-Zustand (Weltstelle, Tiefe unter
//! der Oberfläche, Dichte) durch einen Takt und zapft DAFÜR denselben
//! [`crate::stroemung`]-Kern an, den die Tür `meer.stroemung` meldet —
//! dieselbe Rechnung, nicht eine zweite Strömung. Haus-Arithmetik
//! überall (nur `+ - * /`, Clamp und Literale — keine Transzendente).
//!
//! Die Wirkung, Tap für Tap:
//!
//! * **Horizontal** — volle Mitnahme: die Geschwindigkeit des Treibers
//!   IST der Strom des Feldes (kleines Objekt, dokumentierte
//!   Vereinfachung ohne Schlupf).
//! * **Vertikal** — `sink = sog + (dichte − 1) · SENK_FAKTOR`: der
//!   Sog des Feldes zieht überall (auf offener See am stärksten), die
//!   Dichte trägt (unter 1: Auftrieb, über 1: Sinkfahrt). Positive
//!   Rate heißt tiefer, negative heißt herauf; die Oberfläche (Tiefe
//!   0) und die Sohle fangen ein, was dort anliegt.
//! * **Status** — `schwimmt` (an der Fläche), `schwebt` (frei im
//!   Wasser), `sackt` (sinkt, liegt nicht fest), `liegt` (auf der
//!   Sohle).
//!
//! Aussetzen, Treiben und Einfangen laufen über dasselbe Wort: der
//! Zustand ist eine Handvoll Zahlen, die Tür `meer.treiber` nimmt ihn
//! entgegen und meldet ihn weiter — wer ihn aufhebt, fängt ihn wieder
//! ein. Bewusste Vereinfachungen: keine Eigenträgheit (der Treiber
//! springt in den Strom wie in die Badewanne), kein Rotationsspiel,
//! Wellenreiten an der Brandung (das Blatt kippt nicht mit der Welle).

use crate::stroemung::{stroemung, StroemCfg};

/// Sink-Faktor je Überschuss-Dichte (m/s): ein Körnchen Quarz
/// (Dichte 2,6) sinkt hiernach mit rund acht Zentimetern je Sekunde —
/// ehrlich als grobe Stufe.
pub const SENK_FAKTOR: f32 = 0.05;

/// Der längste Schritt (Sekunden), den ein Takt schluckt.
pub const DT_MAX: f32 = 10.0;

/// Die meisten Schritte, die eine Tür auf einmal laufen lässt.
pub const SCHRITTE_MAX: u32 = 1024;

/// Weltstellen-Betrag wie im Meer (1e6 m).
pub const POS_MAX: f32 = 1_000_000.0;

/// Der Treiber-Zustand: eine Handvoll Zahlen, die man aufheben und
/// weiterreichen kann.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Treiber {
    /// Weltstelle x (Meter, |x| ≤ 1e6).
    pub x: f32,
    /// Weltstelle z (Meter, |z| ≤ 1e6).
    pub z: f32,
    /// Tiefe unter der Wasseroberfläche (Meter, ≥ 0, ≤ sohle).
    pub tiefe: f32,
    /// Dichte relativ zu Wasser (0.1..=8 — 1 = schwebt wie das Wasser
    /// selbst, Vorgabe 0.6 = Blatt).
    pub dichte: f32,
}

/// Der Takt-Fortschritt: was der Treiber im Schritt tat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Treibend {
    /// Der Treiber-Zustand nach dem Schritt.
    pub state: Treiber,
    /// Geschwindigkeit (x, z) in m/s — der Strom, den er ritt.
    pub v: [f32; 2],
    /// Sinkrate (m/s, positiv tiefer) — negativ heißt herauf.
    pub sink: f32,
    /// Der Status: schwimmt / schwebt / sackt / liegt.
    pub status: &'static str,
}

/// Der Treiber aussetzen: gültige Zahlen oder Fehler beim Namen.
pub fn aussetzen(x: f32, z: f32, tiefe: f32, dichte: f32) -> Result<Treiber, String> {
    for (feld, wert) in [("x", x), ("z", z), ("tiefe", tiefe), ("dichte", dichte)] {
        if !wert.is_finite() {
            return Err(format!("aussetzen: '{feld}' nicht endlich"));
        }
    }
    if x.abs() > POS_MAX || z.abs() > POS_MAX {
        return Err(format!("aussetzen: Weltstelle jenseits von {POS_MAX} m"));
    }
    if tiefe < 0.0 {
        return Err("aussetzen: 'tiefe' unter null".to_string());
    }
    if !(0.1..=8.0).contains(&dichte) {
        return Err("aussetzen: 'dichte' außerhalb 0.1..=8".to_string());
    }
    Ok(Treiber {
        x,
        z,
        tiefe,
        dichte,
    })
}

/// Ein Treiber-Takt: der Zustand schreitet `schritte` mal `dt` Sekunden
/// durch das Stromfeld, die Sohle bei `sohle` Metern fängt ihn auf.
/// Zug-Reihenfolge ist Teil des Vertrags: erst das Stromfeld lesen
/// (unverändert über alle Schritte einer Serie — der Treiber trägt das
/// Feld nicht mit sich herum), dann horizontal, dann vertikal, dann
/// einhängen — Tap für Tap.
///
/// Bei ruhiger Welt (kein Strom, kein Sog) und Dichte exakt 1 liegt
/// der Treiber BITGENAU still: wer schweben durfte, liegt nicht
/// nachher woanders.
pub fn treiben(
    state: &Treiber,
    feld: &StroemCfg,
    sohle: f32,
    dt: f32,
    schritte: u32,
) -> Result<Treibend, String> {
    if !sohle.is_finite() || !(0.5..=10_000.0).contains(&sohle) {
        return Err(format!("treiben: 'sohle' außerhalb 0.5..=10000: {sohle}"));
    }
    if !dt.is_finite() || !(0.0..=DT_MAX).contains(&dt) {
        return Err(format!("treiben: 'dt' außerhalb 0..={DT_MAX}"));
    }
    if schritte > SCHRITTE_MAX {
        return Err(format!("treiben: 'schritte' über {SCHRITTE_MAX}"));
    }
    let s = stroemung(feld).map_err(|e| e.replace("stroemung:", "treiben"))?;
    let mut p = *state;
    if p.tiefe > sohle {
        p.tiefe = sohle;
    }
    let sink = s.sog + (p.dichte - 1.0) * SENK_FAKTOR;
    for _ in 0..schritte {
        p.x += s.strom[0] * dt;
        p.z += s.strom[1] * dt;
        p.tiefe = (p.tiefe + sink * dt).clamp(0.0, sohle);
    }
    if p.x.abs() > POS_MAX || p.z.abs() > POS_MAX {
        return Err("treiben: Treiber jenseits der Weltstellen-Grenze".to_string());
    }
    // Status: wer an der Fläche oder Sohle klebt, klebt — sonst sagt
    // die Sinkrate, ob er sackt oder schwebt.
    let status = if p.tiefe <= 0.0 {
        "schwimmt"
    } else if p.tiefe >= sohle {
        "liegt"
    } else if sink > 0.0 {
        "sackt"
    } else {
        "schwebt"
    };
    Ok(Treibend {
        state: p,
        v: s.strom,
        sink,
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feld(anpass: impl FnOnce(&mut StroemCfg)) -> StroemCfg {
        let mut c = StroemCfg::default();
        anpass(&mut c);
        c
    }

    #[test]
    fn blatt_schwimmt_und_zieht_ab() {
        // Ein Blatt (Dichte 0.6) auf flachem Grund an der Brandung:
        // Auftrieb gegen null Sog — es bleibt an der Fläche und zieht
        // mit dem Strom ab.
        let t = treiben(
            &aussetzen(10.0, -4.0, 0.0, 0.6).unwrap(),
            &feld(|c| {
                c.abstand = 0.0;
                c.wellenhoehe = 0.0;
                c.riss_dichte = 0.0;
                c.wind = [10.0, 0.0];
            }),
            5.0,
            1.0,
            10,
        )
        .unwrap();
        assert_eq!(t.state.tiefe, 0.0);
        assert_eq!(t.status, "schwimmt");
        // Wind 10 m/s · Faktor 0,02 · 10 s = 2 m Drift — und eine
        // Zehner-Schritt-Summe ist im Binären wie der Einzelschritt.
        assert!((t.state.x - 12.0).abs() < 1e-4, "{t:?}");
        assert_eq!(t.state.z, -4.0);
    }

    #[test]
    fn koernchen_sinkt_und_liegt_auf() {
        // Quarz-Körnchen (Dichte 2.6) in ruhiger Brandung: sinkt mit
        // 0,08 m/s — von 1 m auf 5 m Sohle braucht es 50 Sekunden.
        let ruhig = feld(|c| {
            c.abstand = 0.0;
            c.wellenhoehe = 0.0;
            c.riss_dichte = 0.0;
        });
        let t = treiben(
            &aussetzen(0.0, 0.0, 1.0, 2.6).unwrap(),
            &ruhig,
            5.0,
            1.0,
            30,
        )
        .unwrap();
        assert!((t.state.tiefe - 3.4).abs() < 1e-4, "{t:?}");
        assert_eq!(t.status, "sackt");
        let fest = treiben(&t.state, &ruhig, 5.0, 1.0, 60).unwrap();
        assert_eq!(fest.state.tiefe, 5.0);
        assert_eq!(fest.status, "liegt");
        // Liegen heißt liegen: weitere Schritte rütteln nicht.
        let weiter = treiben(&fest.state, &ruhig, 5.0, 1.0, 10).unwrap();
        assert_eq!(weiter.state.tiefe, 5.0);
        assert_eq!(weiter.state.x, fest.state.x);
    }

    #[test]
    fn sog_zieht_sogar_des_blattes_spitze() {
        // Auf offener See (Sog am stärksten, 0,15 m/s) gewinnt der Sog
        // gegen den Auftrieb eines leichten Blatts (0,4·0,05 = 0,02):
        // es sinkt — der Benutzerwunsch, dass der Sog ziehen KANN.
        let t = treiben(
            &aussetzen(0.0, 0.0, 0.0, 0.6).unwrap(),
            &feld(|c| {
                c.abstand = 1_000_000.0;
                c.wellenhoehe = 3.0;
                c.riss_dichte = 0.0;
            }),
            20.0,
            1.0,
            10,
        )
        .unwrap();
        assert!(t.sink > 0.0, "{t:?}");
        assert!(t.state.tiefe > 0.0, "{t:?}");
        assert_eq!(t.status, "sackt");
    }

    #[test]
    fn ruhige_welt_ruert_sich_nicht() {
        // Schwebende Dichte, ruhiges Feld: der Treiber liegt bitgenau
        // still, Ort und Tiefe unverändert.
        let t = treiben(
            &aussetzen(3.25, -7.5, 2.0, 1.0).unwrap(),
            &feld(|c| {
                c.wellenhoehe = 0.0;
                c.riss_dichte = 0.0;
            }),
            10.0,
            0.25,
            100,
        )
        .unwrap();
        assert_eq!(t.state.x, 3.25);
        assert_eq!(t.state.z, -7.5);
        assert_eq!(t.state.tiefe, 2.0);
        assert_eq!(t.v, [0.0, 0.0]);
        assert_eq!(t.sink, 0.0);
    }

    #[test]
    fn halber_dt_halbierter_weg() {
        // Linear im Schritt: derselbe Strom, halber dt, doppelte
        // Schritte — bitgleich, weil die Addition linear ist.
        let c = feld(|c| {
            c.abstand = 1000.0;
            c.wellenhoehe = 2.0;
            c.wind = [4.0, -2.0];
            c.riss_dichte = 0.4;
        });
        let start = aussetzen(0.0, 0.0, 0.0, 1.0).unwrap();
        let ganz = treiben(&start, &c, 10.0, 2.0, 5).unwrap();
        let halb = treiben(&start, &c, 10.0, 1.0, 10).unwrap();
        // Nicht bitgleich (Rundung der Summenreihenfolge), aber dicht.
        assert!(
            (ganz.state.x - halb.state.x).abs() < 1e-3,
            "{ganz:?} {halb:?}"
        );
        assert!((ganz.state.tiefe - halb.state.tiefe).abs() < 1e-4);
    }

    #[test]
    fn aussetzen_wacht_ueber_zahlen() {
        assert!(aussetzen(f32::NAN, 0.0, 0.0, 1.0).is_err());
        assert!(aussetzen(2e6, 0.0, 0.0, 1.0).is_err());
        assert!(aussetzen(0.0, 0.0, -0.5, 1.0).is_err());
        assert!(aussetzen(0.0, 0.0, 0.0, 0.05).is_err());
        assert!(aussetzen(0.0, 0.0, 0.0, 9.0).is_err());
        assert!(aussetzen(0.0, 0.0, 0.0, f32::INFINITY).is_err());
        let ok = aussetzen(1.0, 2.0, 3.0, 4.0).unwrap();
        assert_eq!((ok.x, ok.z, ok.tiefe, ok.dichte), (1.0, 2.0, 3.0, 4.0));
    }

    #[test]
    fn treiben_wacht_ueber_randzahlen() {
        let start = aussetzen(0.0, 0.0, 0.0, 1.0).unwrap();
        let c = feld(|_| {});
        assert!(treiben(&start, &c, 0.1, 1.0, 1).is_err());
        assert!(treiben(&start, &c, 20_000.0, 1.0, 1).is_err());
        assert!(treiben(&start, &c, 10.0, -0.5, 1).is_err());
        assert!(treiben(&start, &c, 10.0, 11.0, 1).is_err());
        assert!(treiben(&start, &c, 10.0, 1.0, SCHRITTE_MAX + 1).is_err());
        // Muell im Feld steckt durch: die Kern-Waechter reden Klartext.
        let kaputt = feld(|f| f.abstand = -1.0);
        assert!(treiben(&start, &kaputt, 10.0, 1.0, 1).is_err());
    }

    #[test]
    fn zweimal_derselbe_takt_bitgleich() {
        let c = feld(|f| {
            f.abstand = 400.0;
            f.wellenhoehe = 2.25;
            f.wellenlaenge = 111.0;
            f.wind = [-3.5, 6.25];
            f.riss_dichte = 0.5;
        });
        let start = aussetzen(5.0, -5.0, 0.5, 1.8).unwrap();
        let a = treiben(&start, &c, 12.0, 0.5, 40).unwrap();
        let b = treiben(&start, &c, 12.0, 0.5, 40).unwrap();
        assert_eq!(a.state, b.state);
        assert_eq!(a.v, b.v);
        assert_eq!(a.sink.to_bits(), b.sink.to_bits());
        assert_eq!(a.status, b.status);
    }
}
