//! Beweis für M7 Box 2 (Ray-Reconstruction): der WGSL-Spiegel
//! `rr.wgsl` (getrieben von `re_wgpu::RrGpu`) rekonstruiert dasselbe
//! Bild wie der CPU-Kern `re_render::rr` — Zug für Zug. Eingabe ist ein
//! echter Path-Tracer-Fortschritt (8 Pässe über der Bodenhalle), die
//! Führung zieht derselbe Strom wie `PtAccum::pass`. Ein zweiter Fall
//! prüft eine künstliche Zwei-Flächen-Szene (harte Albedo-/Normal-
//! kante). Szenen-Assert hält das Tor ehrlich: der Spiegel muss das
//! Bild tatsächlich verändern, nicht nur durchreichen. Läuft headless
//! auf dem Pi und in der CI (Software-Adapter llvmpipe).

use re_render::pt::{PtAccum, PtCam, PtCfg, PtScene};
use re_render::rr::{guides, reconstruct, RrCfg};
use re_render::sdf::{SdfPrim, SdfScene, V3};
use re_wgpu::RrGpu;

/// Toleranz wie in den übrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps, über fünf À-Trous-Stufen skaliert der Betrag.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Die Path-Tracer-Halle: grauer Boden, Leuchtkuppel, zwei Diffus-
/// Kugeln — gekrümmte Führungen, helle Emission, Streulicht.
fn halle() -> (SdfScene, Vec<V3>) {
    let black = [0.0; 3];
    let sdf = SdfScene::from_prims(vec![
        SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], black),
        SdfPrim::sphere([0.0, 6.0, 0.0], 2.0, [6.0, 4.5, 3.0]),
        SdfPrim::sphere([1.4, 0.8, 0.0], 0.8, black),
        SdfPrim::sphere([-1.6, 0.6, -0.8], 0.6, black),
    ]);
    let albedo = vec![[0.6, 0.6, 0.62], black, [0.8, 0.25, 0.15], [0.2, 0.4, 0.8]];
    (sdf, albedo)
}

fn kamera() -> PtCam {
    PtCam::look_at([0.0, 1.6, 4.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], 16.0, 1.4)
}

fn tracer_cfg() -> PtCfg {
    PtCfg {
        max_depth: 3,
        tmax: 40.0,
        max_steps: 64,
        ..Default::default()
    }
}

#[test]
fn rekonstruktion_sammelt_keine_fremden_wege() {
    let be = match RrGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let cfg = RrCfg::default();
    let (w, h) = (16, 16);

    // Fall 1: echter Tracer-Fortschritt (8 Pässe), Faden für Faden.
    let (sdf, albedo) = halle();
    let sc = PtScene {
        sdf: &sdf,
        albedo: &albedo,
        ior: &[],
        cfg: tracer_cfg(),
    };
    let cam = kamera();
    let mut acc = PtAccum::new(w, h);
    for _ in 0..8 {
        acc.pass(&sc, &cam);
    }
    assert_eq!(acc.n, 8);
    let cpu = reconstruct(&acc.rgb, &guides(&sc, &cam, w, h, 8), w, h, 8, &cfg);
    let gpu = be.render(&sc, &cam, &acc, &cfg).expect("rr-Readback");
    assert_eq!(gpu.len(), cpu.len());
    verglich(&gpu, &cpu, "Halle");

    // Das Tor darf keine leere Hülle sein: der Spiegel muss das Bild
    // geändert haben (mindestens ein Zehntel der Werte bewegt).
    let mut bewegt = 0;
    for (g, r) in gpu.iter().zip(acc.rgb.iter()) {
        if (g - r).abs() > 5e-3 {
            bewegt += 1;
        }
    }
    assert!(
        bewegt * 10 >= gpu.len(),
        "Rekonstruktion ohne Wirkung: {bewegt}/{} Werte",
        gpu.len()
    );

    // Fall 2: künstliche Zwei-Flächen-Szene mit harter Albedo- und
    // Normalkante — prüft die Gewichts-Zweige gegen den Kern.
    let sdf2 = SdfScene::from_prims(vec![
        SdfPrim::plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3]),
        SdfPrim::sphere([0.0, 0.4, -2.4], 0.5, [0.0; 3]),
    ]);
    let albedo2 = vec![[0.7, 0.7, 0.75], [0.1, 0.9, 0.2]];
    let sc2 = PtScene {
        sdf: &sdf2,
        albedo: &albedo2,
        ior: &[],
        cfg: tracer_cfg(),
    };
    let cam2 = PtCam::look_at([0.0, 1.0, 2.2], [0.0, 0.4, 0.0], [0.0, 1.0, 0.0], 16.0, 1.2);
    let mut acc2 = PtAccum::new(w, h);
    for _ in 0..4 {
        acc2.pass(&sc2, &cam2);
    }
    let cpu2 = reconstruct(&acc2.rgb, &guides(&sc2, &cam2, w, h, 4), w, h, 4, &cfg);
    let gpu2 = be.render(&sc2, &cam2, &acc2, &cfg).expect("rr-Readback 2");
    verglich(&gpu2, &cpu2, "Zwei-Flächen");
}

/// Zug-für-Zug-Vergleich mit Muster-Ausgabe (Pixelzahl und Beispiele)
/// — das Muster entscheidet, ob eine Divergenz in der Führung oder
/// in der Filterung sitzt.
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
