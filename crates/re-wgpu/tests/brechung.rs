//! Beweis für M25 Kiste 1 (Brechungs-Durchgang): der f32-Kern aus
//! `re_render::brechung` läuft durch den WGSL-Spiegel `brechung.wgsl`
//! (getrieben von `re_wgpu::BrechungGpu`) — Sonde für Sonde.
//! Tor 1: Sonden ohne Wassersäule (tiefe 0) und ebene Normale im
//! Senkrechtblick müssen BITGENAU stehen — Versatz 0, Fresnel `F0`,
//! Durchlässigkeit 1; hier gibt es nichts zu verhandeln. Tor 2: ein
//! dichter Schwung geneigter Sonden (LCG) muss innerhalb der
//! Rechenpfad-Ulps sitzen (FMA-Kontraktion, Doktrin wie im
//! Meer-Tor). Läuft headless auf dem Pi und in der CI
//! (Software-Adapter llvmpipe).

use re_render::brechung::{brechung, BrechungOptik, F0_WASSER};
use re_wgpu::{BrechungGpu, Sonden};

/// Toleranz wie in den übrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

#[test]
fn brechung_lauft_sonde_fuer_sonde() {
    let be = match BrechungGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let optik = BrechungOptik::default();

    // Tor 1: bitgenaue Randlaeufe — ohne Wassersaeule ist alles
    // Identitaet, ebene Normale im Senkrechtblick ebenso.
    let exakt: Vec<Sonden> = [
        ([0.0f32, 1.0, 0.0], 0.0f32, 1.0f32),
        ([0.6f32, 0.8, 0.0], 0.0, 1.0),
        ([0.0f32, 1.0, 0.0], 3.0, 1.0),
        ([-0.25f32, 1.0, 0.5], 0.0, 0.5),
    ]
    .iter()
    .map(|(n, t, c)| Sonden {
        normale: *n,
        tiefe: *t,
        cos: *c,
    })
    .collect();
    let out = be.brechung(&optik, &exakt).unwrap();
    for (i, s) in exakt.iter().enumerate() {
        let soll = brechung(s.normale, s.tiefe, s.cos, &optik).unwrap();
        let o = i * 6;
        assert_eq!(out[o], soll.versatz.0, "Versatz-x bit bei Sonde {i}");
        assert_eq!(out[o + 1], soll.versatz.1, "Versatz-z bit bei Sonde {i}");
        assert_eq!(out[o + 2], soll.fresnel, "Fresnel bit bei Sonde {i}");
        if s.cos >= 1.0 {
            assert_eq!(out[o + 2], F0_WASSER, "Senkrechtblick trifft F0");
        }
        for k in 0..3 {
            let soll_k = soll.durchlaessigkeit[k];
            let ist_k = out[o + 3 + k];
            if s.tiefe == 0.0 {
                assert_eq!(ist_k, soll_k, "Durchlaessigkeit bit bei Sonde {i}");
            } else {
                assert!(within(ist_k, soll_k), "Ebene Sonde {i} Kanal {k}");
            }
        }
    }

    // Tor 2: dichte geneigte Sonden per LCG — Versatz, Fresnel und
    // Durchlässigkeit innerhalb der Ulps, nirgends NaN.
    let mut orte: Vec<Sonden> = Vec::new();
    let mut r = 0x5ea1_1234u32;
    for _ in 0..997 {
        r = r.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let nx = (r >> 8) as f32 * (1.0 / 16_777_216.0) * 1.6 - 0.8;
        let nz = (r >> 4) as f32 * (1.0 / 16_777_216.0) * 1.6 - 0.8;
        let tiefe = (r >> 16) as f32 * (1.0 / 16_777_216.0) * 4.0;
        let cos = 0.15 + (r >> 12) as f32 * (1.0 / 16_777_216.0) * 0.85;
        orte.push(Sonden {
            normale: [nx, 1.0, nz],
            tiefe,
            cos,
        });
    }
    let out = be.brechung(&optik, &orte).unwrap();
    assert_eq!(out.len(), orte.len() * 6);
    for (i, s) in orte.iter().enumerate() {
        let soll = brechung(s.normale, s.tiefe, s.cos, &optik).unwrap();
        let o = i * 6;
        let paare = [
            (out[o], soll.versatz.0, "Versatz-x"),
            (out[o + 1], soll.versatz.1, "Versatz-z"),
            (out[o + 2], soll.fresnel, "Fresnel"),
            (out[o + 3], soll.durchlaessigkeit[0], "Durchlaessigkeit-r"),
            (out[o + 4], soll.durchlaessigkeit[1], "Durchlaessigkeit-g"),
            (out[o + 5], soll.durchlaessigkeit[2], "Durchlaessigkeit-b"),
        ];
        for (ist, sollwert, name) in paare {
            assert!(ist.is_finite(), "{name} NaN bei Sonde {i}");
            assert!(
                within(ist, sollwert),
                "{name} Rechenpfad-Fehlschuss Sonde {i}: GPU {ist} vs CPU {sollwert}"
            );
        }
    }
}
