//! Beweis für M7 Box 3 (Bake-Modus): der WGSL-Spiegel `bake.wgsl`
//! (getrieben von `re_wgpu::BakeGpu`) backt dieselbe Bestrahlungs-
//! stärke wie der CPU-Kern `re_render::bake` — Zug für Zug. Fall 1
//! ist die Okklusions-Szene des Unit-Tors (heller Himmel, schwarze
//! Kuppel über einem Texel), Fall 2 die known Bodenhalle mit
//! Leuchtkuppel über dem Bodenfeld. Szenen-Assert hält das Tor
//! ehrlich: im Hallenfall muss Licht ankommen. Läuft headless auf
//! dem Pi und in der CI (Software-Adapter llvmpipe).

use re_render::bake::{bake, BakePatch};
use re_render::pt::{PtCfg, PtScene};
use re_render::sdf::{SdfPrim, SdfScene, V3};
use re_wgpu::BakeGpu;

/// Toleranz wie in den übrigen Spiegeln: 1e-3 + 1e-5·max.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

fn boden(half: f32) -> BakePatch {
    BakePatch {
        origin: [-half, -half, 0.0],
        u: [2.0 * half, 0.0, 0.0],
        v: [0.0, 2.0 * half, 0.0],
        n: [0.0, 0.0, 1.0],
    }
}

#[test]
fn backofen_sammelt_keine_fremden_wege() {
    let be = match BakeGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };

    // Fall 1: Okklusion — schwarze Kuppel über Texel (2,4), heller
    // Himmel. Dieselbe Szene wie das CPU-Unit-Tor.
    let black = [0.0; 3];
    let sdf1 = SdfScene::from_prims(vec![SdfPrim::sphere([-1.0, 0.0, 1.3], 1.2, black)]);
    let albedo1 = vec![black];
    let sc1 = PtScene {
        sdf: &sdf1,
        albedo: &albedo1,
        ior: &[],
        cfg: PtCfg {
            sky: [0.9, 0.9, 0.9],
            ..Default::default()
        },
    };
    let cpu1 = bake(&sc1, &boden(2.0), 8, 48, 5);
    let gpu1 = be
        .bake(&sc1, &boden(2.0), 8, 48, 5)
        .expect("bake-readback 1");
    verglich(&gpu1, &cpu1, "Okklusion");

    // Fall 2: Bodenhalle mit Leuchtkuppel — gekrümmte Geometrie,
    // bunte Emission, gefärbter Himmel.
    let sdf2 = SdfScene::from_prims(vec![
        SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], black),
        SdfPrim::sphere([0.0, 6.0, 0.0], 2.0, [6.0, 4.5, 3.0]),
        SdfPrim::sphere([1.4, 0.8, 0.0], 0.8, black),
        SdfPrim::sphere([-1.6, 0.6, -0.8], 0.6, black),
    ]);
    let albedo2: Vec<V3> = vec![[0.6, 0.6, 0.62], black, [0.8, 0.25, 0.15], [0.2, 0.4, 0.8]];
    let sc2 = PtScene {
        sdf: &sdf2,
        albedo: &albedo2,
        ior: &[],
        cfg: PtCfg {
            tmax: 40.0,
            max_steps: 64,
            sky: [0.2, 0.25, 0.3],
            ..Default::default()
        },
    };
    // Horizontal versetztes Feld in Bodennähe (y-Achse hoch): das
    // Bake-Feld liegt bei z = 0.01, die Halle steht um den Ursprung.
    let patch2 = BakePatch {
        origin: [-2.0, 0.01, -2.0],
        u: [4.0, 0.0, 0.0],
        v: [0.0, 0.0, 4.0],
        n: [0.0, 1.0, 0.0],
    };
    let cpu2 = bake(&sc2, &patch2, 8, 32, 9);
    let gpu2 = be.bake(&sc2, &patch2, 8, 32, 9).expect("bake-readback 2");
    verglich(&gpu2, &cpu2, "Halle");

    // Szenen-Assert: in der Halle muss Licht ankommen — sonst wäre
    // das Tor eine leere Hülle.
    let sum: f32 = cpu2.iter().map(|p| p[0] + p[1] + p[2]).sum();
    assert!(sum > 1e-3, "Hallenbake komplett schwarz — Szene kaputt");
}

/// Zug-für-Zug-Vergleich mit Muster-Ausgabe (Texelzahl und Beispiele).
fn verglich(gpu: &[f32], cpu: &[[f32; 3]], fall: &str) {
    assert_eq!(gpu.len(), cpu.len() * 3);
    let mut fails = Vec::new();
    for (i, c) in cpu.iter().enumerate() {
        for k in 0..3 {
            let g = gpu[i * 3 + k];
            if !within(g, c[k]) {
                fails.push((i, k, g, c[k]));
            }
        }
    }
    if !fails.is_empty() {
        eprintln!(
            "{fall}: {} von {} Werten abweichend",
            fails.len(),
            gpu.len()
        );
        for (t, k, g, c) in fails.iter().take(12) {
            eprintln!("  Texel {t} Kanal {k}: gpu {g} cpu {c}");
        }
    }
    assert!(fails.is_empty(), "{fall}: Abweichungen Kern/Spiegel");
}
