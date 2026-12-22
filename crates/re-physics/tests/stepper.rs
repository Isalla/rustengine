//! M22 Kiste 2 — Beweise für den Figuren-Stepper.
//!
//! Bodenständigkeit, Stufen, Wände, Hänge, Sprünge und Schwimmen — und
//! am Ende der Zwillingslauf: zwei frische Stepper mit gleichem Skript
//! liefern bitgenaue Spuren, wie es die Determinismus-Doktrin verlangt.

use re_physics::{Stepper, StepperCfg};

const DT: f64 = 1.0 / 60.0;

fn eben(_x: f64, _z: f64) -> f64 {
    0.0
}

fn tiefe(_x: f64, _z: f64) -> f64 {
    -3.0
}

/// Treppe: jede Stufe einen Meter breit, 30 cm hoch (unter `max_step`).
fn treppe(x: f64, _z: f64) -> f64 {
    x.floor() * 0.3
}

/// Mauer bei x = 2 — fünf Meter hoch, weit über jede Schritt-Toleranz.
fn mauer(x: f64, _z: f64) -> f64 {
    if x >= 2.0 {
        5.0
    } else {
        0.0
    }
}

/// Gleichmäßiger Hang mit Gradient 0,5 (unter `max_gradient`).
fn hang(x: f64, _z: f64) -> f64 {
    0.5 * x
}

/// Kegel mit Gradient 2 (über `max_gradient`) — von der Spitze weg rutschen.
fn kegel(x: f64, z: f64) -> f64 {
    10.0 - 2.0 * (x * x + z * z).sqrt()
}

#[test]
fn steht_fest_auf_ebenem_boden() {
    let mut stepper = Stepper::new((1.0, 9.0, -2.0), StepperCfg::default(), eben);
    assert_eq!(stepper.pos.1, 0.0, "Der Start rastet in den Boden ein");

    for _ in 0..120 {
        let meldung = stepper.step(
            DT,
            (0.0, 0.0),
            0.0,
            false,
            eben,
            None::<fn(f64, f64) -> f64>,
        );
        assert!(meldung.grounded, "Ebener Boden trägt die Figur");
    }

    assert_eq!(stepper.pos, (1.0, 0.0, -2.0));
    assert_eq!(stepper.vel, (0.0, 0.0, 0.0), "Ruhe bleibt Ruhe");
}

#[test]
fn steigt_eine_treppe_hinauf() {
    let mut stepper = Stepper::new((-0.5, 0.0, 0.0), StepperCfg::default(), treppe);

    for _ in 0..900 {
        let meldung = stepper.step(
            DT,
            (1.0, 0.0),
            0.0,
            false,
            treppe,
            None::<fn(f64, f64) -> f64>,
        );
        assert!(meldung.grounded, "Stufen treten, sie fliegen nicht");
        assert!(!meldung.blocked, "30 cm gehen über die Schritt-Toleranz");
    }

    assert!(stepper.pos.0 > 8.0, "Die Figur kommt die Treppe hinauf");
    let erwartet = treppe(stepper.pos.0, 0.0);
    assert!(
        (stepper.pos.1 - erwartet).abs() < 1e-9,
        "Der Fußpunkt steht auf der Stufe: {} statt {erwartet}",
        stepper.pos.1
    );
}

#[test]
fn zu_hohe_mauer_blockiert() {
    let mut stepper = Stepper::new((0.0, 0.0, 0.0), StepperCfg::default(), mauer);
    let mut blockierte = 0;

    for _ in 0..300 {
        let meldung = stepper.step(
            DT,
            (1.0, 0.0),
            0.0,
            false,
            mauer,
            None::<fn(f64, f64) -> f64>,
        );
        blockierte += meldung.blocked as usize;
    }

    assert!(
        stepper.pos.0 < 2.0,
        "Die Mauer bleibt rechts: {}",
        stepper.pos.0
    );
    assert!(stepper.pos.0 > 1.5, "Die Figur geht bis an die Mauer heran");
    assert!(blockierte > 0, "Die Mauer meldet ihren Widerstand");
    assert!(stepper.grounded);
}

