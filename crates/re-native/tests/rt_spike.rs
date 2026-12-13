//! Phase-0-Spike: Dreiecksszene → BLAS/TLAS → Ray-Query-Compute →
//! RGBA-Bild mit CPU-Readback. Abnahme (Arbeitsauftrag M6): das Bild
//! zeigt die korrekte Reflexion des Würfel-Ziels auf dem Spiegelparkett.
//!
//! Läuft nur mit Feature `rt` und nur, wenn ein RT-fähiger Adapter da
//! ist — sonst `skip` mit Begründung, nie Fälschung.

#![cfg(feature = "rt")]

use re_native::rt::{Camera, Probe, RtCtx, RtTri};

/// Spiegelparkett (dunkel = Spiegel) in y = 0, 40×40 Einheiten.
fn floor_quads() -> Vec<RtTri> {
    let dark = [0.0f32; 3];
    let t = |a: [f32; 3], b: [f32; 3], c: [f32; 3]| RtTri {
        a,
        b,
        c,
        emis: dark,
    };
    let e = 20.0f32;
    vec![
        // Normalen +y (von oben gegen den Uhrzeigersinn).
        t([-e, 0.0, e], [e, 0.0, e], [e, 0.0, -e]),
        t([-e, 0.0, e], [e, 0.0, -e], [-e, 0.0, -e]),
    ]
}

/// Rot leuchtender Würfel, Mitte (0, 1.5, −4), Kantenlänge 1.
fn red_cube() -> Vec<RtTri> {
    let red = [1.0f32, 0.12, 0.12];
    let (x0, x1) = (-0.5f32, 0.5f32);
    let (y0, y1) = (1.0f32, 2.0f32);
    let (z0, z1) = (-4.5f32, -3.5f32);
    let v = |x: f32, y: f32, z: f32| [x, y, z];
    let mut tris = Vec::new();
    // Acht Ecken als Index-Namen.
    let c = [
        v(x0, y0, z0),
        v(x1, y0, z0),
        v(x1, y1, z0),
        v(x0, y1, z0),
        v(x0, y0, z1),
        v(x1, y0, z1),
        v(x1, y1, z1),
        v(x0, y1, z1),
    ];
    // Gegen den Uhrzeigersinn von außen.
    for face in [
        [4, 5, 6, 7], // hinten (z1)
        [0, 1, 2, 3], // vorn (z0, kamera-seitig)
        [5, 1, 2, 6], // rechts
        [0, 4, 7, 3], // links
        [3, 7, 6, 2], // oben
        [0, 1, 5, 4], // unten
    ] {
        let (a, b, cc, d) = (c[face[0]], c[face[1]], c[face[2]], c[face[3]]);
        tris.push(RtTri {
            a,
            b,
            c: cc,
            emis: red,
        });
        tris.push(RtTri {
            a,
            b: cc,
            c: d,
            emis: red,
        });
    }
    tris
}

#[test]
fn phase0_spike_reflektierter_wuerfel() {
    if !re_native::rt::available() {
        eprintln!("SKIP rt_spike: kein RT-faehiger Adapter (kein VK_KHR_ray_query)");
        return;
    }
    let ctx = match RtCtx::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("SKIP rt_spike: Kontext nicht erreichbar: {e}");
            return;
        }
    };

    let mut tris = floor_quads();
    tris.extend(red_cube());
    let scene = ctx.build_scene(&tris).expect("BLAS/TLAS-Bau");
    assert_eq!(scene.tri_count(), 14);

    // Kamera: (0, 1, 3), Blick leicht fallend gen −z.
    let cam = Camera {
        eye: [0.0, 1.0, 3.0],
        fwd: [0.0, -0.1188, -0.9929],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 0.9929, -0.1188],
        tan_h: 0.5,
        aspect: 96.0 / 64.0,
        mirror: 1.0,
    };
    let (w, h) = (96u32, 64u32);
    let img = scene.render(&ctx, &cam, w, h).expect("Render-Pass");
    assert_eq!(img.len(), (w * h * 4) as usize);
    let px = |x: usize, y: usize| {
        [
            img[4 * (y * w as usize + x)],
            img[4 * (y * w as usize + x) + 1],
            img[4 * (y * w as usize + x) + 2],
        ]
    };

    // Direkter Wuerfel: leuchtend rot im oberen Bildteil.
    let mut direct = 0;
    for y in 0..(h as usize / 2) {
        for x in 0..w as usize {
            let [r, g, b] = px(x, y);
            if r > 0.5 && g < 0.3 && b < 0.3 {
                direct += 1;
            }
        }
    }
    assert!(direct > 20, "Wuerfel direkt nicht gesehen ({direct} Pixel)");

    // Reflexion: rotes Bild auf dem Parkett im unteren Bildteil.
    let mut refl = 0;
    for y in (h as usize / 2)..h as usize {
        for x in 0..w as usize {
            let [r, g, b] = px(x, y);
            if r > 0.5 && g < 0.3 && b < 0.3 {
                refl += 1;
            }
        }
    }
    assert!(refl > 15, "Reflexion des Wuerfels fehlt ({refl} Pixel)");

    // Himmel oben aussen: blaesslich, nicht rot.
    let [r, g, b] = px(4, 2);
    assert!(
        b > r,
        "Himmel oben links sollte blau sein, war [{r},{g},{b}]"
    );
}

