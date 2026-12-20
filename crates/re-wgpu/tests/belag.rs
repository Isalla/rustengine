//! Parity-Tor M18 Kiste 7: die Belag-Pfade `belag.wgsl` gegen den
//! CPU-Kern `re_render::belag` — Texel für Texel mit der
//! Doktrin-Toleranz (`1e-3 + 1e-5·max`, FMA-Ansammlungen auf der GPU
//! ausgenommen); wo der Kern bitgleichen Durchgriff geht (außerhalb
//! der Wurf-Box, Stärke null, vergangen) muss die GPU dasselbe Wort
//! liefern. Ohne Adapter wird übersprungen, nie gefälscht.

use re_render::belag::{abziehen, deckung_karte, kanonwand, Abdruck, Art};
use re_wgpu::BelagGpu;

/// Obergrenze — dieselbe Doktrin wie im Film- und VSM-Tor.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

#[test]
fn belag_kanne_und_abzug_eine_rechnung() {
    let gpu = match BelagGpu::neu() {
        Ok(g) => g,
        Err(_) => {
            eprintln!("kein Adapter — Test übersprungen");
            return;
        }
    };
    let w = kanonwand();
    let mut faelle = 0;

    for art in [Art::Blut, Art::Russ, Art::Spray] {
        for (rand, saat, teilung, alter) in [
            (10u32, 7u32, 1u32, 0.0f32),
            (4, 991, 2, 30.0),
            (16, 13, 1, 59.0),
        ] {
            let d = Abdruck {
                art,
                rand,
                saat,
                alter,
                lebensdauer: 60.0,
                ..Abdruck::kanon(art)
            };
            // 1) Deckungs-Karte: Kern und GPU Zug für Zug.
            let k = deckung_karte(&w, &d, teilung).unwrap();
            let g = gpu.deckung(&w, &d, teilung).expect("deckung");
            assert_eq!(k.len(), g.len());
            for (i, (e, got)) in k.iter().zip(&g).enumerate() {
                if !within(*e, *got) {
                    faelle += 1;
                    if faelle <= 5 {
                        eprintln!("deckung {art:?} #{i}: Kern {e} GPU {got}");
                    }
                }
            }
            // 2) Abzug: gemischte Albedo, zwei Stärken.
            for staeke in [1.0f32, 0.5] {
                let ke = abziehen(&w, &d, staeke, teilung).unwrap();
                let ge = gpu.abzug(&w, &d, staeke, teilung).expect("abzug");
                for (i, (a, b)) in ke.albedo.iter().zip(&ge.albedo).enumerate() {
                    for c in 0..3 {
                        if !within(a[c], b[c]) {
                            faelle += 1;
                            if faelle <= 5 {
                                eprintln!(
                                    "abzug {art:?}/{staeke} #{i}[{c}]: Kern {} GPU {}",
                                    a[c], b[c]
                                );
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(faelle, 0, "Belag-Pfade divergierten in {faelle} Faellen");

    // Durchgriff-Beweis: außerhalb der Box liefert die GPU das
    // Eingangswort bitgleich — und der vergangene Wurf rubert nirgends.
    let frisch = Abdruck::kanon(Art::Blut);
    let ge = gpu.abzug(&w, &frisch, 1.0, 1).expect("abzug frisch");
    let vergangen = Abdruck {
        alter: 60.0,
        ..frisch
    };
    let gv = gpu.abzug(&w, &vergangen, 1.0, 1).expect("abzug alt");
    for (i, (o, g)) in w.albedo.iter().zip(&gv.albedo).enumerate() {
        assert_eq!(*o, *g, "vergangener Wurf rubert #{i}");
    }
    let k = deckung_karte(&w, &frisch, 1).unwrap();
    for (i, e) in k.iter().enumerate() {
        if *e == 0.0 {
            assert_eq!(w.albedo[i], ge.albedo[i], "Durchgriff divergiert #{i}");
        }
    }
}
