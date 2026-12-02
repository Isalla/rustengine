//! Beweis für M8 Box B (VFX-GPU-Andockung): der additive Billboard-Pass
//! in `re_wgpu::fx` malt dieselbe Teilchen-Charge wie die CPU-Referenz
//! `re_vfx::raster::splat` — Kanal für Kanal. Toleranzfamilie „within“
//! (`1e-3 + 1e-5·max`), denn gespiegelt werden Division und `sqrt`;
//! beidseitig in f32 auf einem Rgba32Float-Ziel, blendbedingt ohne
//! 8-Bit-Quantisierung. Szenenmix: zwei Effektplätze mit Farb- und
//! Größenverlauf, teils überrandige und hintere Teilchen, feste Saat —
//! die Charge ist über Prozessgrenzen hinweg dieselbe.
//! Läuft headless auf dem Pi und in der CI (Software-Adapter llvmpipe).
//!
//! Die optionale Schnellstraße (`overlay_hw`, hardware-blendende
//! Instanz-Quads auf `Rgba16Float`) misst gegen dieselbe Referenz mit
//! der weiteren Familie „halb“, weil jede Teilsumme durchs Halbformat
//! rundet. Der Sammelpass bleibt die Paritäts-Wahrheit.

use re_render::Camera;
use re_vfx::raster::{self, FxCam};
use re_vfx::{Emitter, FxWorld, Module};
use re_wgpu::fx::FxGpu;

const W: u32 = 128;
const H: u32 = 96;
const CLEAR: [f32; 4] = [0.02, 0.03, 0.05, 1.0];

fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Toleranzfamilie „halb“: die Blend-Schnellstraße rundet jede
/// Teilsumme durch `Rgba16Float` — ulp nahe 1 ist ~1e-3 und wächst
/// mit dem Wert; bei zwanzig Überlagerungen summiert sich das in
/// Prozentnähe. Grosszügig bemessen, fängt Formaten-, Projektions-
/// und Reihenfehler immer noch sauber ab.
fn halb(a: f32, b: f32) -> bool {
    (a - b).abs() <= 5e-3 + 6e-2 * a.abs().max(b.abs())
}

/// Kamera, Erdbodenbrunnen und Fackel-Schwarm — dieselbe Folge für
/// CPU und GPU; geerntet nach 50 Takten.
fn szene() -> (FxCam, FxWorld) {
    let cam = Camera::perspective(
        glam::Vec3::new(0.0, 1.6, 6.0),
        glam::Vec3::new(0.0, 1.0, 0.0),
        glam::Vec3::Y,
        0.9,
        W as f32 / H as f32,
    );
    let fx_cam = FxCam {
        view_proj: cam.view_proj().to_cols_array(),
        size_scale: cam.proj.y_axis.y * H as f32 * 0.25,
    };

    let mut w = FxWorld::new(re_vfx::FxCfg::default());
    w.play(vec![
        Module::Emit(Emitter {
            origin: [0.0, 0.0, 0.0],
            axis: [0.0, 1.0, 0.0],
            spread: 0.7,
            speed: [1.2, 2.2],
            life: [1.0, 2.0],
            rate: 90.0,
            burst: 24,
        }),
        Module::Gravity {
            g: [0.0, -4.0, 0.0],
        },
        Module::Drag { per_step: 0.01 },
        Module::ColorLerp {
            from: [1.0, 0.55, 0.10, 0.9],
            to: [0.85, 0.05, 0.05, 0.0],
        },
        Module::SizeLerp {
            from: 0.30,
            to: 0.02,
        },
    ]);
    w.play(vec![
        Module::Emit(Emitter {
            origin: [1.4, 1.1, -0.6],
            axis: [0.0, 0.4, 1.0],
            spread: 1.0,
            speed: [0.3, 0.9],
            life: [1.6, 2.4],
            rate: 45.0,
            burst: 8,
        }),
        Module::Gravity { g: [0.0, 0.6, 0.0] }, // Aufwind über dem Ursprung
        Module::Swirl { per_step: 0.06 },
        Module::ColorLerp {
            from: [0.20, 0.60, 1.0, 0.8],
            to: [0.02, 0.10, 0.35, 0.0],
        },
    ]);
    for _ in 0..50 {
        w.step(1.0 / 60.0);
    }
    (fx_cam, w)
}

