//! Beweis fuer den Tiefenlichtkasten (erster Schlag): der f32-Kern
//! aus `re_render::tiefenlicht` laeuft durch den WGSL-Spiegel
//! `tiefenlicht.wgsl` (getrieben von `re_wgpu::TiefenlichtGpu`) —
//! Sonde fuer Sonde. Tor 1: saubere Achs- und Rand-Sonden — Fenster
//! null oder eins, Daempfung bei null Strecke genau eins — muessen
//! BITGENAU stehen, hier gibt es nichts zu verhandeln. Tor 2: 997
//! LCG-Richtungen mit Strecken und Tiefen bis 120 m, klar und
//! milchig, muessen innerhalb der Rechenpfad-Ulps sitzen (FMA-
//! Kontraktion in Normierung und Beer-Nenner, Doktrin wie im
//! Kaustik-Tor). Laeuft headless (Software-Adapter llvmpipe).

use re_render::brechung::BrechungOptik;
use re_render::tiefenlicht::{tiefen_blick, COS_FENSTER};
use re_wgpu::{TiefenSonde, TiefenlichtGpu};

/// Toleranz wie in den uebrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Die zwolf Soll-Werte einer Sonde aus dem CPU-Kern.
fn soll_werte(s: &TiefenSonde, tiefe: f32, optik: &BrechungOptik) -> [f32; 12] {
    let b = tiefen_blick([s.blick_x, s.blick_y, s.blick_z], s.strecke, tiefe, optik).unwrap();
    [
        b.fenster,
        b.dampfung[0],
        b.dampfung[1],
        b.dampfung[2],
        b.umgebung[0],
        b.umgebung[1],
        b.umgebung[2],
        b.haut[0],
        b.haut[1],
        b.haut[2],
        0.0,
        0.0,
    ]
}

fn pruefung(
    be: &TiefenlichtGpu,
    tiefe: f32,
    optik: &BrechungOptik,
    orte: &[TiefenSonde],
    exakt_bis: usize,
) {
    let out = be.blick(tiefe, optik, orte).unwrap();
    assert_eq!(out.len(), orte.len() * 12);
    for (i, s) in orte.iter().enumerate() {
        let soll = soll_werte(s, tiefe, optik);
        for (j, (ist, sn)) in out[i * 12..i * 12 + 12].iter().zip(soll).enumerate() {
            let wo = format!(
                "Sonde {i} ({}, {}, {} strecke {strecke}) Wert {j}",
                s.blick_x,
                s.blick_y,
                s.blick_z,
                strecke = s.strecke
            );
            if i < exakt_bis {
                assert_eq!(ist, &sn, "bitgenaue Paritaet gebrochen: {wo}");
            } else {
                assert!(within(*ist, sn), "Ulps-Fehler: {wo}: {ist} vs {sn}");
            }
        }
    }
}

#[test]
fn tiefenlicht_lauft_sonde_fuer_sonde() {
    let be = match TiefenlichtGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("uebersprungen: keine GPU ({e})");
            return;
        }
    };

    // Tor 1: saubere Achsen — Lot, Geraede, exakter Fensterrand.
    // y/|v| trifft hier bitgenau 0.75 bzw. 1.0 bzw. 0.0, also steht
    // das Fenster ohne jeden Verhandlungsspielraum.
    let saubere: Vec<TiefenSonde> = [
        (0.0f32, 1.0f32, 0.0f32, 0.0f32),
        (0.0, 0.0, 1.0, 7.5),
        (0.0, -1.0, 0.0, 40.0),
        (0.0, 3.0, 4.0, 12.5),
        (5.0, 0.0, 0.0, 0.0),
    ]
    .iter()
    .map(|(x, y, z, d)| TiefenSonde {
        blick_x: *x,
        blick_y: *y,
        blick_z: *z,
        strecke: *d,
    })
    .collect();
    for tiefe in [0.0f32, 6.5, 90.0] {
        for optik in [
            BrechungOptik::default(),
            BrechungOptik {
                truebung: 0.05,
                ..BrechungOptik::default()
            },
        ] {
            pruefung(&be, tiefe, &optik, &saubere, saubere.len());
        }
    }
    // Und die Physik stimmt auf dem Geraet: am exakten Rand (0.75)
    // ist das Fenster null, im Lot eins.
    let rand = TiefenSonde {
        blick_x: 0.0,
        blick_y: COS_FENSTER,
        blick_z: 1.0,
        strecke: 3.0,
    };
    let lot = TiefenSonde {
        blick_x: 0.0,
        blick_y: 1.0,
        blick_z: 0.0,
        strecke: 3.0,
    };
    let out = be
        .blick(10.0, &BrechungOptik::default(), &[rand, lot])
        .unwrap();
    assert_eq!(out[0], 0.0, "am Rand scheint Haut");
    assert_eq!(out[12], 1.0, "im Lot bleibt die Haut zu");

    // Tor 2: 997 LCG-Richtungen (alle Achsen, alle Vorzeichen) mit
    // Strecken und Kameratiefe bis 120 m, dazu ein milchiger Durchgang.
    let mut orte: Vec<TiefenSonde> = Vec::new();
    let mut r = 0x5eed_1234u32;
    for _ in 0..997 {
        let mut v = [0.0f32; 3];
        for a in v.iter_mut() {
            r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *a = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 2.0 - 1.0;
        }
        r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let strecke = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 120.0;
        orte.push(TiefenSonde {
            blick_x: v[0],
            blick_y: v[1],
            blick_z: v[2],
            strecke,
        });
    }
    // Das Fenster muss offen vorkommen — sonst beweist Tor 2 nur die
    // Finsternis ausserhalb des Kegels.
    let offene: Vec<TiefenSonde> = orte
        .iter()
        .filter(|s| {
            tiefen_blick(
                [s.blick_x, s.blick_y, s.blick_z],
                s.strecke,
                40.0,
                &BrechungOptik::default(),
            )
            .unwrap()
            .fenster
                > 0.5
        })
        .copied()
        .collect();
    assert!(
        !offene.is_empty(),
        "kein einziger Blick durchs Fenster — Sonden zu brav"
    );

    pruefung(&be, 40.0, &BrechungOptik::default(), &orte, 0);
    pruefung(
        &be,
        12.25,
        &BrechungOptik {
            truebung: 0.25,
            ..BrechungOptik::default()
        },
        &orte[..257],
        0,
    );
}
