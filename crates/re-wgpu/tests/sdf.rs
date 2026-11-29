//! Beweis für M6 Box 2 (Lumen-artiger Software-Raytrace-Pfad): der
//! WGSL-Compute-Spiegel `sdf.wgsl` (getrieben von `re_wgpu::SdfGpu`)
//! liefert dieselben Strahltreffer und dieselbe GI-Sammlung wie der
//! CPU-Kern `re_render::sdf` — Tap für Tap. Tor 1: ein Strahlfächer über
//! allen vier Primitivarten (harte Treffer, Verdeckung, Normalen);
//! Tor 2: der GI-Sammel-Lauf über dem Boden mit Verdecker (Schattenwurf
//! und Ambient-Mittel); Tor 3: von Hand bestimmte Direkttreffer. Läuft
//! headless auf dem Pi und in der CI (Software-Adapter llvmpipe).

use re_render::sdf::{
    gather, trace, GatherCfg, GatherPoint, Hit, SdfPrim, SdfRay, SdfScene, TraceCfg,
};
use re_wgpu::SdfGpu;

/// Toleranz: FMA-Kontraktion und cos/sin-Ulps auf der GPU kosten
/// Rechenpfad-Ulps; bei Suchspuren skaliert das mit der Laufweite.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Suchkonditionen fürs Tor: grob genug, dass ein ULP auf dem Gleitpfad
/// keine Trefferentscheidung umwirft.
fn tcfg() -> TraceCfg {
    TraceCfg {
        eps_hit: 2.0e-4,
        eps_step: 1.0e-4,
        tmax: 60.0,
        max_steps: 128,
    }
}

/// Bodenhalle: Boden und strahlende Decke als Ebenen, Kugel-Verdecker,
/// Quader-Pfeiler, Kapsel-Strebe — alle vier Primitivarten im Bild.
fn halle() -> SdfScene {
    let black = [0.0; 3];
    SdfScene::from_prims(vec![
        SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], black),
        SdfPrim::plane([0.0, 6.0, 0.0], [0.0, -1.0, 0.0], [1.0, 1.0, 1.0]),
        SdfPrim::sphere([0.0, 2.2, 0.0], 1.6, black),
        SdfPrim::axis_box([6.0, 1.0, -3.0], [0.5, 1.0, 0.5], black),
        SdfPrim::capsule([-6.0, 0.0, -2.0], [-6.0, 3.0, -2.0], 0.9, [0.2, 0.0, 0.0]),
    ])
}

/// Handstrecke: sechs Strahlziele, deren Treffer von Hand feststeht
/// (Kugel, Quader, Kapsel, Decke, Boden, ein sicherer Fehlschuss).
fn handstrahlen() -> Vec<SdfRay> {
    let n = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    };
    vec![
        SdfRay {
            ro: [0.0, 2.2, -9.0],
            rd: [0.0, 0.0, 1.0],
            tmin: 0.0,
        },
        SdfRay {
            ro: [6.0, 1.0, -6.0],
            rd: [0.0, 0.0, 1.0],
            tmin: 0.0,
        },
        SdfRay {
            ro: [-6.0, 1.5, -9.0],
            rd: [0.0, 0.0, 1.0],
            tmin: 0.0,
        },
        SdfRay {
            ro: [2.0, 1.0, -2.0],
            rd: [0.0, 1.0, 0.0],
            tmin: 0.0,
        },
        SdfRay {
            ro: [3.0, 5.0, 3.0],
            rd: [0.0, -1.0, 0.0],
            tmin: 0.0,
        },
        SdfRay {
            ro: [2.5, 3.0, -9.0],
            rd: n([0.0, 0.03, 1.0]),
            tmin: 0.0,
        },
    ]
}

/// Strahlfächer: 96 Richtungen quer durch die Halle, von einer
/// Ursprungsfront auf ein Zielband hinter der Kugel — lange Spuren,
/// alle Primitivarten am Weg.
fn faecher() -> Vec<SdfRay> {
    let n = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let mut out = Vec::new();
    for i in 0..12u32 {
        for j in 0..8u32 {
            let x = (i as f32 - 5.5) * 1.6;
            let y = 0.5 + j as f32 * 0.7;
            let tx = (j as f32 - 3.5) * 1.3;
            let ty = 1.2 + (i % 4) as f32 * 0.9;
            out.push(SdfRay {
                ro: [x, y, -10.0],
                rd: n([tx - x, ty - y, 12.0]),
                tmin: 0.0,
            });
        }
    }
    out
}

fn treffer(name: &str, i: usize, cpu: &Option<Hit>, gpu: &Option<Hit>) {
    match (cpu, gpu) {
        (None, None) => {}
        (Some(a), Some(b)) => {
            assert_eq!(a.prim, b.prim, "{name}: Strahl {i} Primitiv");
            let paar = [
                (a.t, b.t),
                (a.pos[0], b.pos[0]),
                (a.pos[1], b.pos[1]),
                (a.pos[2], b.pos[2]),
                (a.n[0], b.n[0]),
                (a.n[1], b.n[1]),
                (a.n[2], b.n[2]),
                (a.emis[0], b.emis[0]),
                (a.emis[1], b.emis[1]),
                (a.emis[2], b.emis[2]),
            ];
            for (k, (x, y)) in paar.iter().enumerate() {
                assert!(
                    within(*x, *y),
                    "{name}: Strahl {i} Wert {k}: cpu {cpu:?} gpu {gpu:?}"
                );
            }
        }
        _ => panic!("{name}: Strahl {i}: cpu {cpu:?} gpu {gpu:?}"),
    }
}

