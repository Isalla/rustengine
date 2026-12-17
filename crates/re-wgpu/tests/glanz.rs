//! Parity-Tor M18 Kiste 3: der Glanz-Spiegel `cs_glantz` und
//! `cs_daempfen` gegen die CPU-Kerne `re_render::glanz::{spiegelung,
//! ausleuchtung, dmpfen}` — Zug für Zug dieselbe Spur, Toleranz wie im
//! God-Rays-Tor (`1e-3 + 1e-5·max`, FMA-Ansammlungen auf der GPU
//! ausgenommen). Ohne Adapter wird übersprungen, nie gefälscht.

use re_render::glanz::{ausleuchtung, dmpfen, kabinett, spiegelung, Dmpfung, Glanz};
use re_wgpu::GlanzGpu;

/// Obergrenze — dieselbe Doktrin wie im GI- und Froxel-Tor.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Zwei Regler für dieselbe Kabinett-Szene — klein genug für den
/// Software-Adapter, groß genug für echte Marsch-Spuren.
fn regler(breit: u32, hohe: u32) -> Glanz {
    Glanz {
        breit,
        hohe,
        nah: 0.1,
        fern: 100.0,
        tangens: 0.5774,
        format: 1.5,
        schritte: 24,
        weite: 30.0,
        dicke: 0.3,
    }
}

#[test]
fn glanz_spiegel_und_kern_eine_spur() {
    let mut faelle = 0;
    let gpu = match GlanzGpu::neu() {
        Ok(g) => g,
        Err(_) => {
            eprintln!("kein Adapter — Test übersprungen");
            return;
        }
    };
    for (breite, hoehe) in [(48u32, 32u32), (64, 40)] {
        let g = regler(breite, hoehe);
        let feld = kabinett(breite, hoehe, g.nah, g.fern, g.tangens, g.format);
        // Modus 0: Spiegelung.
        let cpu = spiegelung(&feld, &g).expect("Kern");
        let gpu_aus = gpu.spiegelung(&feld, &g).expect("Spiegel");
        assert_eq!(cpu.len(), gpu_aus.len());
        for (c, d) in cpu.iter().zip(&gpu_aus) {
            for k in 0..3 {
                if !within(c[k], d[k]) {
                    faelle += 1;
                }
            }
        }
        // Modus 1: Streuung mit Spreizung und Samen.
        for (spreizung, samen) in [(0.35f32, 7u32), (0.8, 12345)] {
            let cpu = ausleuchtung(&feld, &g, spreizung, samen).expect("Kern");
            let gpu_aus = gpu
                .streuung(&feld, &g, spreizung, samen)
                .expect("Spiegel");
            for (c, d) in cpu.iter().zip(&gpu_aus) {
                for k in 0..3 {
                    if !within(c[k], d[k]) {
                        faelle += 1;
                    }
                }
            }
        }
        // Dämpfung: Scheiben-Taster auf dem Tiefenfeld.
        for (radius, stiche, staerke) in [(0.8f32, 16u32, 1.0f32), (1.6, 8, 2.0)] {
            let d = Dmpfung {
                breit: g.breit,
                hohe: g.hohe,
                nah: g.nah,
                fern: g.fern,
                tangens: g.tangens,
                format: g.format,
                radius,
                stiche,
                staerke,
                samen: 11,
            };
            let cpu = dmpfen(&feld.tiefe, &d).expect("Kern");
            let gpu_aus = gpu.daempfen(&feld.tiefe, &d).expect("Spiegel");
            for (c, e) in cpu.iter().zip(&gpu_aus) {
                if !within(*c, *e) {
                    faelle += 1;
                }
            }
        }
    }
    assert_eq!(faelle, 0, "Spiegel und Kern mussten Zug für Zug passen");
}