#[test]
fn phase0_spike_sonden_strahlen() {
    if !re_native::rt::available() {
        eprintln!("SKIP rt_spike: kein RT-faehiger Adapter");
        return;
    }
    let ctx = match RtCtx::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("SKIP rt_spike: Kontext nicht erreichbar: {e}");
            return;
        }
    };
    let mut tris = floor_quads();
    tris.extend(red_cube());
    let scene = ctx.build_scene(&tris).expect("BLAS/TLAS-Bau");

    let probes = [
        // Senkrecht nach unten auf das Parkett: t = 5, Vorderseite.
        Probe {
            origin: [0.0, 5.0, 0.0],
            dir: [0.0, -1.0, 0.0],
        },
        // Senkrecht nach oben ins Leere.
        Probe {
            origin: [0.0, 5.0, 0.0],
            dir: [0.0, 1.0, 0.0],
        },
        // Waagerecht gegen die Wuerfelstirn (z0 = -3.5): t = 6.5.
        Probe {
            origin: [0.0, 1.5, 3.0],
            dir: [0.0, 0.0, -1.0],
        },
    ];
    let hits = scene
        .cast_probes(&ctx, &probes, 0.001, 100.0)
        .expect("Cast-Pass");

    let h0 = &hits[0];
    assert!(
        (h0.t - 5.0).abs() < 2e-3,
        "Boden-Treffer t={}, erwartet 5",
        h0.t
    );
    assert!(h0.front, "Boden-Treffer sollte Vorderseite sein");
    assert!((h0.point[0]).abs() < 1e-4 && (h0.point[1]).abs() < 1e-3 && (h0.point[2]).abs() < 1e-4);
    assert!(
        hits[1].t < 0.0,
        "Himmels-Strahl sollte nicht treffen, t={}",
        hits[1].t
    );
    let h2 = &hits[2];
    assert!(
        (h2.t - 6.5).abs() < 2e-3,
        "Wuerfel-Treffer t={}, erwartet 6.5",
        h2.t
    );
    assert!(h2.front, "Wuerfel-Stirn sollte Vorderseite sein");
    assert!(
        h2.prim >= 2,
        "Wuerfel-Treffer darf nicht auf ein Boden-Dreieck zeigen (prim={})",
        h2.prim
    );
}

#[test]
fn phasengroessen_unmoeglicher_formate() {
    // Sicherheitsphase 2026-12-13 (BUG-014): `render` maß den
    // Ziel-Puffer in u32 — 65536·65536 wrappte auf 0 bzw. winzige
    // Größen, der Dispatch schrieb dann über die Geräte-Allokation
    // hinaus. Jetzt: usize-Rechnung plus Kappe, Nullformat ist Ruhe.
    if !re_native::rt::available() {
        eprintln!("SKIP rt_spike: kein RT-faehiger Adapter");
        return;
    }
    let ctx = match RtCtx::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("SKIP rt_spike: Kontext nicht erreichbar: {e}");
            return;
        }
    };
    let mut tris = floor_quads();
    tris.extend(red_cube());
    let scene = ctx.build_scene(&tris).expect("BLAS/TLAS-Bau");
    let cam = Camera {
        eye: [0.0, 1.0, 3.0],
        fwd: [0.0, 0.0, -1.0],
        right: [1.0, 0.0, 0.0],
        up: [0.0, 1.0, 0.0],
        tan_h: 0.5,
        aspect: 1.0,
        mirror: 1.0,
    };
    // Null-Kante: Ruhe ohne Vulkan-Allokation.
    assert!(scene
        .render(&ctx, &cam, 0, 64)
        .expect("Nullformat")
        .is_empty());
    // Riesenformat: klare Absage VOR jeder Geräte-Allokation.
    let e = scene.render(&ctx, &cam, 65536, 65536).unwrap_err();
    assert!(e.to_string().contains("zu groß"), "{e}");
}