#[test]
fn sdf_gpu_spiegelt_den_cpu_kern_tap_fuer_tap() {
    let gpu = match SdfGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("kein Adapter ({e}) — Test übersprungen");
            return;
        }
    };
    let scene = halle();
    let cfg = tcfg();

    // Tor 1: Handstrecken — jede Trefferentscheidung einzeln bewiesen.
    let rays = handstrahlen();
    let cpu: Vec<Option<Hit>> = rays.iter().map(|r| trace(&scene, r, &cfg)).collect();
    let gpu_hits = gpu.trace(&scene, &rays, &cfg).expect("sdf-hand");
    assert_eq!(cpu[0].as_ref().unwrap().prim, 2, "Kugel erwartet");
    assert_eq!(cpu[1].as_ref().unwrap().prim, 3, "Quader erwartet");
    assert_eq!(cpu[2].as_ref().unwrap().prim, 4, "Kapsel erwartet");
    assert_eq!(cpu[3].as_ref().unwrap().prim, 1, "Decke erwartet");
    assert_eq!(cpu[4].as_ref().unwrap().prim, 0, "Boden erwartet");
    assert!(cpu[5].is_none(), "Fehlschuss erwartet");
    for (i, (a, b)) in cpu.iter().zip(gpu_hits.iter()).enumerate() {
        treffer("hand", i, a, b);
    }

    // Tor 2: Fächer — 96 Spuren über alle Primitivarten, Tap für Tap.
    let rays = faecher();
    let cpu: Vec<Option<Hit>> = rays.iter().map(|r| trace(&scene, r, &cfg)).collect();
    let gpu_hits = gpu.trace(&scene, &rays, &cfg).expect("sdf-faecher");
    let decken = cpu
        .iter()
        .filter(|h| matches!(**h, Some(h) if h.prim == 1))
        .count();
    let kugeln = cpu
        .iter()
        .filter(|h| matches!(**h, Some(h) if h.prim == 2))
        .count();
    let pfeiler = cpu
        .iter()
        .filter(|h| matches!(**h, Some(h) if h.prim == 3))
        .count();
    let streben = cpu
        .iter()
        .filter(|h| matches!(**h, Some(h) if h.prim == 4))
        .count();
    let treffen = cpu.iter().filter(|h| h.is_some()).count();
    let arten =
        usize::from(treffen > kugeln + decken) + usize::from(kugeln > 0) + usize::from(decken > 0);
    assert!(
        treffen >= 30 && kugeln >= 3 && decken >= 3 && arten >= 3,
        "Fächer zu einseitig: {treffen} Treffer, {decken} Decke, {kugeln} Kugel, {pfeiler} Pfeiler, {streben} Strebe"
    );
    for (i, (a, b)) in cpu.iter().zip(gpu_hits.iter()).enumerate() {
        treffer("fächer", i, a, b);
    }

    // Tor 3: GI-Sammlung — 32 Bodenpunkte unter Kugel und freier Decke.
    let gcfg = GatherCfg {
        trace: cfg,
        n_dirs: 32,
        ambient: [0.05, 0.1, 0.15],
    };
    let mut pts = Vec::new();
    for ix in 0..8u32 {
        for iz in 0..4u32 {
            pts.push(GatherPoint {
                pos: [(ix as f32 - 3.5) * 2.0, 0.05, (iz as f32 - 1.5) * 3.0],
                n: [0.0, 1.0, 0.0],
                self_prim: 0,
            });
        }
    }
    let cpu_gi = gather(&scene, &gcfg, &pts);
    let gpu_gi = gpu.gather(&scene, &pts, &gcfg).expect("sdf-gi");
    assert_eq!(cpu_gi.len(), gpu_gi.len());
    for (i, (a, b)) in cpu_gi.iter().zip(gpu_gi.iter()).enumerate() {
        for k in 0..3 {
            assert!(
                within(a[k], b[k]),
                "gi: Punkt {i} Kanal {k}: cpu {a:?} gpu {b:?}"
            );
        }
    }
    // Sinnprobe: unter der Kugel (Punkt 8·? — Mitte x=0,z=0? Raster hat
    // kein exaktes 0) muss es dunkler sein als frei an der Hallenwand.
    let mitte = &cpu_gi[3 * 4 + 1]; // ix 3, iz 1: (-1.0, 0.05, -1.5)
    let frei = &cpu_gi[7 * 4]; // ix 7, iz 0: (7.0, 0.05, -4.5)
    assert!(
        mitte[0] < frei[0],
        "Schattierung fehlt: mitte {mitte:?} frei {frei:?}"
    );
    assert!(frei[0] > 0.1, "freie Stelle zu dunkel: {frei:?}");
}
