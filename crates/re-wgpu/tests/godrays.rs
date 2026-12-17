//! Parity-Tor M18 Kiste 2: der God-Rays-Spiegel `cs_glow` gegen den
//! CPU-Kern `re_render::godrays::gluhen` — Zug für Zug dieselbe Spur,
//! Toleranz wie im Froxel-Tor (`1e-3 + 1e-5·max`, FMA-Ansammlungen
//! auf der GPU ausgenommen). Ohne Adapter wird übersprungen, nie
//! gefälscht.

use re_render::godrays::{gluhen, Glow};
use re_wgpu::GlowGpu;

/// Obergrenze — dieselbe Doktrin wie im GI- und Froxel-Tor.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Himmel offen, Unten-links verstellt — die Sonne in der Mitte.
fn maske(w: u32, h: u32) -> Vec<f32> {
    (0..w * h)
        .map(|i| {
            let y = i / w;
            let x = i % w;
            if y >= h / 2 && x < w / 2 {
                0.0
            } else {
                1.0
            }
        })
        .collect()
}

#[test]
fn glow_spiegel_und_kern_eine_spur() {
    let mut faelle = 0;
    for (stiche, dichte, entscheid, gewicht) in [
        (12u32, 0.6f32, 0.9f32, 1.0f32),
        (64, 1.0, 1.0, 0.75),
        (7, 0.25, 0.55, 3.0),
    ] {
        let g = Glow {
            breit: 48,
            hoch: 32,
            sonne: [24.0, 16.0],
            stiche,
            dichte,
            entscheid,
            gewicht,
        };
        let m = maske(48, 32);
        let cpu = gluhen(&m, &g).expect("Kern");
        let gpu = match GlowGpu::neu() {
            Ok(gpu) => gpu.gluhen(&m, &g).expect("Spiegel"),
            Err(_) => {
                eprintln!("kein Adapter — Test übersprungen");
                return;
            }
        };
        assert_eq!(cpu.len(), gpu.len());
        for (c, d) in cpu.iter().zip(&gpu) {
            if !within(*c, *d) {
                faelle += 1;
            }
        }
    }
    assert_eq!(faelle, 0, "Spiegel und Kern mussten Zug für Zug passen");
}