#[test]
fn gleitet_an_der_mauer_entlang() {
    let mut stepper = Stepper::new((0.0, 0.0, 0.0), StepperCfg::default(), mauer);

    for _ in 0..600 {
        // Schräg gegen die Mauer: die x-Komponente prallt, die z-Komponente
        // gleitet an der Fläche entlang.
        stepper.step(
            DT,
            (0.3, 1.0),
            0.0,
            false,
            mauer,
            None::<fn(f64, f64) -> f64>,
        );
    }

    assert!(stepper.pos.0 < 2.0, "Die Mauer hält: {}", stepper.pos.0);
    assert!(
        stepper.pos.2 > 5.0,
        "Entlang der Mauer gleiten: {}",
        stepper.pos.2
    );
}

#[test]
fn geht_einem_maessigen_hang_hinauf() {
    let mut stepper = Stepper::new((0.0, 0.0, 0.0), StepperCfg::default(), hang);

    for _ in 0..300 {
        let meldung = stepper.step(
            DT,
            (1.0, 0.0),
            0.0,
            false,
            hang,
            None::<fn(f64, f64) -> f64>,
        );
        assert!(meldung.grounded, "Gradient 0,5 ist begehbar");
    }

    assert!(stepper.pos.0 > 4.0);
    assert!(
        (stepper.pos.1 - hang(stepper.pos.0, 0.0)).abs() < 1e-9,
        "Der Hang trägt Schritt für Schritt"
    );
}

#[test]
fn rutscht_einen_steilen_hang_hinunter() {
    let mut stepper = Stepper::new((3.0, 0.0, 0.0), StepperCfg::default(), kegel);
    assert_eq!(stepper.pos.1, 4.0, "Start auf dem Kegel bei Höhe 4");

    for _ in 0..240 {
        stepper.step(
            DT,
            (0.0, 0.0),
            0.0,
            false,
            kegel,
            None::<fn(f64, f64) -> f64>,
        );
    }

    assert!(
        stepper.pos.0 > 4.0,
        "Gradient 2 ist über der Geh-Grenze — die Figur rutscht weg: {}",
        stepper.pos.0
    );
    assert!(
        stepper.pos.1 < 2.0,
        "Rutschen heißt tiefer kommen: {}",
        stepper.pos.1
    );
}

#[test]
fn sprung_hebt_und_landet_wieder() {
    let mut stepper = Stepper::new((0.0, 0.0, 0.0), StepperCfg::default(), eben);

    let start = stepper.step(DT, (0.0, 0.0), 0.0, true, eben, None::<fn(f64, f64) -> f64>);
    assert!(!start.grounded, "Der Absprung löst den Grundkontakt");

    let mut hoehe = stepper.pos.1;
    let mut luft = 1;
    let mut landete = false;
    for _ in 0..240 {
        let meldung = stepper.step(
            DT,
            (0.0, 0.0),
            0.0,
            false,
            eben,
            None::<fn(f64, f64) -> f64>,
        );
        hoehe = hoehe.max(stepper.pos.1);
        if meldung.grounded {
            if luft > 0 {
                landete = true;
            }
        } else {
            luft += 1;
        }
    }

    assert!(hoehe > 1.0, "5 m/s Sprungtempo heben über einen Meter");
    assert!(luft > 30, "Die Flugphase dauert gut eine halbe Sekunde");
    assert!(landete, "Die Figur kommt zurück auf den Boden");
    assert!(
        stepper.grounded && stepper.vel.1 == 0.0,
        "Die Landung steht"
    );
}

