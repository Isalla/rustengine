//! Beweis fuer den Wolkenkasten (erster Schlag): der f32-Kern aus
//! `re_render::wolkenform` laeuft durch den WGSL-Spiegel
//! `wolkenform.wgsl` (getrieben von `re_wgpu::WolkenformGpu`) — Sonde
//! fuer Sonde. Tor 1: ruhige Sonden (kein Wind, kein Wirbel; Wind
//! unter der Richtungsschwelle) muessen BITGENAU stehen — der Kern
//! ist dort die unversehrte Huellendichte; hier gibt es nichts zu
//! verhandeln. Tor 2: ein Sturm aus LCG-Sonden (Wind, Drift, Dehnung,
//! Risse, Wirbel mit Auge und Trichter) muss innerhalb der
//! Rechenpfad-Ulps sitzen (FMA-Kontraktion, Doktrin wie im
//! Brechungs-Tor). Laeuft headless (Software-Adapter llvmpipe).

use re_render::clouds::CloudLayer;
use re_render::wolkenform::{wolken_bild, Wirbel, Wolkenwind};
use re_wgpu::{WolkenSonde, WolkenformGpu};

/// Toleranz wie in den uebrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

fn schicht() -> CloudLayer {
    CloudLayer {
        base_y: 18.0,
        top_y: 40.0,
        band: 6.0,
        coverage: 0.5,
        density: 0.8,
        scale: 90.0,
        g: 0.6,
        ms: 0.15,
        albedo: [1.0, 1.0, 1.0],
        seed: 7,
    }
}

fn feld(w: &Wolkenwind, l: &CloudLayer, orte: &[WolkenSonde]) -> Vec<f32> {
    orte.iter()
        .flat_map(|s| {
            let b = wolken_bild(w, l, [s.x, s.y, s.z]).unwrap();
            [
                b.feld_x,
                b.feld_z,
                b.drall,
                b.loch,
                b.auge,
                b.trichter,
                b.bedeckung,
                b.bedeckung_roh,
                b.dichte,
            ]
        })
        .collect()
}

#[test]
fn wolkenform_lauft_sonde_fuer_sonde() {
    let be = match WolkenformGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("uebersprungen: keine GPU ({e})");
            return;
        }
    };
    let l = schicht();

    // Tor 1: bitgenaue Randlaeufe — ohne Wind und Wirbel ist alles
    // Identitaet, Wind unter der Richtungsschwelle ebenso.
    let ruhige: Vec<WolkenSonde> = [
        (120.0f32, 29.0f32, -40.0f32),
        (-3500.0, 20.0, 900.0),
        (77.0, 39.5, 12.0),
        (0.0, 29.0, 0.0),
    ]
    .iter()
    .map(|(x, y, z)| WolkenSonde {
        x: *x,
        y: *y,
        z: *z,
    })
    .collect();
    for w in [
        Wolkenwind::neu(0.0, 0.0, 0.0, 0.6, 0.0, 0.0).unwrap(),
        Wolkenwind::neu(0.04, 0.0, 900.0, 1.0, 2.0, 1.0).unwrap(),
    ] {
        let out = be.bild(&w, &l, &ruhige).unwrap();
        let soll = feld(&w, &l, &ruhige);
        for (i, (ist, sn)) in out.iter().zip(soll.iter()).enumerate() {
            assert_eq!(ist, sn, "ruhiger Ausfall bei Sonde {i} Wert {i}");
        }
    }

    // Tor 2: dichte LCG-Sonden im Sturm — Drift, Dehnung, Risse und ein
    // Wirbel mit Auge und vollem Trichter; alles innerhalb der Ulps,
    // nirgends NaN, Blenden in Spanne.
    let wv = Wirbel::neu(-400.0, 250.0, 2.9, 5200.0, 0.9, 1.0).unwrap();
    let sturm = Wolkenwind::neu(26.0, -14.0, 2.5e4, 0.8, 2.4, 0.8)
        .unwrap()
        .mit_wirbel(wv);
    let mut orte: Vec<WolkenSonde> = Vec::new();
    let mut r = 0x5ea1_1234u32;
    for _ in 0..997 {
        r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let x = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 12_000.0 - 6_000.0;
        let z = (r >> 4) as f32 * (1.0 / 16_777_216.0) * 12_000.0 - 6_000.0;
        let y = 18.0 + (r >> 16) as f32 * (1.0 / 16_777_216.0) * 22.0;
        orte.push(WolkenSonde { x, y, z });
    }
    let out = be.bild(&sturm, &l, &orte).unwrap();
    let soll = feld(&sturm, &l, &orte);
    assert_eq!(out.len(), soll.len());
    let namen = [
        "Feld-x",
        "Feld-z",
        "Drall",
        "Loch",
        "Auge",
        "Trichter",
        "Bedeckung",
        "Bedeckung roh",
        "Dichte",
    ];
    for (i, (ist, sn)) in out.iter().zip(soll.iter()).enumerate() {
        assert!(ist.is_finite(), "{} NaN bei Sonde {}", namen[i % 9], i / 9);
        assert!(
            within(*ist, *sn),
            "{} Rechenpfad-Fehlschuss Sonde {}: GPU {ist} vs CPU {sn}",
            namen[i % 9],
            i / 9
        );
    }
    // Die Blenden halten ihre Spanne auch auf dem Geraet.
    for (i, o) in out.chunks_exact(9).enumerate() {
        assert!(
            (0.0..=1.0).contains(&o[6]),
            "Bedeckung ueber Spanne bei {i}"
        );
        assert!((0.0..=1.0).contains(&o[3]), "Loch ueber Spanne bei {i}");
        assert!(o[8] <= l.density + 1e-3, "Dichte ueber Maximum bei {i}");
    }
}
