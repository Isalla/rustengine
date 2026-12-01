//! Beweis für M6 Box 2, Backen-Stufe (Mesh-DF): das zurückgelegte
//! konservative Feld aus `re_render::meshdf` läuft durch den
//! WGSL-Spiegel `meshdf.wgsl` (getrieben von `re_wgpu::MeshDfGpu`) —
//! Tap für Tap. Tor 1: die konservative Distanz über einem
//! Pseudozufallsschwarm (Erwartung: bis auf FMA-Ulps identisch, die
//! Untergrenzen dürfen nirgends die Wahrheit überschreiten). Tor 2:
//! der exakte Strahltreffer über einem Fächer — Trefferflag, t, Ort,
//! Normale, Dreiecksnummer; Fächerrichtungen sind achsenfern
//! gehalten, damit keine binären Kanten- oder Diagonalbündigkeit die
//! ulp-Reihenfolge beider Seiten gegeneinander kehrt. Tor 3: von Hand
//! bestimmte Einzeltreffer. Läuft headless auf dem Pi und in der CI
//! (Software-Adapter llvmpipe).

use re_render::meshdf::{BakeCfg, MeshDF, Tri, V3};
use re_wgpu::MeshDfGpu;

/// Toleranz wie in den übrigen Spiegeln: FMA-Kontraktion kostet
/// Rechenpfad-Ulps.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Deterministische Sonde: LCG-Kette, 2^24-skalierte Bits in die Box.
fn probe(i: u32, mn: V3, mx: V3) -> V3 {
    let mut x = i.wrapping_mul(2654435761).wrapping_add(1013904223) ^ 0x9e37_79b9;
    let mut out = [0.0f32; 3];
    for k in 0..3 {
        x = x.wrapping_mul(1664525).wrapping_add(1013904223);
        let u = ((x >> 8) as f32) * (1.0 / 16777216.0);
        out[k] = mn[k] + (mx[k] - mn[k]) * u;
    }
    out
}

/// Quader (12 Dreiecke) plus drei freistehende Dreiecke — Blätter mit
/// Scheibengröße 1, 2 und 4, damit jeder Pfadtyp mindestens einmal
/// vorkommt.
fn szene() -> Vec<Tri> {
    let h = 1.0f32;
    let f = |p: [i32; 3]| [p[0] as f32 * h, p[1] as f32 * h, p[2] as f32 * h];
    let tris = vec![
        // x = −1
        Tri::new(
            f([-1, -1, -1]),
            f([-1, -1, 1]),
            f([-1, 1, 1]),
            [0.2, 0.2, 0.2],
        ),
        Tri::new(
            f([-1, -1, -1]),
            f([-1, 1, 1]),
            f([-1, 1, -1]),
            [0.2, 0.2, 0.2],
        ),
        // x = +1
        Tri::new(
            f([1, -1, -1]),
            f([1, 1, 1]),
            f([1, -1, 1]),
            [1.0, 0.5, 0.25],
        ),
        Tri::new(
            f([1, -1, -1]),
            f([1, 1, -1]),
            f([1, 1, 1]),
            [1.0, 0.5, 0.25],
        ),
        // y = −1
        Tri::new(
            f([-1, -1, -1]),
            f([-1, -1, 1]),
            f([1, -1, 1]),
            [0.1, 0.1, 0.1],
        ),
        Tri::new(
            f([-1, -1, -1]),
            f([1, -1, 1]),
            f([1, -1, -1]),
            [0.1, 0.1, 0.1],
        ),
        // y = +1
        Tri::new(f([-1, 1, -1]), f([1, 1, 1]), f([-1, 1, 1]), [0.3, 0.3, 0.3]),
        Tri::new(f([-1, 1, -1]), f([1, 1, -1]), f([1, 1, 1]), [0.3, 0.3, 0.3]),
        // z = −1
        Tri::new(
            f([-1, -1, -1]),
            f([1, 1, -1]),
            f([-1, 1, -1]),
            [0.4, 0.4, 0.4],
        ),
        Tri::new(
            f([-1, -1, -1]),
            f([1, -1, -1]),
            f([1, 1, -1]),
            [0.4, 0.4, 0.4],
        ),
        // z = +1
        Tri::new(f([-1, -1, 1]), f([1, -1, 1]), f([1, 1, 1]), [0.5, 0.5, 0.5]),
        Tri::new(f([-1, -1, 1]), f([1, 1, 1]), f([-1, 1, 1]), [0.5, 0.5, 0.5]),
        // drei Freistehende weit draußen (isolierte Blätter)
        Tri::new(f([5, 0, 0]), f([6, 1, 0]), f([5, 1, 1]), [0.0, 1.0, 0.0]),
        Tri::new(
            f([-6, 2, -2]),
            f([-5, 3, -1]),
            f([-6, 4, -2]),
            [0.0, 0.0, 1.0],
        ),
        Tri::new(f([0, -5, 4]), f([1, -4, 4]), f([0, -4, 5]), [1.0, 1.0, 0.0]),
    ];
    tris
}

fn feld() -> MeshDF {
    MeshDF::bake(
        &szene(),
        BakeCfg {
            leaf_cap: 4,
            max_depth: 12,
        },
    )
}

