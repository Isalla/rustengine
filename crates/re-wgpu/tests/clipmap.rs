//! Beweis für M6 Box 3 (globaler Clipmap + Oberflächen-Puffer): die
//! Weltfeld-Komposition und der Sammelzug aus `re_render::clipmap`
//! laufen durch den WGSL-Spiegel `clipmap.wgsl` (getrieben von
//! `re_wgpu::ClipGpu`) — Zug für Zug. Tor 1: das kompostierte Feld
//! (Distanz + Quellen-Id) über zwei Würfel-Quellen; die Distanz folgt
//! der genähten Mesh-DF-Suche und darf nur um Rechenpfad-Ulps weichen,
//! die Quellen-Id muss in jedem Texturel treffen. Tor 2: der
//! Sammelzug über denselben Sonden — die Richtungsvektoren liefert der
//! CPU-Kern als Datum, der Shader marschiert nur, also muss die
//! Radiance tap für tap sitzen. Läuft headless auf dem Pi und in der
//! CI (Software-Adapter llvmpipe).

use re_render::clipmap::{
    bake_cache, cache_probes, quantize_anchor, CacheCfg, ClipCfg, ClipSource, Clipmap, NO_SRC,
};
use re_render::meshdf::{BakeCfg, MeshDF, Tri, V3};
use re_wgpu::ClipGpu;

/// Toleranz wie in den übrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Quader als Dreieckssuppe (12 Dreiecke) um `c`, halbe Kante `h`.
fn wuerfel(c: V3, h: f32, emis: V3) -> Vec<Tri> {
    let mut t = Vec::new();
    let sgn = |i: usize| if i & 1 == 0 { -h } else { h };
    for axis in 0..3 {
        for s in 0..2 {
            let mut a = c;
            a[axis] += sgn(s);
            let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
            let pt = |su: usize, sw: usize| {
                let mut p = a;
                p[u] += sgn(su);
                p[w] += sgn(sw);
                p
            };
            let (p00, p10, p11, p01) = (pt(0, 0), pt(1, 0), pt(1, 1), pt(0, 1));
            t.push(Tri::new(p00, p10, p11, emis));
            t.push(Tri::new(p00, p11, p01, emis));
        }
    }
    t
}

#[test]
fn clipmap_feld_und_sammelzug_laufen_tap_fuer_tap() {
    let be = match ClipGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    // Zwei Quellen, einander zugewandt: von einer Würfelwand aus sehen
    // flache Richtungen die Nachbarwand — der Sammelzug sammelt dann
    // echte Emission und nicht nur Himmel. Die Asymmetrie in y/z hält
    // die beiden Distanzfelder fern von ulp-knappen Gleichständen.
    let df_a = MeshDF::bake(
        &wuerfel([0.0, 0.0, 0.0], 1.0, [1.0, 0.5, 0.25]),
        BakeCfg::default(),
    );
    let df_b = MeshDF::bake(
        &wuerfel([0.0, 0.0, 0.0], 0.5, [0.2, 0.9, 0.4]),
        BakeCfg::default(),
    );
    let at_b = [2.7f32, 0.3, 0.15];
    let cfg = ClipCfg {
        levels: 2,
        res: 16,
        voxel0: 1.0,
    };
    let anchor = quantize_anchor([0.0, 0.0, 0.0], cfg.voxel0);
    let srcs = [
        ClipSource {
            df: &df_a,
            at: [0.0, 0.0, 0.0],
            emis: [1.0, 0.5, 0.25],
        },
        ClipSource {
            df: &df_b,
            at: at_b,
            emis: [0.2, 0.9, 0.4],
        },
    ];

    // ── Tor 1: kompostiertes Weltfeld beider Level ──
    let cm = Clipmap::compose(anchor, cfg, &srcs);
    let (gpu_dist, gpu_ids) = be
        .compose(anchor, cfg, &[(&df_a, [0.0, 0.0, 0.0]), (&df_b, at_b)])
        .expect("Compose-Readback");
    let per = cfg.res as usize * cfg.res as usize * cfg.res as usize;
    assert_eq!(gpu_dist.len(), per * cfg.levels as usize);
    let mut kontakt = 0usize;
    for l in 0..cfg.levels as usize {
        for i in 0..per {
            let c = i + l * per;
            assert!(
                within(gpu_dist[c], cm.dist[l][i]),
                "Level {l} Texturel {i}: gpu {} cpu {}",
                gpu_dist[c],
                cm.dist[l][i]
            );
            assert_eq!(
                gpu_ids[c], cm.ids[l][i],
                "Level {l} Texturel {i}: Quellen-Id gpu {} cpu {}",
                gpu_ids[c], cm.ids[l][i]
            );
            if l == 0 && cm.dist[l][i] <= cfg.voxel0 && cm.ids[l][i] != NO_SRC {
                kontakt += 1;
            }
        }
    }
    assert!(kontakt > 10, "kein Hautgürtel im Feld: {kontakt}");

    // ── Tor 2: Sammelzug über dieselben Sonden ──
    let ccfg = CacheCfg {
        k_dirs: 8,
        probe_cap: 1024,
        gather_max: 2.0,
    };
    let mut probes = cache_probes(&cm, &ccfg);
    assert!(!probes.is_empty(), "Würfel müssen Sonden liefern");
    let sky = [0.05f32, 0.1, 0.2];
    bake_cache(&cm, &srcs, &ccfg, sky, &mut probes);
    let gpu_rad = be
        .gather(
            &cm,
            &[[1.0, 0.5, 0.25], [0.2, 0.9, 0.4]],
            &ccfg,
            sky,
            &probes,
        )
        .expect("Gather-Readback");
    assert_eq!(gpu_rad.len(), probes.len());
    for (i, (g, p)) in gpu_rad.iter().zip(&probes).enumerate() {
        for (k, (&gv, &cv)) in g.iter().zip(&p.rad).enumerate() {
            assert!(
                within(gv, cv),
                "Sonde {i} @ {:?} Kanal {k}: gpu {gv} cpu {cv}",
                p.pos
            );
        }
    }
    // Die Sonden dürfen nicht bloß Himmel sehen (dann wäre das Tor
    // eine leere Hülle): mindestens eine muss Emission einsammeln.
    assert!(
        probes.iter().any(|p| p.rad[0] > sky[0] + 1e-3),
        "kein Trefferlicht in der Radiance"
    );
    // Und das grobe Level muss echte Fernfelder führen: Texturel weit
    // draußen messen große Distanzen (kein Quellenrand mehr, aber die
    // Untergrenzen wandern mit).
    assert!(
        cm.dist[1].iter().any(|&d| d > 10.0),
        "Fernfeld ohne große Distanzen"
    );
}
