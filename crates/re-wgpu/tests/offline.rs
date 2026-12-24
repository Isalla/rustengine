//! Beweis für M7 Box 3 (Offline-Modus): die GPU-Zusammensetzung
//! `re_wgpu::OfflineGpu` (Tracer-Spiegel, optional Rekonstruktor-
//! Spiegel) fährt dasselbe lineare Standbild wie der CPU-Kern
//! `re_render::offline::still_linear` — Zug für Zug. Beide Varianten
//! (mit und ohne Entrauschung) werden verglichen; ein Szenen-Assert
//! hält das Tor ehrlich (Treffer- und Streulicht muss ankommen).
//! Läuft headless auf dem Pi und in der CI (llvmpipe).

use re_render::offline::still_linear;
use re_render::pt::{PtCam, PtCfg, PtScene};
use re_render::rr::RrCfg;
use re_render::sdf::{SdfPrim, SdfScene, V3};
use re_wgpu::OfflineGpu;

/// Toleranz wie in den übrigen Spiegeln.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

#[test]
fn offline_still_sammelt_keine_fremden_wege() {
    let be = match OfflineGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let black = [0.0; 3];
    let sdf = SdfScene::from_prims(vec![
        SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], black),
        SdfPrim::sphere([0.0, 6.0, 0.0], 2.0, [6.0, 4.5, 3.0]),
        SdfPrim::sphere([1.4, 0.8, 0.0], 0.8, black),
        SdfPrim::sphere([-1.6, 0.6, -0.8], 0.6, black),
    ]);
    let albedo: Vec<V3> = vec![[0.6, 0.6, 0.62], black, [0.8, 0.25, 0.15], [0.2, 0.4, 0.8]];
    let sc = PtScene {
        sdf: &sdf,
        albedo: &albedo,
        ior: &[],
        cfg: PtCfg {
            max_depth: 3,
            tmax: 40.0,
            max_steps: 64,
            ..Default::default()
        },
    };
    let cam = PtCam::look_at([0.0, 1.6, 4.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], 16.0, 1.4);
    let (w, h) = (16, 16);

    // Fall 1: nackter Tracer-Fortschritt.
    let cpu = still_linear(&sc, &cam, w, h, 3, None);
    let gpu = be
        .still(&sc, &cam, w, h, 3, None)
        .expect("offline-readback");
    assert_eq!(gpu.len(), cpu.len());
    verglich(&gpu, &cpu, "Still");

    // Szenen-Assert: irgendwo muss Licht stehen (Boden + Kuppel).
    let max = cpu.iter().cloned().fold(0.0f32, f32::max);
    assert!(max > 0.05, "Bild schwarz — Szene kaputt ({max})");

    // Fall 2: mit Ray-Reconstruction entrauscht.
    let cfg = RrCfg::default();
    let cpu2 = still_linear(&sc, &cam, w, h, 3, Some(&cfg));
    let gpu2 = be
        .still(&sc, &cam, w, h, 3, Some(&cfg))
        .expect("offline-readback 2");
    verglich(&gpu2, &cpu2, "Still+RR");
}

/// Zug-für-Zug-Vergleich mit Muster-Ausgabe.
fn verglich(gpu: &[f32], cpu: &[f32], fall: &str) {
    let mut fails = Vec::new();
    for (i, (&g, &c)) in gpu.iter().zip(cpu.iter()).enumerate() {
        if !within(g, c) {
            fails.push((i / 3, i % 3, g, c));
        }
    }
    if !fails.is_empty() {
        eprintln!(
            "{fall}: {} von {} Werten abweichend",
            fails.len(),
            gpu.len()
        );
        for (p, k, g, c) in fails.iter().take(12) {
            eprintln!("  Pixel {p} Kanal {k}: gpu {g} cpu {c}");
        }
    }
    assert!(fails.is_empty(), "{fall}: Abweichungen Kern/Spiegel");
}
