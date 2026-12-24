//! Beweis für M7 Box 1 (progressiver Path-Tracer): der WGSL-Spiegel
//! `pt.wgsl` (getrieben von `re_wgpu::PtGpu`) sammelt dieselbe
//! Strahlung wie der CPU-Kern `re_render::pt` — Zug für Zug. Geprüft
//! werden drei Serienlängen (1, 3, 10 Pässe) über einer Bodenhalle
//! mit Leuchtkuppel und zwei Diffus-Kugeln; die laufende Mittelung
//! dividiert dabei durch unterschiedliche Passzahlen, das prüft die
//! Mittelungsarithmetik mit. Szenen-Asserte halten das Tor ehrlich:
//! echtes Treffer- und Streulicht im Bild, kein leeres Feld. Die
//! Streutiefe ist per `PT_MD` wählbar (Standard 3) — die Härtung
//! marschierte mit 1, 2, 3, 4 und 6 durch. Läuft headless auf dem Pi
//! und in der CI (Software-Adapter llvmpipe).
//!
//! Historie: dieses Tor deckte BUG-007 auf (Naga/Mesa führte eine
//! ungebundene `loop` mit `break` in `cos_dir` so zusammen, dass der
//! erste Scheibenpunkt aus einem Voraus-Lesestatus des Stroms kam —
//! makroskopisch falsche Streurichtungen). Der Spiegel kappt die
//! Verwerfung nun beidseitig auf 64 Versuche.

use re_render::pt::{PtAccum, PtCam, PtCfg, PtScene};
use re_render::sdf::{SdfPrim, SdfScene, V3};
use re_wgpu::PtGpu;

/// Toleranz wie in den übrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps, über mehrere Streuschritte skaliert der Betrag.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Bodenhalle: grauer Boden, Leuchtkuppel oben, rote und blaue
/// Diffus-Kugel — direktes Licht, Streulicht und Schattenzug zugleich.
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

/// Tracer-Konditionen; Streutiefe per `PT_MD` (Standard 3) — der
/// Rest ist zwischen Kern und Spiegel geteilter Vertrag.
fn cfg() -> PtCfg {
    let md: u32 = std::env::var("PT_MD")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    PtCfg {
        max_depth: md,
        tmax: 40.0,
        max_steps: 64,
        ..Default::default()
    }
}

#[test]
fn pathtracer_sammelt_strahlung_zug_fuer_zug() {
    let be = match PtGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let (sdf, albedo) = halle();
    let sc = PtScene {
        sdf: &sdf,
        albedo: &albedo,
        ior: &[],
        cfg: cfg(),
    };
    let cam = kamera();
    let (w, h) = (16, 16);

    // Drei Serienlängen: die laufende Mittelung dividiert durch
    // unterschiedliche Passzahlen — alle Spiegelungen müssen sitzen.
    for passes in [1u32, 3, 10] {
        let mut acc = PtAccum::new(w, h);
        for _ in 0..passes {
            acc.pass(&sc, &cam);
        }
        let gpu = be.render(&sc, &cam, w, h, passes).expect("Pt-Readback");
        assert_eq!(gpu.len(), acc.rgb.len());
        // Abweichungen als Muster zeigen (Pixelzahl und Beispiele),
        // nicht nur den ersten Erstaufenthalt — das Muster entscheidet,
        // ob eine Divergenz im Zufallspfad oder in der Geometrie sitzt.
        let mut fails = Vec::new();
        for (i, (&g, &c)) in gpu.iter().zip(acc.rgb.iter()).enumerate() {
            if !within(g, c) {
                fails.push((i / 3, i % 3, g, c));
            }
        }
        if !fails.is_empty() {
            eprintln!(
                "passes={passes}: {} von {} Werten abweichend",
                fails.len(),
                gpu.len()
            );
            for (p, k, g, c) in fails.iter().take(12) {
                eprintln!("  Pixel {p} Kanal {k}: gpu {g} cpu {c}");
            }
        }
        assert!(fails.is_empty(), "Serienlauf {passes} Pässe: Abweichungen");
    }

    // Das Tor darf keine leere Hülle sein: mindestens ein Pixel muss
    // heller als der Himmel leuchten (Trefferlicht) …
    let sky = sc.cfg.sky[0];
    assert!(
        acc_lum_max(&sc, &cam, w, h) > sky + 0.5,
        "Bild ohne Trefferlicht"
    );
    // … und die Halle muss Streulicht sehen (mehr als nur den
    // DIREKT-Sky-Anteil im Mittel).
    let mut acc = PtAccum::new(w, h);
    for _ in 0..6 {
        acc.pass(&sc, &cam);
    }
    let mittel: f32 = acc.rgb.iter().step_by(3).sum::<f32>() / (w * h) as f32;
    assert!(mittel > sky * 0.5, "kein Streulicht gesammelt: {mittel}");
}

/// Hellster Kanalwert eines kurzen CPU-Laufs — nur die Szenen-Assert
/// braucht ihn, er prüft die Bildwirksamkeit, nicht den Spiegel.
fn acc_lum_max(sc: &PtScene, cam: &PtCam, w: u32, h: u32) -> f32 {
    let mut acc = PtAccum::new(w, h);
    for _ in 0..6 {
        acc.pass(sc, cam);
    }
    acc.rgb
        .iter()
        .copied()
        .fold(0.0f32, |a, b| if b > a { b } else { a })
}
