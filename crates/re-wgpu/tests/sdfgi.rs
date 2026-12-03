//! Beweis für M6 Box 2 (Live-Stufe): der GI-Compute-Pass `d-sdfgi` der
//! Deferred-Kette (genaehter sdf_common.wgsl — identischer Kernel-Text
//! wie im Parity-Tor tests/sdf.rs) sammelt im Frame dieselbe
//! Einfallstrahlung wie der CPU-Kern `re_render::sdf::gather` an den
//! rekonstruierten Surface-Punkten — und er veraendert das Endbild:
//! Freier Boden vor der strahlenden Decke wird heller, Boden unter dem
//! schwebenden Verdecker dunkler als frei, und ohne bestellte Stufe
//! bleibt das Bild Bit für Bit das alte. Läuft headless auf dem Pi und
//! in der CI (Software-Adapter llvmpipe).
//!
//! Opt-in Sichtbeleg: `RE_SDFGI_PNG=/pfad/bild.png` schreibt ein
//! Nebeneinander GI aus | GI an.

use re_core::mesh::Mesh;
use re_render::sdf::{gather, GatherCfg, GatherPoint, SdfPrim, SdfScene, TraceCfg};
use re_render::{Camera, GfxBackend, ToneCurve};
use re_wgpu::{DeferredBatch, DeferredHdr, DeferredLight, DeferredSdfGi, SdfGpu, WgpuBackend};

// 512 x 256: der Hiz-Init-Pfad der Deferred-Kette kopiert Mips nach
// Hälftel-Ketten-Ceil-Maessen, während die Textur Floor-Mips hat —
// bei nicht-zweierpotenten Achsen (z. B. 288) läuft die Kopie über
// (bekannte Eigenheit, als Bug notiert). Zweierpotenten Kanten laufen
// auf beidem identisch.
const W: u32 = 512;
const H: u32 = 256;
/// GI-Raster = 1/SCALE der internen Größe — bewusst grob (Lumen-Doktrin:
/// Sammelstufe niedrigauflösend, gemischt wird bilinear).
const SCALE: u32 = 16;

/// Toleranz: FMA-Kontraktion und cos/sin-Ulps auf der GPU kosten
/// Rechenpfad-Ulps; bei Suchspuren skaliert das mit der Laufweite.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Suchkonditionen wie im Parity-Tor: grob genug, dass ein ULP auf dem
/// Gleitpfad keine Trefferentscheidung umwirft.
fn tcfg() -> TraceCfg {
    TraceCfg {
        eps_hit: 2.0e-4,
        eps_step: 1.0e-4,
        tmax: 40.0,
        max_steps: 64,
    }
}

/// Horizontale Einheitsfläche in der xy-Ebene mit konstanter Normale.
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

/// Quader mit harten Kanten (Face-Normalen), halbe Kante `c`.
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

/// Mitte und halbe Ausdehnung der schwebenden Verdeckungs-Platte:
/// Unterkante y = 2,6 — der Boden DARUNTER bleibt sichtbar und bleibt
/// der dunkle Vergleichspunkt der GI; die Platte ist so breit, dass
/// immer GI-Texel-Mitten unter ihr landen (bei einem kleinen Wuerfel
/// faende das Raster sonst knapp vorbei).
const SLAB_C: [f32; 3] = [0.0, 3.0, -4.0];
const SLAB_H: [f32; 3] = [8.0, 0.4, 8.0];

/// Die SDF-Seite: Boden-, Deckenebene (strahlend), Verdeckungs-Platte.
fn sdf_scene() -> SdfScene {
    SdfScene::from_prims(vec![
        SdfPrim::plane([0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0; 3]),
        SdfPrim::plane([0.0, 6.0, 0.0], [0.0, -1.0, 0.0], [2.0, 2.0, 2.0]),
        SdfPrim::axis_box(SLAB_C, SLAB_H, [0.0; 3]),
    ])
}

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

