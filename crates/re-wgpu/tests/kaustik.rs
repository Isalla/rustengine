//! Beweis fuer den Kaustikkasten (erster Schlag): der f32-Kern aus
//! `re_render::kaustik` laeuft durch den WGSL-Spiegel `kaustik.wgsl`
//! (getrieben von `re_wgpu::KaustikGpu`) — Sonde fuer Sonde. Tor 1:
//! ueber der ruhigen Haut (Null-Blatt) ist die Kurve null, der Fokus
//! eins — uebrig bleibt der rationale Beer-Fade, und der muss BITGENAU
//! stehen: bei laplace = 0 verschwindet jede FMA-Kontraktion, hier
//! gibt es nichts zu verhandeln. Tor 2: ein krauses Hash-Blatt mit
//! 997 LCG-Sonden (Gitter und Nichtgitter, flach und tief, klar und
//! milchig) muss innerhalb der Rechenpfad-Ulps sitzen (FMA-Kontraktion
//! in Kurve und Beer-Nenner, Doktrin wie im Brechungs-Tor). Laeuft
//! headless (Software-Adapter llvmpipe).

use re_render::brechung::{brechungsdurchlaessigkeit, BrechungOptik};
use re_render::kaustik::{kaustik_boden, KAPPE};
use re_wgpu::{KaustikGpu, KaustikSonde};

/// Toleranz wie in den uebrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Deterministisches krauses Blatt (hash-gesteuert, endlich).
fn feldwert(i: u32) -> f32 {
    let mut h = i.wrapping_mul(2_654_435_761) ^ 0x9e37_79b9;
    h ^= h >> 15;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    ((h % 2001) as f32) * 5e-3 - 5.0
}

#[allow(clippy::too_many_arguments)] // das volle Blatt plus Optik und Sonde an einer Pruefstelle
fn pruefung(
    be: &KaustikGpu,
    feld: &[f32],
    kanten: u32,
    laenge: f32,
    schiebung: (f32, f32),
    optik: &BrechungOptik,
    orte: &[KaustikSonde],
    exakt_bis: usize,
) {
    let out = be
        .boden(feld, kanten, laenge, schiebung, optik, orte)
        .unwrap();
    assert_eq!(out.len(), orte.len() * 4);
    for (i, s) in orte.iter().enumerate() {
        let soll = kaustik_boden(
            feld,
            kanten as usize,
            laenge,
            schiebung.0,
            schiebung.1,
            s.x,
            s.z,
            s.tiefe,
            optik,
        )
        .unwrap();
        let soll_feld = [soll.helligkeit, soll.farbe[0], soll.farbe[1], soll.farbe[2]];
        for (j, (ist, sn)) in out[i * 4..i * 4 + 4].iter().zip(soll_feld).enumerate() {
            let wo = format!("Sonde {i} ({}, {}, tief {}) Wert {j}", s.x, s.z, s.tiefe);
            if i < exakt_bis {
                assert_eq!(ist, &sn, "bitgenaue Paritaet gebrochen: {wo}");
            } else {
                assert!(within(*ist, sn), "Ulps-Fehler: {wo}: {ist} vs {sn}");
            }
        }
        // Und der Beer-Anteil stimmt einzeln: Helligkeit mal Fade.
        let licht = brechungsdurchlaessigkeit(s.tiefe, optik);
        assert!(
            within(out[i * 4 + 1], out[i * 4] * licht[0]),
            "Farbbruch r {i}"
        );
        assert!(
            within(out[i * 4 + 3], out[i * 4] * licht[2]),
            "Farbbruch b {i}"
        );
    }
}

#[test]
fn kaustik_lauft_sonde_fuer_sonde() {
    let be = match KaustikGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("uebersprungen: keine GPU ({e})");
            return;
        }
    };

    // Tor 1: ruhige Haut — Null-Blatt, alle Sonden bitgenau; Klarheit
    // und Truebung wechseln, der Fokus bleibt eins.
    let null = vec![0.0f32; 16 * 16];
    let ruhige: Vec<KaustikSonde> = [
        (3.5f32, -7.25f32, 0.0f32),
        (120.0, -40.0, 2.5),
        (-777.0, 65.5, 40.0),
        (0.25, 0.5, 250.0),
    ]
    .iter()
    .map(|(x, z, d)| KaustikSonde {
        x: *x,
        z: *z,
        tiefe: *d,
    })
    .collect();
    for optik in [
        BrechungOptik::default(),
        BrechungOptik {
            truebung: 0.05,
            ..BrechungOptik::default()
        },
    ] {
        pruefung(&be, &null, 16, 100.0, (0.0, 0.0), &optik, &ruhige, 4);
        // Auf der ruhigen Haut ist die Helligkeit partout eins.
        let out = be
            .boden(&null, 16, 100.0, (0.0, 0.0), &optik, &ruhige)
            .unwrap();
        for i in 0..ruhige.len() {
            assert_eq!(out[i * 4], 1.0, "die ruhige Haut ballt: {}", out[i * 4]);
        }
    }

    // Tor 2: krauses Hash-Blatt auf enger Kachel (Masche 4 m — da
    // ballt die Kurve wirklich), Gitter-Sonden (Verschiebung exakt in
    // f32) plus 997 LCG-Sonden mit Tiefen bis 120 m, dazu ein milchiger
    // Durchgang.
    let n = 16u32;
    let l = 64.0f32;
    let masche = l / n as f32;
    let feld: Vec<f32> = (0..n * n).map(feldwert).collect();
    let schieb = (8.0f32, 0.0f32);

    let mut orte: Vec<KaustikSonde> = Vec::new();
    for z in 0..n {
        for x in 0..n {
            orte.push(KaustikSonde {
                x: schieb.0 + x as f32 * masche,
                z: schieb.1 + z as f32 * masche,
                tiefe: 2.0 + z as f32 * 7.0,
            });
        }
    }
    let gitter = orte.len();
    let mut r = 0xcafe_babeu32;
    for _ in 0..997 {
        r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let x = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 128.0 - 64.0;
        r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let z = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 128.0 - 64.0;
        r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let tiefe = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 120.0;
        orte.push(KaustikSonde { x, z, tiefe });
    }
    // Die Kappe muss vorkommen — sonst beweist Tor 2 nur die Mitte.
    let hell: Vec<KaustikSonde> = orte
        .iter()
        .filter(|s| {
            kaustik_boden(
                &feld,
                n as usize,
                l,
                schieb.0,
                schieb.1,
                s.x,
                s.z,
                s.tiefe,
                &BrechungOptik::default(),
            )
            .unwrap()
            .helligkeit
                >= KAPPE
        })
        .copied()
        .collect();
    assert!(
        !hell.is_empty(),
        "kein einziger ueberbelichteter Kern — Blatt zu brav"
    );

    pruefung(
        &be,
        &feld,
        n,
        l,
        schieb,
        &BrechungOptik::default(),
        &orte,
        gitter,
    );
    pruefung(
        &be,
        &feld,
        n,
        l,
        schieb,
        &BrechungOptik {
            truebung: 0.25,
            ..BrechungOptik::default()
        },
        &orte[..257],
        0,
    );
}
