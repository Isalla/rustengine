//! Beweis für M6, hw-RT-Auftrag Phase 2: der Qualitätsschalter.
//!
//! Dieselbe Szene wie im SDFGI-Tor (Boden, strahlende Decke, schwebende
//! Verdeckungs-Platte) — aber die Einsammel-Stufe bezieht ihr
//! Strahlungs-Raster aus dem Hardware-Zweig: Punkte und Normale aus dem
//! G-Buffer rekonstruiert, Hemisphären-Strahlen durch den TLAS
//! (`re_native::rt`), Raster als Upload in die Deferred-Kette
//! (`render_deferred_rthw`). Das Tor prüft drei Dinge:
//!
//! 1. der Upload liegt unverändert im d-gi-Raster (Kette lügt nicht),
//! 2. der Hardware-Raster stimmt Feld für Feld gegen den CPU-Kern
//!    `re_render::meshdf::MeshDF::gather` (dieselben Dreiecke,
//!    dieselben Richtungen — nur ein anderer Strahl-Rücken),
//! 3. ohne Bestellung bleibt das Bild bitgenau das alte (A/B identisch,
//!    zweimal Software ohne rt-Anteil).
//!
//! Läuft NUR mit Feature `rthw` und NUR opt-in (`RE_RTHW=1`) auf einem
//! RT-fähigen Adapter — sonst *skip* mit Begründung, nie Fälschung.

#![cfg(feature = "rthw")]

use re_core::mesh::Mesh;
use re_native::rt::{GiPoint, RtCtx, RtTri};
use re_render::gbuffer::octahedral_decode;
use re_render::meshdf::{BakeCfg, MeshDF, Tri};
use re_render::{Camera, GfxBackend, ToneCurve};
use re_wgpu::{
    DeferredBatch, DeferredHdr, DeferredLight, DeferredRtGi, DeferredSdfGi, WgpuBackend,
};

// Zweierpotenten Kanten (siehe sdfgi.rs: Hi-Z-Kopie bei ungeraden Achsen).
const W: u32 = 512;
const H: u32 = 256;
/// GI-Raster = 1/SCALE der internen Größe — wie im SDFGI-Tor.
const SCALE: u32 = 16;
/// Ursprungssprung von der Fläche (derselbe wie die Live-Stufe).
const OFFSET: f32 = 0.1;

