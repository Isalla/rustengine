//! M20 Kasten 1 — das Beweis-Tor: Zwillingsläufe, Bytevergleich.
//!
//! Dieselbe Arbeit, über verschiedene Kernzahlen verteilt, muss
//! bytegenau dasselbe Wort liefern: fester Join, keine
//! Fließkomma-Umgruppierung. Die Brocken folgen dabei dem
//! Arbeitsauftrag (`split_len`), niemals der Kernzahl.

use std::hint::black_box;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::time::Duration;

use re_tasks::{split_len, Pool};

/// SplitMix64 — derselne Brunnen wie in `re-fields`/`re-vfx`, hier
/// eigenständig nachgebaut, damit das Tor ohne Crate-Grenze prüft.
fn mische(x: u64) -> u64 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF_58_47_6D_1C_E4_E5_B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94_D0_49_BB_13_31_11_EB);
    z ^ (z >> 31)
}

/// Feste Wertematte zu einem Samen — nur IEEE-Grundrechenarten,
/// feste Schleifenordnung.
fn matte(same: u64) -> Vec<f64> {
    (0..48u64)
        .map(|i| {
            let brocken = mische(same ^ (i.wrapping_mul(0x0100_0000_01b3)));
            (brocken >> 11) as f64 / (1u64 << 53) as f64
        })
        .collect()
}

/// Ein Brockenarbeit: Signatur über seine Matten, streng links in
/// Brocken-Reihenfolge gefaltet.
fn signatur(brocken: Vec<u64>) -> f64 {
    let mut a = 0.0f64;
    for same in brocken {
        for x in matte(same) {
            a = a * 0.75 + x * 1.25 + 0.0625;
        }
    }
    a
}

fn bytes(signaturen: &[f64]) -> Vec<u8> {
    signaturen
        .iter()
        .flat_map(|s| s.to_bits().to_le_bytes())
        .collect()
}

/// Zwillingslauf über verschiedene Kernzahlen: jeder Lauf zweimal,
/// alle Bytes gleich.
#[test]
fn zwillingslaeufe_sind_bytegleich() {
    let werke: Vec<u64> = (0..257).map(mische).collect();
    let brocken = split_len(werke.clone(), 13);
    assert_eq!(brocken.concat(), werke, "die Einteilung deckt ab");

    let referenz = split_len(werke.clone(), 13)
        .into_iter()
        .map(signatur)
        .collect::<Vec<_>>();

    for kerne in [1usize, 2, 3, 7, 11] {
        let pool = Pool::with_threads(kerne);
        for lauf in 0..2 {
            let signaturen = pool.map(brocken.clone(), signatur);
            assert_eq!(
                bytes(&signaturen),
                bytes(&referenz),
                "Lauf {lauf} mit {kerne} Kernen weicht von der sequentiellen Referenz ab"
            );
        }
    }
}

/// Der Join folgt der Brocken-Reihenfolge, auch wenn die Arbeit
/// rückwärts fertig wird.
#[test]
fn join_folgt_dem_index_nicht_der_ankunft() {
    let n = 48usize;
    let pool = Pool::with_threads(8);
    // Brocken n-1 wird am schnellsten fertig, Brocken 0 am langsamsten —
    // die Ankunftsreihenfolge ist die umgekehrte Index-Reihenfolge.
    let ergebnisse = pool.map((0..n).collect::<Vec<_>>(), move |i| {
        std::thread::sleep(Duration::from_millis((n as u64 - 1 - i as u64) * 2));
        i * i
    });
    assert_eq!(
        ergebnisse,
        (0..n).map(|i| i * i).collect::<Vec<_>>(),
        "Ergebnisse müssen in Brocken-Reihenfolge stehen"
    );
}

/// Reduce faltet streng links über die Brocken-Folge — bitgenau,
/// auch gegen eine böse Fertigstellungszeit und andere Kernzahlen.
#[test]
fn reduce_faltet_ohne_umgruppierung() {
    let werke: Vec<u64> = (0..180).map(|i| mische(i + 7)).collect();
    let brocken = split_len(werke.clone(), 9);
    let teile: Vec<f64> = brocken.iter().cloned().map(signatur).collect();
    let referenz = teile.iter().fold(0.0f64, |a, b| a + b);

    for kerne in [1usize, 3, 6] {
        let pool = Pool::with_threads(kerne);
        let gesamt = pool.reduce(
            brocken
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, b)| (b, brocken.len() - i))
                .collect::<Vec<_>>(),
            0.0f64,
            |(b, verzug)| {
                // Brocken 0 am spätesten fertig, der letzte am
                // frühesten — die Faltung darf davon nichts spüren.
                std::thread::sleep(Duration::from_millis(verzug as u64));
                signatur(b)
            },
            |a, b| a + b,
        );
        assert_eq!(
            gesamt.to_bits(),
            referenz.to_bits(),
            "Reduce mit {kerne} Kernen gruppierte um"
        );
    }
}