#[test]
fn spiegel_distanz_und_strahl_laufen_tap_fuer_tap() {
    let be = match MeshDfGpu::new() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("übersprungen: keine GPU ({e})");
            return;
        }
    };
    let f = feld();

    // ── Tor 1: konservative Distanz über einem Punktschwarm ──
    let pts: Vec<V3> = (0..4096)
        .map(|i| probe(i, [-7.0, -7.0, -7.0], [7.0, 7.0, 7.0]))
        .collect();
    let cpu: Vec<f32> = pts.iter().map(|&p| f.distance(p)).collect();
    let gpu = be.distance(&f, &pts).expect("Distanz-Readback");
    assert_eq!(gpu.len(), cpu.len());
    for (i, (&g, &c)) in gpu.iter().zip(cpu.iter()).enumerate() {
        assert!(within(g, c), "Sonde {i} @ {:?}: gpu {g} cpu {c}", pts[i]);
    }
    // Der Schwarm muss die Struktur wirklich prüfen: ein guter Teil
    // der Proben liegt im Hautgürtel (Abstand < 1), wo Untergrenzen
    // scharf sind und Blätter getroffen werden — sonst wäre das Tor
    // eine leere Hülle aus Luftwürfen.
    let kontakt = cpu.iter().filter(|&&d| d < 1.0).count();
    assert!(kontakt > 50, "Schwarm bleibt fern von der Haut: {kontakt}");

    // ── Tor 2: exakter Strahltreffer im Fächer ──
    // Richtungen achsenfern (jede Komponente betragsmäßig ≥ 0.05 und
    // paarweise verschieden), damit keine Kanten- oder
    // Diagonalbündigkeit die ulp-knappe Reihenfolge beider Seiten
    // gegeneinander kehrt.
    let mut rays = Vec::new();
    let mut i = 0u32;
    while rays.len() < 512 && i < 100_000 {
        let o = probe(i, [-9.0, -9.0, -9.0], [9.0, 9.0, 9.0]);
        i += 1;
        let mut d = [o[0], o[1], o[2]];
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if l <= 4.0 {
            continue;
        }
        d = d.map(|c| -c / l);
        let a = [d[0].abs(), d[1].abs(), d[2].abs()];
        let ok = a[0] > 0.05
            && a[1] > 0.05
            && a[2] > 0.05
            && (a[0] - a[1]).abs() > 0.05
            && (a[1] - a[2]).abs() > 0.05
            && (a[0] - a[2]).abs() > 0.05;
        if ok {
            rays.push((o, d));
        }
    }
    assert_eq!(rays.len(), 512, "Fächer nicht gefüllt");
    let cpu_hits: Vec<_> = rays
        .iter()
        .map(|&(o, d)| f.ray_hit(o, d, 0.0, 40.0))
        .collect();
    let gpu_hits = be.ray_hits(&f, &rays, 0.0, 40.0).expect("Strahl-Readback");
    let treffer = cpu_hits.iter().filter(|h| h.is_some()).count();
    assert!(treffer > 350, "Fächer verfehlt fast alles: {treffer}");
    for (i, (g, c)) in gpu_hits.iter().zip(cpu_hits.iter()).enumerate() {
        match (g, c) {
            (None, None) => {}
            (Some(h), Some(k)) => {
                assert_eq!(h.tri, k.tri, "Strahl {i} Dreiecknummer");
                assert!(
                    within(h.t, k.t)
                        && within(h.pos[0], k.pos[0])
                        && within(h.pos[1], k.pos[1])
                        && within(h.pos[2], k.pos[2])
                        && within(h.n[0], k.n[0])
                        && within(h.n[1], k.n[1])
                        && within(h.n[2], k.n[2]),
                    "Strahl {i}: gpu {h:?} cpu {k:?}"
                );
            }
            (g, c) => panic!("Strahl {i}: Trefferflag gpu {g:?} cpu {c:?}"),
        }
    }

    // ── Tor 3: von Hand bestimmte Einzeltreffer ──
    let hand: Vec<(V3, V3)> = vec![
        ([10.0, 0.4, -0.2], [-1.0, 0.0, 0.0]),
        ([0.2, -9.0, 0.35], [0.0, 1.0, 0.0]),
        ([-8.0, -3.0, 6.0], [0.8, 0.35, -0.7]),
        ([7.0, 7.0, 7.0], [-0.55, -0.6, -0.58]),
    ];
    let cpu_hand: Vec<_> = hand
        .iter()
        .map(|&(o, d)| f.ray_hit(o, d, 0.0, 40.0))
        .collect();
    let gpu_hand = be.ray_hits(&f, &hand, 0.0, 40.0).expect("Hand-Readback");
    for (i, (g, c)) in gpu_hand.iter().zip(cpu_hand.iter()).enumerate() {
        match (g, c) {
            (Some(h), Some(k)) => {
                assert_eq!(h.tri, k.tri, "Hand {i} Dreiecknummer");
                assert!(within(h.t, k.t), "Hand {i}: gpu {} cpu {}", h.t, k.t);
            }
            (None, None) => {}
            (g, c) => panic!("Hand {i}: gpu {g:?} cpu {c:?}"),
        }
    }
    // Der erste Handstrahl muss die +x-Haut des Quaders treffen: von
    // x = 10 nach x = 1 sind es neun Einheiten, Emission [1, .5, .25].
    let h0 = cpu_hand[0].expect("Handstrahl 0 trifft die +x-Haut");
    assert!((h0.t - 9.0).abs() < 1e-4, "t {}", h0.t);
    assert_eq!(h0.emis, [1.0, 0.5, 0.25]);
    let g0 = gpu_hand[0].expect("Spiegel trifft dieselbe Haut");
    assert!((g0.t - 9.0).abs() < 1e-3, "Spiegel t {}", g0.t);
    assert_eq!(g0.emis, h0.emis);
}