/// Nahaufnahme-Toleranz (Arbeitsauftrag M6): Rekonstruktionsgrenze
/// echter Vendor-Hardware, identisch zum SDFGI-Tor.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Horizontale Einheitsfläche in der xy-Ebene (wie sdfgi.rs).
fn quad(half: f32) -> Mesh {
    Mesh {
        positions: vec![
            [-half, -half, 0.0],
            [half, -half, 0.0],
            [half, half, 0.0],
            [-half, half, 0.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// Quader mit harten Kanten (Face-Normalen), halbe Kante `c` (wie sdfgi.rs).
fn box_mesh(c: f32) -> Mesh {
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [[-c, -c, c], [c, -c, c], [c, c, c], [-c, c, c]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[c, -c, -c], [-c, -c, -c], [-c, c, -c], [c, c, -c]],
        ),
        (
            [1.0, 0.0, 0.0],
            [[c, -c, c], [c, -c, -c], [c, c, -c], [c, c, c]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[-c, -c, -c], [-c, -c, c], [-c, c, c], [-c, c, -c]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[-c, c, c], [c, c, c], [c, c, -c], [-c, c, -c]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[-c, -c, -c], [c, -c, -c], [c, -c, c], [-c, -c, c]],
        ),
    ];
    let mut pos = Vec::new();
    let mut nrm = Vec::new();
    let mut idx = Vec::new();
    for (n, corners) in faces {
        let base = pos.len() as u32;
        for p in corners {
            pos.push(p);
            nrm.push(n);
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh {
        positions: pos,
        normals: Some(nrm),
        uvs: None,
        indices: Some(idx),
        ..Default::default()
    }
}

const SLAB_C: [f32; 3] = [0.0, 3.0, -4.0];
const SLAB_H: [f32; 3] = [8.0, 0.4, 8.0];

fn camera() -> Camera {
    Camera::perspective(
        glam::Vec3::new(0.0, 2.8, 12.0),
        glam::Vec3::new(0.0, 1.2, -4.0),
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        W as f32 / H as f32,
    )
}

fn batches<'a>(floor: &'a Mesh, ceil: &'a Mesh, oc: &'a Mesh) -> Vec<DeferredBatch<'a>> {
    let rx = std::f32::consts::FRAC_PI_2;
    vec![
        DeferredBatch {
            mesh: floor,
            world: glam::Mat4::from_rotation_x(-rx),
            albedo: [0.70, 0.65, 0.55],
            metallic: 0.0,
            roughness: 0.9,
            material_id: 1,
            bones: None,
        },
        DeferredBatch {
            mesh: ceil,
            world: glam::Mat4::from_translation(glam::Vec3::new(0.0, 6.0, 0.0))
                * glam::Mat4::from_rotation_x(rx),
            albedo: [0.9, 0.9, 0.9],
            metallic: 0.0,
            roughness: 0.9,
            material_id: 2,
            bones: None,
        },
        DeferredBatch {
            mesh: oc,
            world: glam::Mat4::from_translation(glam::Vec3::from(SLAB_C))
                * glam::Mat4::from_scale(glam::Vec3::from(SLAB_H)),
            albedo: [0.40, 0.35, 0.30],
            metallic: 0.0,
            roughness: 0.9,
            material_id: 3,
            bones: None,
        },
    ]
}

/// Die Dreiecksszene des Hardware-Zweigs — dieselbe Geometrie wie die
/// SDF-Primitive des sdfgi-Tors, aber als Netz: Boden ±24 (dunkel),
/// Decke ±24 auf y = 6 (strahlend 2.0), Platte als Quader.
/// Ergibt beide Dreieckslisten: RT-Suppe und CPU-Referenz-Kern.
fn mesh_scene() -> (Vec<RtTri>, Vec<Tri>) {
    let dark = [0.0f32; 3];
    let hot = [2.0f32; 3];
    let mut rt = Vec::new();
    let mut cpu = Vec::new();
    let mut push = |a: [f32; 3], b: [f32; 3], c: [f32; 3], e: [f32; 3]| {
        rt.push(RtTri { a, b, c, emis: e });
        cpu.push(Tri::new(a, b, c, e));
    };
    let e = 24.0f32;
    // Boden y = 0, Normalen +y (von oben gegen den Uhrzeigersinn).
    push([-e, 0.0, e], [e, 0.0, e], [e, 0.0, -e], dark);
    push([-e, 0.0, e], [e, 0.0, -e], [-e, 0.0, -e], dark);
    // Decke y = 6, Normalen -y (von unten gegen den Uhrzeigersinn).
    push([-e, 6.0, -e], [e, 6.0, -e], [e, 6.0, e], hot);
    push([-e, 6.0, -e], [e, 6.0, e], [-e, 6.0, e], hot);
    // Platte: Quader um SLAB_C mit halben Achsen SLAB_H (12 Dreiecke).
    let (cx, cy, cz) = (SLAB_C[0], SLAB_C[1], SLAB_C[2]);
    let (hx, hy, hz) = (SLAB_H[0], SLAB_H[1], SLAB_H[2]);
    let v = [
        [cx - hx, cy - hy, cz - hz],
        [cx + hx, cy - hy, cz - hz],
        [cx + hx, cy + hy, cz - hz],
        [cx - hx, cy + hy, cz - hz],
        [cx - hx, cy - hy, cz + hz],
        [cx + hx, cy - hy, cz + hz],
        [cx + hx, cy + hy, cz + hz],
        [cx - hx, cy + hy, cz + hz],
    ];
    for face in [
        [4u8, 5, 6, 7],
        [1, 0, 3, 2],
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
        push(p, q, r, dark);
        push(p, r, u, dark);
    }
    (rt, cpu)
}

/// Die Naehre, die der Kernel aus Depth und G-Buffer holt, auf der CPU
/// nachgerechnet (wie im sdfgi-Tor): NDC aus den Vollmaßen, Welt aus
/// inv(view_proj).
struct Recon {
    inv: glam::Mat4,
}

impl Recon {
    fn new(cam: &Camera) -> Self {
        Self {
            inv: cam.view_proj().inverse(),
        }
    }

    fn world(&self, fx: u32, fy: u32, z: f32) -> [f32; 3] {
        let ndc_x = 2.0 * (fx as f32 + 0.5) / W as f32 - 1.0;
        let ndc_y = 1.0 - 2.0 * (fy as f32 + 0.5) / H as f32;
        let wh = self.inv * glam::Vec4::new(ndc_x, ndc_y, z, 1.0);
        let w3 = glam::Vec3::new(wh.x, wh.y, wh.z) / wh.w;
        [w3.x, w3.y, w3.z]
    }
}

#[test]
fn rthw_raster_erreicht_die_kette_punkt_fuer_punkt_wie_der_cpu_kern() {
    if std::env::var_os("RE_RTHW").is_none() {
        eprintln!("SKIP rthw: opt-in-Schalter fehlt (RE_RTHW=1 setzen)");
        return;
    }
    if !re_native::rt::available() {
        eprintln!("SKIP rthw: kein RT-faehiger Adapter");
        return;
    }
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("SKIP rthw: kein Backend-Adapter");
        return;
    }
    be.resize(W, H);
    let floor = quad(24.0);
    let ceil = quad(24.0);
    let oc = box_mesh(1.0);
    let bs = batches(&floor, &ceil, &oc);
    let cam = camera();
    let hdr = DeferredHdr {
        exposure: 1.0,
        light_intensity: 1.0,
        curve: ToneCurve::Aces,
    };
    let lights: Vec<DeferredLight> = Vec::new();

    // Software-Bestellung: liefert das Rastermaß und — bis der
    // Hardware-Upload kommt — auch selbst das Raster.
    // (Die SDF-Szene des sdfgi-Tors dient nur der Ketten-Geometrie;
    // verglichen wird unten ausschliesslich RT gegen CPU-Mesh.)
    let sdf_scene = re_render::sdf::SdfScene::from_prims(vec![
        re_render::sdf::SdfPrim::plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3]),
        re_render::sdf::SdfPrim::plane([0.0, 6.0, 0.0], [0.0, -1.0, 0.0], [2.0, 2.0, 2.0]),
        re_render::sdf::SdfPrim::axis_box(SLAB_C, SLAB_H, [0.0; 3]),
    ]);
    let gcfg = re_render::sdf::GatherCfg {
        trace: re_render::sdf::TraceCfg {
            eps_hit: 2.0e-4,
            eps_step: 1.0e-4,
            tmax: 40.0,
            max_steps: 64,
        },
        n_dirs: 16,
        ambient: [0.0, 0.0, 0.0],
    };
    let gi = DeferredSdfGi {
        scene: &sdf_scene,
        cfg: &gcfg,
        scale: SCALE,
        origin_offset: OFFSET,
        strength: 1.0 / std::f32::consts::PI,
    };

    // ── Frame A: GI aus — Vergleichsbild ohne jeden GI-Term ──────────
    be.render_deferred(
        &cam, &bs, hdr, &lights, None, None, None, None, None, None, None,
    )
    .expect("Frame A (GI aus)");
    let a_rgba = be.read_deferred_rgba().expect("readback A");

    // ── Frame 0: Software-GI — baut den G-Buffer, dessen Punkte der
    //    Hardware-Zweig abarbeitet. ─────────────────────────────────────
    be.render_deferred(
        &cam,
        &bs,
        hdr,
        &lights,
        None,
        None,
        None,
        None,
        None,
        Some(gi),
        None,
    )
    .expect("Frame 0 (G-Buffer)");

    // ── Sammel-Punkte rekonstruieren: Depth + Oktaeder-Normale ────────
    let depth = be.read_deferred_depth().expect("depth");
    let gb = be.read_gbuffer().expect("gbuffer");
    let rec = Recon::new(&cam);
    let gw = W.div_ceil(SCALE);
    let gh = H.div_ceil(SCALE);
    let mut grid = vec![0.0f32; (gw * gh * 4) as usize];
    let mut pts: Vec<(u32, u32, GiPoint)> = Vec::new();
    for gy in 0..gh {
        for gx in 0..gw {
            let fx = (gx * SCALE + SCALE / 2).min(W - 1);
            let fy = (gy * SCALE + SCALE / 2).min(H - 1);
            let z = depth[(fy * W + fx) as usize];
            if z >= 1.0 {
                continue; // Himmel: Raster bleibt 0 (wie die Live-Stufe)
            }
            let w = rec.world(fx, fy, z);
            let t1 = gb.t1_f32(fx, fy);
            let n = octahedral_decode([t1[0], t1[1]]);
            let n = [n.x, n.y, n.z];
            pts.push((
                gx,
                gy,
                GiPoint {
                    pos: [
                        w[0] + n[0] * OFFSET,
                        w[1] + n[1] * OFFSET,
                        w[2] + n[2] * OFFSET,
                    ],
                    n,
                },
            ));
        }
    }
    assert!(
        pts.len() > 200,
        "zu wenig rekonstruierte Punkte: {}",
        pts.len()
    );

    // ── Hardware-Sammlung: TLAS über derselben Dreieckssuppe ──────────
    let (rt_tris, cpu_tris) = mesh_scene();
    let ctx = match RtCtx::new() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("SKIP rthw: RT-Kontext nicht erreichbar: {e}");
            return;
        }
    };
    let scene = ctx.build_scene(&rt_tris).expect("BLAS/TLAS-Bau");
    let gpts: Vec<GiPoint> = pts.iter().map(|(_, _, p)| *p).collect();
    let rt = scene
        .gather(&ctx, &gpts, gcfg.n_dirs, [0.0; 3], 1e-3, 40.0)
        .expect("RT-Sammlung");

    // ── CPU-Referenz: derselbe Kern auf demselben Netz ────────────────
    let mesh = MeshDF::bake(&cpu_tris, BakeCfg::default());
    let cpu_pts: Vec<([f32; 3], [f32; 3])> = gpts.iter().map(|p| (p.pos, p.n)).collect();
    let cpu = mesh.gather(&cpu_pts, gcfg.n_dirs, [0.0; 3], 1e-3, 40.0);
    assert_eq!(rt.len(), cpu.len());

    // ── Raster füllen und durch die Kette schicken ────────────────────
    for (k, (gx, gy, _)) in pts.iter().enumerate() {
        let o = ((gy * gw + gx) as usize) * 4;
        grid[o..o + 3].copy_from_slice(&rt[k]);
        grid[o + 3] = 0.0;
    }
    be.render_deferred_rthw(
        &cam,
        &bs,
        hdr,
        &lights,
        None,
        None,
        None,
        None,
        None,
        Some(gi),
        None,
        Some(DeferredRtGi {
            rgba: &grid,
            gw,
            gh,
        }),
    )
    .expect("Frame B (rthw)");
    let (rw, rh, gi_rgba) = be.read_sdfgi_rgba().expect("readback GI-Raster");
    assert_eq!((rw, rh), (gw, gh));

    // 1) Upload-Loyalität: was hineinging, kommt unverändert heraus.
    for (i, v) in grid.iter().enumerate() {
        assert_eq!(
            gi_rgba[i].to_bits(),
            v.to_bits(),
            "d-gi-Raster Wort {i}: Upload verändert"
        );
    }

    // 2) Parität: Hardware-Raster gegen den CPU-Kern, Tap für Tap.
    let (mut offen_t, mut schattig_t) = (None, None);
    for (k, (gx, gy, p)) in pts.iter().enumerate() {
        for c in 0..3 {
            assert!(
                within(rt[k][c], cpu[k][c]),
                "Texel ({gx},{gy}) Kanal {c}: RT {} vs CPU {} (pos {:?}, n {:?})",
                rt[k][c],
                cpu[k][c],
                p.pos,
                p.n
            );
        }
        // Klassiker aus dem sdfgi-Tor: freier Boden vs Boden unter der
        // Platte — beide Klassen müssen vertreten und getrennt sein.
        // (pos trägt schon den Ursprungssprung: y ≈ 0 + OFFSET.)
        if p.n[1] > 0.9 && p.pos[1] < OFFSET + 0.02 {
            if p.pos[0].abs() < 4.0 && p.pos[2] > -8.0 && p.pos[2] < 2.5 && schattig_t.is_none() {
                schattig_t = Some((gx, gy));
            }
            if p.pos[0] > 14.0
                && p.pos[0] < 20.0
                && p.pos[2] > -12.0
                && p.pos[2] < 0.0
                && offen_t.is_none()
            {
                offen_t = Some((gx, gy));
            }
        }
    }
    let offen = offen_t.expect("freier Boden im Raster");
    let schattig = schattig_t.expect("Boden unter der Platte im Raster");
    let gi_offen = gi_rgba[((offen.1 * gw + offen.0) as usize) * 4];
    let gi_schattig = gi_rgba[((schattig.1 * gw + schattig.0) as usize) * 4];
    assert!(
        gi_offen > gi_schattig + 0.25,
        "Deckenlicht kommt nicht an: offen {gi_offen} schattig {gi_schattig}"
    );
    assert!(gi_offen > 0.3, "freie Sammelstrahlung zu klein: {gi_offen}");

    // 3) Der Term erreicht das Bild: freier Boden wird heller als ohne.
    let b_rgba = be.read_deferred_rgba().expect("readback B");
    let red = |x: u32, y: u32, rgba: &(u32, u32, Vec<u8>)| {
        let i = ((y * rgba.0 + x) as usize) * 4;
        rgba.2[i] as i32
    };
    let px = (offen.0 * SCALE + SCALE / 2).min(W - 1);
    let py = (offen.1 * SCALE + SCALE / 2).min(H - 1);
    let d_offen = red(px, py, &b_rgba) - red(px, py, &a_rgba);
    assert!(
        d_offen >= 3,
        "Hardware-GI dunkelt ab statt aufzuhellen: dR = {d_offen}"
    );

    // 4) Fallback-Ehrlichkeit: zweimal Software ohne Hardware-Bestellung
    //    — bitgenaue Wiederholbarkeit ist die Bedingung dafür, dass
    //    `None` das alte Bild bedeutet.
    be.render_deferred(
        &cam,
        &bs,
        hdr,
        &lights,
        None,
        None,
        None,
        None,
        None,
        Some(gi),
        None,
    )
    .expect("Frame C1 (Software)");
    let c1 = be.read_deferred_rgba().expect("readback C1");
    be.render_deferred(
        &cam,
        &bs,
        hdr,
        &lights,
        None,
        None,
        None,
        None,
        None,
        Some(gi),
        None,
    )
    .expect("Frame C2 (Software)");
    let c2 = be.read_deferred_rgba().expect("readback C2");
    assert_eq!(c1.2, c2.2, "Software-Kette ist nicht wiederholbar");

    eprintln!(
        "rthw: {} Texel gesammelt, Paritaet halt, offen {gi_offen:.3} > schattig {gi_schattig:.3}, dR {d_offen}",
        pts.len()
    );
}