#[test]
fn gpu_billboard_charge_spiegelt_die_cpu_referenz() {
    let gpu = match FxGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let (cam, welt) = szene();
    let charge = welt.charge_bytes();
    assert_eq!(charge.len(), welt.instances().len() * 32, "Schritt 32");
    assert!(welt.instances().len() >= 8, "Szenen-Assert: Teilchen da");

    // CPU-Referenz: dieselbe Startfläche, dieselbe Charge.
    let mut cpu = Vec::with_capacity((W as usize) * (H as usize) * 4);
    for _ in 0..(W as usize * H as usize) {
        cpu.extend_from_slice(&CLEAR);
    }
    raster::splat(&mut cpu, W, H, &cam, welt.instances());

    let roh = gpu.overlay(W, H, CLEAR, &cam, charge).expect("overlay");
    assert_eq!(roh.len(), cpu.len());

    // Nicht leer: deutlich mehr als ein paar Zufallspixel müssen leuchten.
    let leuchtend = cpu
        .chunks_exact(4)
        .filter(|p| p.iter().zip(CLEAR).any(|(a, c)| (a - c).abs() > 1e-4))
        .count();
    assert!(
        leuchtend > 800,
        "Tor darf nicht leer sein ({leuchtend} Pixel)"
    );

    let mut schlecht = 0usize;
    let mut schlimm = (0.0f32, 0usize);
    for (i, (c, g)) in cpu.iter().zip(&roh).enumerate() {
        if !within(*c, *g) {
            schlecht += 1;
            let d = (c - g).abs();
            if d > schlimm.0 {
                schlimm = (d, i);
            }
        }
    }
    assert_eq!(
        schlecht,
        0,
        "keine Abweichung über Toleranz: {} Kanäle, schlimmster Δ {:.6} bei Pixel {} Kanal {}",
        schlecht,
        schlimm.0,
        schlimm.1 / 4,
        schlimm.1 % 4
    );

    if let Ok(path) = std::env::var("RE_FX_PNG") {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let mut combo = image::RgbaImage::new(W * 2 + 8, H);
        for y in 0..H {
            for x in 0..W {
                let i = ((y * W + x) as usize) * 4;
                combo.put_pixel(
                    x,
                    y,
                    image::Rgba([q(cpu[i]), q(cpu[i + 1]), q(cpu[i + 2]), q(cpu[i + 3])]),
                );
                combo.put_pixel(
                    x + W + 8,
                    y,
                    image::Rgba([q(roh[i]), q(roh[i + 1]), q(roh[i + 2]), q(roh[i + 3])]),
                );
            }
        }
        combo.save(&path).expect("PNG");
        eprintln!("geschrieben: {path}");
    }
}

