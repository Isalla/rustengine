//! Phase-1-Parität (Arbeitsauftrag M6): pro Sonden-Strahl vergleicht
//! dieses Tor den Hardware-Treffer (`VK_KHR_ray_query`) gegen den
//! CPU-Referenzkern `re_render::meshdf` — beide Seiten sehen exakt
//! dieselben Dreiecke (dasselbe Netz, keine Tessellierungs-Lüge).
//!
//! Toleranz: `1e-3 + 1e-5 * max(|a|,|b|)` — sie trägt die
//! Rekonstruktionsgrenze echter Vendor-Hardware (siehe BUG-004 am
//! Wolken-Tor: Tiefebene-Kancellation + FMA-Kontraktion).
//!
//! Opt-in wie alle Hardware-Tore: `RE_RTHW=1 cargo test -p re-native
//! --features rt --test rt_parity`. Ohne RT-Adapter oder ohne
//! Umgebungsvariable: *skip* mit Begründung, nie Fälschung.

#![cfg(feature = "rt")]

use re_native::rt::{Probe, RtCtx, RtTri};
use re_render::meshdf::{BakeCfg, MeshDF, Tri, V3};

/// Deterministischer Pseudo-Zufall (LCG) — beide Seiten, jeder Lauf.
struct Lcg(u32);
impl Lcg {
    fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.0
    }
    /// Gleichverteiltes f32 in [0, 1).
    fn f(&mut self) -> f32 {
        ((self.next_u32() >> 8) as f32) / ((1u32 << 24) as f32)
    }
    /// Gleichverteiltes f32 in [-1, 1).
    fn sf(&mut self) -> f32 {
        self.f() * 2.0 - 1.0
    }
}

fn norm(d: &mut V3) {
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    d[0] /= l;
    d[1] /= l;
    d[2] /= l;
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn tol(a: f32, b: f32) -> f32 {
    1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Szene: Bodenplatte + fünf Streu-Würfel, alle Emissionen gleich —
/// Reihenfolge der Dreiecke ist auf beiden Seiten identisch.
fn scene(rng: &mut Lcg) -> (Vec<RtTri>, Vec<Tri>) {
    let mut rt = Vec::new();
    let mut cpu = Vec::new();
    let mut push = |a: V3, b: V3, c: V3, e: V3| {
        rt.push(RtTri { a, b, c, emis: e });
        cpu.push(Tri::new(a, b, c, e));
    };
    // Bodenplatte y = 0, 20×20, Normalen +y.
    let (a, b, c, d) = (
        [-10.0, 0.0, 10.0],
        [10.0, 0.0, 10.0],
        [10.0, 0.0, -10.0],
        [-10.0, 0.0, -10.0],
    );
    push(a, b, c, [0.2, 0.2, 0.22]);
    push(a, c, d, [0.2, 0.2, 0.22]);
    // Fünf achsparallele Würfel fester Größe an pseudo-zufälligen Orten.
    let e = [0.7, 0.4, 0.15];
    for _ in 0..5 {
        let cx = rng.sf() * 6.0;
        let cz = rng.sf() * 6.0;
        let h = 0.4 + rng.f() * 1.2;
        let s = 0.3 + rng.f() * 0.5;
        let (x0, x1) = (cx - s, cx + s);
        let (z0, z1) = (cz - s, cz + s);
        let (y0, y1) = (0.0, h);
        let v = [
            [x0, y0, z0],
            [x1, y0, z0],
            [x1, y1, z0],
            [x0, y1, z0],
            [x0, y0, z1],
            [x1, y0, z1],
            [x1, y1, z1],
            [x0, y1, z1],
        ];
        // Jede Seite gegen den Uhrzeigersinn von außen.
        for face in [
            [4u8, 5, 6, 7],
            [0, 1, 2, 3],
            [5, 1, 2, 6],
            [0, 4, 7, 3],
            [3, 7, 6, 2],
            [0, 1, 5, 4],
        ] {
            let (p, q, r, u) = (
                v[face[0] as usize],
                v[face[1] as usize],
                v[face[2] as usize],
                v[face[3] as usize],
            );
            push(p, q, r, e);
            push(p, r, u, e);
        }
    }
    (rt, cpu)
}

#[test]
fn rt_parity_strahl_fuer_strahl_gegen_meshdf() {
    if std::env::var_os("RE_RTHW").is_none() {
        eprintln!("SKIP rt_parity: opt-in-Schalter fehlt (RE_RTHW=1 setzen)");
        return;
    }
    if !re_native::rt::available() {
        eprintln!("SKIP rt_parity: kein RT-faehiger Adapter");
        return;
    }
    let ctx = match RtCtx::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("SKIP rt_parity: Kontext nicht erreichbar: {e}");
            return;
        }
    };

    let mut rng = Lcg(0xC0FFEE11);
    let (rt_tris, cpu_tris) = scene(&mut rng);
    assert_eq!(rt_tris.len(), 62);
    let scene = ctx.build_scene(&rt_tris).expect("BLAS/TLAS-Bau");
    let mesh = MeshDF::bake(&cpu_tris, BakeCfg::default());

    // 512 Sonden von einer Hülle um die Szene, leicht verrauschte
    // Blickrichtung, normiert auf der CPU — beide Seiten denselben Strahl.
    let n = 512usize;
    let mut probes = Vec::with_capacity(n);
    for _ in 0..n {
        let mut o = [rng.sf() * 14.0, 0.3 + rng.f() * 9.0, rng.sf() * 14.0];
        let mut d = [
            -o[0] + rng.sf() * 3.0,
            -o[1] * 0.6 + rng.sf() * 2.0 - 0.5,
            -o[2] + rng.sf() * 3.0,
        ];
        norm(&mut d);
        // Ursprung entlang d ein Stück zurück: nie in Geometrie starten.
        o = [o[0] - d[0] * 2.0, o[1] - d[1] * 2.0, o[2] - d[2] * 2.0];
        probes.push(Probe { origin: o, dir: d });
    }
    let hits = scene
        .cast_probes(&ctx, &probes, 1e-3, 500.0)
        .expect("Cast-Pass");

    let (mut hits_n, mut miss_n) = (0usize, 0usize);
    for (i, p) in probes.iter().enumerate() {
        let cpu = mesh.ray_hit(p.origin, p.dir, 1e-3, 500.0);
        let rt = &hits[i];
        match cpu {
            None => {
                miss_n += 1;
                assert!(rt.t < 0.0, "Sonde {i}: CPU kein Treffer, RT t={}", rt.t);
            }
            Some(h) => {
                hits_n += 1;
                assert!(rt.t >= 0.0, "Sonde {i}: CPU t={}, RT kein Treffer", h.t);
                let e = tol(h.t, rt.t);
                assert!(
                    (h.t - rt.t).abs() <= e,
                    "Sonde {i}: t CPU {} vs RT {} (Toleranz {e:.4})",
                    h.t,
                    rt.t
                );
                assert_eq!(
                    rt.prim, h.tri,
                    "Sonde {i}: Dreiecks-Index CPU {} vs RT {}",
                    h.tri, rt.prim
                );
                for k in 0..3 {
                    let e = tol(h.pos[k], rt.point[k]);
                    assert!(
                        (h.pos[k] - rt.point[k]).abs() <= e,
                        "Sonde {i}: Einschuss-Koordinate {k}: CPU {:?} vs RT {:?}",
                        h.pos,
                        rt.point
                    );
                }
                // Flächenlage: aus der URSPRÜNGLICHEN geometrischen
                // Normalen der Trefferfläche (die CPU-`n` ist schon zur
                // Einschussseite gedreht und trägt die Vorder/Rücken-
                // Information nicht mehr): der Strahl trifft die Vorder-
                //seite genau dann, wenn er gegen die Normale läuft.
                let t = &cpu_tris[h.tri as usize];
                let g = {
                    let u = [t.b[0] - t.a[0], t.b[1] - t.a[1], t.b[2] - t.a[2]];
                    let w = [t.c[0] - t.a[0], t.c[1] - t.a[1], t.c[2] - t.a[2]];
                    [
                        u[1] * w[2] - u[2] * w[1],
                        u[2] * w[0] - u[0] * w[2],
                        u[0] * w[1] - u[1] * w[0],
                    ]
                };
                let expects_front = dot(g, p.dir) < 0.0;
                assert_eq!(
                    rt.front, expects_front,
                    "Sonde {i}: Flächenlage stimmt nicht (g={:?}, d={:?})",
                    g, p.dir
                );
            }
        }
    }
    // Kein Vakat-Tor: beide Klassen müssen vertreten sein.
    assert!(hits_n > 100, "zu wenig Treffer für eine Aussage ({hits_n})");
    assert!(
        miss_n > 10,
        "zu wenig Nicht-Treffer für eine Aussage ({miss_n})"
    );
    eprintln!("rt_parity: {hits_n} Treffer / {miss_n} Nicht-Treffer — Paritaet halt");
}