/// Die Naehre, die der Kernel aus Depth und G-Buffer holt, auf der CPU
/// nachgerechnet: NDC aus den Vollmaßen, Welt aus inv(view_proj) —
/// Zug um Zug wie in cs_sdfgi. (Die Sichttiefe `d` braucht die Kette
/// nicht — die Matrix arbeitet auf dem nicht-linearen Depth.)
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
fn sdfgi_live_stufe_sammelt_wie_der_kern_und_macht_einen_efekt() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test übersprungen");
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

    // ── Frame A: GI aus ──
    be.render_deferred(
        &cam, &bs, hdr, &lights, None, None, None, None, None, None, None,
    )
    .expect("Frame A (GI aus)");
    let order_off = be.deferred_pass_order().expect("Pass-Folge A");
    assert!(
        !order_off.iter().any(|p| *p == "d-sdfgi"),
        "ohne bestellte Stufe darf nicht gesammelt werden: {order_off:?}"
    );
    let a_rgba = be.read_deferred_rgba().expect("readback A");

    // ── Frame B: GI an ──
    let scene = sdf_scene();
    let gcfg = GatherCfg {
        trace: tcfg(),
        n_dirs: 16,
        ambient: [0.0, 0.0, 0.0],
    };
    let gi = DeferredSdfGi {
        scene: &scene,
        cfg: &gcfg,
        scale: SCALE,
        origin_offset: 0.1,
        strength: 1.0 / std::f32::consts::PI,
    };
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
    .expect("Frame B (GI an)");
    let order = be.deferred_pass_order().expect("Pass-Folge B");
    let i_sdfgi = order
        .iter()
        .position(|p| *p == "d-sdfgi")
        .expect("d-sdfgi im Plan");
    let i_light = order.iter().position(|p| *p == "d-light").expect("d-light");
    assert!(
        i_sdfgi < i_light,
        "Sammlung muss vor dem Licht laufen: {order:?}"
    );

    let (gw, gh, gi_rgba) = be.read_sdfgi_rgba().expect("readback GI-Raster");
    assert_eq!((gw, gh), (W.div_ceil(SCALE), H.div_ceil(SCALE)));
    let b_rgba = be.read_deferred_rgba().expect("readback B");

    // ── Tap-für-Tap gegen den CPU-Kern ──
    // Bodenpunkte: frei (weit rechts, offene Deckensicht) und
    // veraechtig (direkt unter dem schwebenden Quader). Die
    // Achsen-Normale ist Oktaeder-exakt, die Rekonstruktion nutzt
    // dieselbe Depth wie der Kernel — Abweichungen sind reine
    // Rechenpfad-Ulps.
    let depth = be.read_deferred_depth().expect("depth");
    let rec = Recon::new(&cam);
    let mut offen = None;
    let mut schattig = None;
    for gy in 0..gh {
        for gx in 0..gw {
            let fx = (gx * SCALE + SCALE / 2).min(W - 1);
            let fy = (gy * SCALE + SCALE / 2).min(H - 1);
            let z = depth[(fy * W + fx) as usize];
            if z >= 1.0 {
                continue;
            }
            let w = rec.world(fx, fy, z);
            if w[1] > 0.02 || w[1] < -0.02 {
                continue; // nur Bodenpunkte (y = 0)
            }
            if w[0].abs() < 4.0 && w[2] > -8.0 && w[2] < 2.5 && schattig.is_none() {
                schattig = Some((gx, gy, w));
            }
            if w[0] > 14.0 && w[0] < 20.0 && w[2] > -12.0 && w[2] < 0.0 && offen.is_none() {
                offen = Some((gx, gy, w));
            }
        }
    }
    let offen = offen.expect("freier Boden im Raster");
    let schattig = schattig.expect("Boden unter dem Verdecker im Raster");
    let pts: Vec<GatherPoint> = [offen, schattig]
        .iter()
        .map(|(_, _, w)| GatherPoint {
            // derselbe Ursprungssprung wie die Live-Stufe: pos + n *
            // origin_offset — die GPU marcht ab der abgesetzten Fläche.
            pos: [w[0], w[1] + 0.1, w[2]],
            n: [0.0, 1.0, 0.0],
            // u32::MAX maskiert nichts — dieselbe Semantik wie der
            // Live-Kernel (Ursprung abgesetzt, kein Selbsttreffer).
            self_prim: u32::MAX,
        })
        .collect();
    let cpu = gather(&scene, &gcfg, &pts);
    for (k, (gx, gy, _)) in [offen, schattig].iter().enumerate() {
        let o = ((gy * gw + gx) as usize) * 4;
        for c in 0..3 {
            let g = gi_rgba[o + c];
            assert!(
                within(g, cpu[k][c]),
                "GI-Texel ({gx},{gy}) Kanal {c}: gpu {g} cpu {}",
                cpu[k][c]
            );
        }
    }

    // ── Der Effekt: offen heller als veraechtig, offen hell ueberhaupt ──
    let gi_offen = gi_rgba[((offen.1 * gw + offen.0) as usize) * 4];
    let gi_schattig = gi_rgba[((schattig.1 * gw + schattig.0) as usize) * 4];
    assert!(
        gi_offen > gi_schattig + 0.25,
        "Deckenlicht kommt nicht an: offen {gi_offen} schattig {gi_schattig}"
    );
    assert!(gi_offen > 0.3, "freie Sammelstrahlung zu klein: {gi_offen}");
    let red = |x: u32, y: u32, rgba: &(u32, u32, Vec<u8>)| {
        let i = ((y * rgba.0 + x) as usize) * 4;
        rgba.2[i] as i32
    };
    let px_offen = (offen.0 * SCALE + SCALE / 2).min(W - 1);
    let py_offen = (offen.1 * SCALE + SCALE / 2).min(H - 1);
    let d_offen = red(px_offen, py_offen, &b_rgba) - red(px_offen, py_offen, &a_rgba);
    assert!(
        d_offen >= 3,
        "GI dunkelt ab statt aufzuhellen: dR = {d_offen}"
    );
    // Der SDF-Shader muss das Parity-Tor weiterhin speisen koennen:
    //kurzer Geraet-Aufbau wie in tests/sdf.rs — der genaehte Shader
    // laedt und dispatcht.
    let sref = SdfGpu::new().expect("SdfGpu nach der Naht");
    let _ = sref;
    // ── Zurückschalten: altes Bild bleibt Bit für Bit das alte ──
    be.render_deferred(
        &cam, &bs, hdr, &lights, None, None, None, None, None, None, None,
    )
    .expect("Frame C (GI wieder aus)");
    let c_rgba = be.read_deferred_rgba().expect("readback C");
    assert_eq!(c_rgba, a_rgba, "ohne Stufe darf die Kette nichts aendern");

    // Opt-in Sichtbeleg: A | B nebeneinander.
    if let Ok(path) = std::env::var("RE_SDFGI_PNG") {
        let (aw, ah, a) = &a_rgba;
        let (_, _, b) = &b_rgba;
        let mut combo = image::RgbaImage::new(aw * 2 + 4, *ah);
        for y in 0..*ah {
            for x in 0..*aw {
                let i = ((y * aw + x) as usize) * 4;
                combo.put_pixel(x, y, image::Rgba([a[i], a[i + 1], a[i + 2], 255]));
                combo.put_pixel(x + aw + 4, y, image::Rgba([b[i], b[i + 1], b[i + 2], 255]));
            }
        }
        combo.save(&path).expect("png");
        eprintln!("Sichtbeleg GI aus|an -> {path}");
    }
}