#[test]
fn leere_charge_ist_nur_die_startflaeche() {
    let gpu = match FxGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let cam = FxCam {
        view_proj: [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        size_scale: 24.0,
    };
    let roh = gpu.overlay(8, 8, CLEAR, &cam, &[]).expect("overlay");
    for (i, v) in roh.iter().enumerate() {
        assert!((v - CLEAR[i % 4]).abs() <= 1e-6, "nur Klarfarbe, Pixel {i}");
    }
}

/// Die Schnellstraße muss dieselbe Charge malen wie die CPU-Referenz —
/// nur mit der durchs Halbformat bedingten Bandbreite. Zusätzlich wird
/// die Schlimmste Abweichung ausgegeben, damit die Marge des Bandes
/// messbar bleibt (und auf der Bank-PC-NVIDIA nachprüfbar).
#[test]
fn hardware_blend_schnellstrasse_spiegelt_die_cpu_referenz() {
    let gpu = match FxGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let (cam, welt) = szene();
    let charge = welt.charge_bytes();
    assert!(welt.instances().len() >= 8, "Szenen-Assert: Teilchen da");

    let mut cpu = Vec::with_capacity((W as usize) * (H as usize) * 4);
    for _ in 0..(W as usize * H as usize) {
        cpu.extend_from_slice(&CLEAR);
    }
    raster::splat(&mut cpu, W, H, &cam, welt.instances());

    let roh = gpu
        .overlay_hw(W, H, CLEAR, &cam, charge)
        .expect("overlay_hw");
    assert_eq!(roh.len(), cpu.len());

    let leuchtend = cpu
        .chunks_exact(4)
        .filter(|p| p.iter().zip(CLEAR).any(|(a, c)| (a - c).abs() > 1e-4))
        .count();
    assert!(
        leuchtend > 800,
        "Tor darf nicht leer sein ({leuchtend} Pixel)"
    );

    let mut schlecht = 0usize;
    let mut schlimm = (0.0f32, 0usize);
    for (i, (c, g)) in cpu.iter().zip(&roh).enumerate() {
        if !halb(*c, *g) {
            schlecht += 1;
            let d = (c - g).abs();
            if d > schlimm.0 {
                schlimm = (d, i);
            }
        }
    }
    let gesamt: f32 = cpu
        .iter()
        .zip(&roh)
        .map(|(c, g)| (c - g).abs())
        .fold(0.0f32, f32::max);
    eprintln!("overlay-hw: schlimmster Δ über alle Kanäle {gesamt:?}");
    assert_eq!(
        schlecht,
        0,
        "Schnellstraße außerhalb des Halb-Bandes: {} Kanäle, schlimmster Δ {:.6} bei Pixel {} Kanal {}",
        schlecht,
        schlimm.0,
        schlimm.1 / 4,
        schlimm.1 % 4
    );

    if let Ok(path) = std::env::var("RE_FX_HW_PNG") {
        let sammel = gpu.overlay(W, H, CLEAR, &cam, charge).expect("overlay");
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        let mut combo = image::RgbaImage::new(W * 3 + 16, H);
        for y in 0..H {
            for x in 0..W {
                let i = ((y * W + x) as usize) * 4;
                combo.put_pixel(
                    x,
                    y,
                    image::Rgba([q(cpu[i]), q(cpu[i + 1]), q(cpu[i + 2]), q(cpu[i + 3])]),
                );
                combo.put_pixel(
                    x + W + 8,
                    y,
                    image::Rgba([
                        q(sammel[i]),
                        q(sammel[i + 1]),
                        q(sammel[i + 2]),
                        q(sammel[i + 3]),
                    ]),
                );
                combo.put_pixel(
                    x + 2 * (W + 8),
                    y,
                    image::Rgba([q(roh[i]), q(roh[i + 1]), q(roh[i + 2]), q(roh[i + 3])]),
                );
            }
        }
        combo.save(&path).expect("PNG");
        eprintln!("geschrieben: {path}");
    }
}

#[test]
fn overlay_hw_leere_charge_ist_nur_die_startflaeche() {
    let gpu = match FxGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let cam = FxCam {
        view_proj: [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ],
        size_scale: 24.0,
    };
    let roh = gpu.overlay_hw(8, 8, CLEAR, &cam, &[]).expect("overlay_hw");
    // Das Halbformat rundet die Startfläche — Familie „within“ genügt.
    for (i, v) in roh.iter().enumerate() {
        assert!(
            within(*v, CLEAR[i % 4]),
            "nur Klarfarbe, Pixel {i}: {v} vs {}",
            CLEAR[i % 4]
        );
    }
}