#[test]
fn rt_parity_distanz_feld_kern_gegen_rt_naehrung() {
    // Der RT-Zweig liefert keine Distanz, nur Treffer — dieses Tor
    // prüft deshalb die Umrechnung: aus dem Treffer-`t` eines
    // Senkrechten-Paares muss die CPU-Distanz des Einschusspunktes
    // ~0 sein (Treffer sitzt auf dem Netz).
    if std::env::var_os("RE_RTHW").is_none() {
        eprintln!("SKIP rt_parity: opt-in-Schalter fehlt (RE_RTHW=1 setzen)");
        return;
    }
    if !re_native::rt::available() {
        eprintln!("SKIP rt_parity: kein RT-faehiger Adapter");
        return;
    }
    let ctx = match RtCtx::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("SKIP rt_parity: Kontext nicht erreichbar: {e}");
            return;
        }
    };
    let mut rng = Lcg(0xBADF00D);
    let (rt_tris, cpu_tris) = scene(&mut rng);
    let scene = ctx.build_scene(&rt_tris).expect("BLAS/TLAS-Bau");
    let mesh = MeshDF::bake(&cpu_tris, BakeCfg::default());

    let mut checked = 0;
    for _ in 0..64 {
        let o = [rng.sf() * 8.0, 6.0, rng.sf() * 8.0];
        let mut d = [rng.sf() * 0.4, -1.0, rng.sf() * 0.4];
        norm(&mut d);
        let probes = [Probe { origin: o, dir: d }];
        let hits = scene
            .cast_probes(&ctx, &probes, 1e-3, 500.0)
            .expect("Cast-Pass");
        if hits[0].t < 0.0 {
            continue;
        }
        // Der Einschusspunkt liegt auf dem Netz: CPU-Distanz ~0.
        let p = hits[0].point;
        let dmin = mesh
            .distance([p[0], p[1] + 1e-2, p[2]])
            .abs()
            .min(mesh.distance([p[0], p[1] - 1e-2, p[2]]).abs());
        // 1 cm über/unter der Fläche: Distanz nahe der Verschiebung.
        assert!(
            dmin <= 0.02,
            "RT-Einschuss {:?} liegt nicht auf dem Netz (CPU-Distanz {dmin})",
            hits[0].point
        );
        checked += 1;
    }
    assert!(checked > 20, "zu wenig prüfbare Treffer ({checked})");
}