#[test]
fn schwimmen_tauchen_und_wieder_aufsteigen() {
    let flaeche = |_x: f64, _z: f64| 1.2;
    let mut stepper = Stepper::new((0.0, 0.0, 0.0), StepperCfg::default(), tiefe);
    assert_eq!(stepper.pos.1, -3.0, "Der Start steht auf dem Grund");

    // 1 — Treiben lassen: die neutrale Schwemme liegt nahe der Fläche.
    let mut meldung = None;
    for _ in 0..1800 {
        meldung = Some(stepper.step(DT, (0.0, 0.0), 0.0, false, tiefe, Some(flaeche)));
    }
    let meldung = meldung.unwrap();
    assert!(meldung.submerged > 0.9, "Die Figur schwimmt fast ganz oben");
    assert!(
        stepper.pos.1 > -0.75 && stepper.pos.1 < -0.3,
        "Gleichgewicht nahe der Fläche: {}",
        stepper.pos.1
    );
    assert!(!stepper.grounded, "Schwimmen ist kein Grundkontakt");

    // 2 — Tauchen auf Wunsch bis zum Grund.
    for _ in 0..600 {
        stepper.step(DT, (0.0, 0.0), -1.0, false, tiefe, Some(flaeche));
    }
    assert!(stepper.pos.1 < -2.5, "Der Tauch-Wunsch zieht nach unten");
    assert!(stepper.grounded, "Am Grund steht die Figur wieder");

    // 3 — Auftauchen.
    for _ in 0..900 {
        stepper.step(DT, (0.0, 0.0), 1.0, false, tiefe, Some(flaeche));
    }
    assert!(
        stepper.pos.1 > -0.9,
        "Der Auf-Wunsch hebt zur Fläche: {}",
        stepper.pos.1
    );
}

#[test]
fn zweillauf_ist_bitgenau() {
    /// Ein Spur-Eintrag: `pos` und `vel` in Bitmustern, Grundkontakt,
    /// Eintauch-Tiefe.
    type Spur = (u64, u64, u64, u64, u64, u64, bool, u64);

    /// Gemischtes Skript über Wellenrelief mit Seefläche: von einem
    /// Gipfel gegen Westen ins Meer, dazu Sprünge und Schwimm-Wünsche.
    fn spuren() -> Vec<Spur> {
        let relief = |x: f64, z: f64| (x * 0.3).sin() * 1.5 + (z * 0.25).cos() * 1.2 - 0.8;
        let flaeche = |_x: f64, _z: f64| 0.6;
        let mut stepper = Stepper::new((5.236, 0.0, 0.0), StepperCfg::default(), relief);
        assert!(
            relief(5.236, 0.0) > 0.6,
            "Der Gipfel liegt über der Wasserlinie"
        );
        let mut spur = Vec::new();
        let mut zustand = 20261222u64;
        for i in 0..400u64 {
            zustand = zustand
                .wrapping_mul(1013904223)
                .wrapping_add(1664525)
                .wrapping_shl(7)
                ^ (zustand >> 12);
            let west = -(0.4 + (zustand % 61) as f64 / 100.0);
            let nord = ((zustand >> 21) % 201) as f64 / 100.0 - 1.0;
            let wish = (west, nord);
            let wish_up = ((zustand >> 41) % 3) as f64 - 1.0;
            let sprung = i % 29 == 0;
            let meldung = stepper.step(DT, wish, wish_up, sprung, relief, Some(flaeche));
            spur.push((
                stepper.pos.0.to_bits(),
                stepper.pos.1.to_bits(),
                stepper.pos.2.to_bits(),
                stepper.vel.0.to_bits(),
                stepper.vel.1.to_bits(),
                stepper.vel.2.to_bits(),
                meldung.grounded,
                meldung.submerged.to_bits(),
            ));
        }
        spur
    }

    let erste = spuren();
    let zweite = spuren();
    assert_eq!(erste, zweite, "Gleiches Skript, bitgenaue Spur");
    assert!(
        erste
            .iter()
            .any(|(_, _, _, _, _, _, _, s)| *s != 0.0f64.to_bits()),
        "Das Skript taucht auch wirklich unter"
    );
    assert!(
        erste.iter().any(|spur| spur.6),
        "Das Skript hat auch festen Kontakt"
    );
}