/// Panik ist ein Ergebnis: die erste Panik in Brocken-Reihenfolge
/// verlässt den Auftrag — und der Pool überlebt sie.
#[test]
fn erste_panik_gewinnt_nach_reihenfolge() {
    let pool = Pool::with_threads(8);
    let n = 24usize;
    let resultat = catch_unwind(AssertUnwindSafe(|| {
        pool.map((0..n).collect::<Vec<_>>(), move |i| {
            // Die späte Brocken-Panik (Index 3) schläft lang, die
            // frühe (Index 17) brennt sofort — ausgewählt wird
            // trotzdem Index 3, weil der Join nach Reihenfolge würfelt.
            if i == 3 {
                std::thread::sleep(Duration::from_millis(80));
                panic!("brenne-{i}");
            }
            if i == 17 {
                panic!("brenne-{i}");
            }
            black_box(i);
            i as u64
        })
    }));
    let payload = resultat.expect_err("der Auftrag muss die Panik auswerfen");
    let text = payload
        .downcast_ref::<String>()
        .expect("String-Panikpayload erwartet");
    assert_eq!(
        text, "brenne-3",
        "die Auswahl folgt der Reihenfolge, nicht der Zeit"
    );

    // Und weiter leben: derselbe Pool rechnet unverdrossen.
    let summen = pool.map(split_len(vec![1u64, 2, 3, 4], 2), |b: Vec<u64>| {
        b.iter().sum::<u64>()
    });
    assert_eq!(summen, vec![3, 7]);
}

/// Der Default-Pool (Maschinen-Kernzahl) rechnet dieselbe Arbeit
/// bytegleich wie der Einstern-Pool.
#[test]
fn maschinenpool_und_einstern_sind_bytegleich() {
    let werke: Vec<u64> = (0..90).map(|i| mische(i + 11)).collect();
    let brocken = split_len(werke, 7);
    let einer = Pool::with_threads(1).map(brocken.clone(), signatur);
    let alle = Pool::new().map(brocken, signatur);
    assert_eq!(bytes(&alle), bytes(&einer));
}

/// Der Leihweg (`map_scoped`) ist bytegleich dem ständigen Weg — und
/// dem Brunnen; der feste Join kennt keinen Unterschied der Türen.
#[test]
fn leihweg_ist_bytegleich_dem_staendigen_weg() {
    let werke: Vec<u64> = (0..140).map(|i| mische(i + 3)).collect();
    let brocken = split_len(werke, 11);
    let referenz = brocken.iter().cloned().map(signatur).collect::<Vec<_>>();
    for kerne in [1usize, 4] {
        let pool = Pool::with_threads(kerne);
        let staendig = pool.map(brocken.clone(), signatur);
        let geliehen = pool.map_scoped(brocken.clone(), signatur);
        assert_eq!(
            bytes(&staendig),
            bytes(&referenz),
            "Kerne {kerne}, ständiger Weg"
        );
        assert_eq!(bytes(&geliehen), bytes(&referenz), "Kerne {kerne}, Leihweg");
    }
    let brunnen = Pool::shared().map_scoped(brocken, signatur);
    assert_eq!(bytes(&brunnen), bytes(&referenz), "Brunnen");
}

/// Auch der Leihweg joinet nach Index, wenn die Arbeit rückwärts
/// fertig wird.
#[test]
fn leihweg_join_fest_unter_böser_zeit() {
    let n = 32usize;
    let pool = Pool::with_threads(8);
    let ergebnisse = pool.map_scoped((0..n).collect::<Vec<_>>(), move |i| {
        std::thread::sleep(Duration::from_millis((n as u64 - 1 - i as u64) * 2));
        (i as u64).wrapping_mul(7919)
    });
    assert_eq!(
        ergebnisse,
        (0..n)
            .map(|i| (i as u64).wrapping_mul(7919))
            .collect::<Vec<_>>()
    );
}
