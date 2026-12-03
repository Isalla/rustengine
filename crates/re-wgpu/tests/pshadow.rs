//! Beweis für M5 Shadow 2.0 clustered: der GPU-Punktlicht-Schattenpass
//! ist die Zug-fuer-Zug-Spiegelung des CPU-Kerns `re_render::pointshadow`.
//! Tor 1: der `d-pshadow`-Knoten steckt im Graphen-Plan und der Executor
//! folgt ihm. Tor 2: das Atlas enthaelt dieselben Tiefen wie die
//! analytische Gesichts-Projektion des Kerns (Sonden: Wuerfeldecke,
//! Boden, freie Luft). Tor 3: der Compare-Sampler liefert pro Bodenpixel
//! denselben Punktlicht-Sichtbarkeits-Term wie `pcf_box3x3` gegen
//! dieselbe Atlas-Schicht — im Kern- und Vollschatten auf Float-
//! Toleranz, im Penumbra-Band mit der einen Tap-Toleranz, die
//! Hardware-Mischung gegenueber der CPU-Mischung erlaubt. Tor 4:
//! Kernschatten existiert, dunkelt ab, und ein zweiter Frame bleibt
//! bitidentisch. Laeuft headless auf dem Pi und in der CI (llvmpipe).

use re_core::mesh::Mesh;
use re_render::{
    depth_bias, pcf_box3x3, Camera, GBufferLayout, GfxBackend, PointShadowFit, ToneCurve,
};
use re_wgpu::{
    DeferredBatch, DeferredHdr, DeferredLight, DeferredPointShadow, HdrReadback, WgpuBackend,
    LIGHT_DIR,
};

/// Feste Punktlicht-Atlas-Konfiguration: vier Slots, 256er-Gesichter —
/// groß genug für scharfe Kanten, klein genug für llvmpipe.
const PSH: DeferredPointShadow = DeferredPointShadow {
    face_size: 256,
    lights_max: 4,
    near: 0.1,
    bias_constant: 0.002,
    bias_slope: 0.004,
};

/// Das schattierende Licht haengt ueber dem Wuerfel (Slot 0), das
/// Kontroll-Licht wirft ohne Schatten (Slot-frei) und bleibt mit kurzer
/// Reichweite fern vom Kernschatten-Gebiet.
const LIGHT_POS: [f32; 3] = [0.0, 2.2, 0.0];
const LIGHT_RANGE: f32 = 6.0;
const CTRL_POS: [f32; 3] = [1.2, 2.2, 1.2];
const CTRL_RANGE: f32 = 1.5;

/// 0.6-Wuerfel um den Ursprung (identisch zu tests/shadow.rs).
fn cube() -> Mesh {
    let c = 0.3f32;
    let mut pos: Vec<[f32; 3]> = Vec::with_capacity(24);
    let mut nrm: Vec<[f32; 3]> = Vec::with_capacity(24);
    let mut idx: Vec<u32> = Vec::with_capacity(36);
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
    for (n, corners) in faces {
        let base = pos.len() as u32;
        pos.extend_from_slice(&corners);
        nrm.extend_from_slice(&[n; 4]);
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

/// Horizontaler Boden in der Ebene y = 0 (Welt-Matrix schiebt ihn auf -1).
fn floor() -> Mesh {
    let h = 6.0f32;
    Mesh {
        positions: vec![[-h, 0.0, -h], [h, 0.0, -h], [h, 0.0, h], [-h, 0.0, h]],
        normals: Some(vec![[0.0, 1.0, 0.0]; 4]),
        uvs: None,
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

fn hdr_px(rb: &HdrReadback, x: u32, y: u32, k: usize) -> f32 {
    rb.pixel(x, y)[k]
}

#[test]
fn gpu_punktlicht_schatten_mirrored_den_cpu_kern() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(128, 128);
    let cam = Camera::perspective(
        glam::Vec3::new(0.0, 1.5, 5.5),
        glam::Vec3::new(0.0, -0.4, 0.0),
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        1.0,
    );
    let floor_mesh = floor();
    let cube_mesh = cube();
    let batches = [
        DeferredBatch {
            mesh: &floor_mesh,
            world: glam::Mat4::from_translation(glam::Vec3::new(0.0, -1.0, 0.0)),
            albedo: [0.8, 0.8, 0.8],
            metallic: 0.0,
            roughness: 0.9,
            material_id: 1,
            bones: None,
        },
        DeferredBatch {
            mesh: &cube_mesh,
            world: glam::Mat4::IDENTITY,
            albedo: [0.7, 0.25, 0.2],
            metallic: 0.0,
            roughness: 0.6,
            material_id: 2,
            bones: None,
        },
    ];
    let lights = [
        DeferredLight {
            position: LIGHT_POS,
            range: LIGHT_RANGE,
            color: [1.0, 0.7, 0.4],
            intensity: 20.0,
            cast_shadow: true,
        },
        DeferredLight {
            position: CTRL_POS,
            range: CTRL_RANGE,
            color: [0.3, 0.5, 1.0],
            intensity: 20.0,
            cast_shadow: false,
        },
    ];
    let hdr = DeferredHdr {
        exposure: 1.0,
        light_intensity: 1.0,
        curve: ToneCurve::Aces,
    };

    be.render_deferred(
        &cam,
        &batches,
        hdr,
        &lights,
        None,
        None,
        Some(PSH),
        None,
        None,
        None,
        None,
    )
    .expect("Deferred-Frame mit Punktlicht-Schatten");

    // ── Tor 1: der Atlas-Knoten ist Teil des Plans und lief. ───────────
    assert_eq!(
        be.deferred_pass_order().expect("Pass-Folge"),
        ["d-cull", "d-geometry", "d-pshadow", "d-light", "d-tonemap"],
        "der d-pshadow-Knoten muss im kompilierten Plan laufen"
    );

    // Derselbe Kern-Aufruf, den render() pro Frame tat (Slot 0,
    // Lichtreihenfolge-treu vergeben).
    let fit = PointShadowFit::new(glam::Vec3::from(LIGHT_POS), PSH.near, LIGHT_RANGE);

    // ── Tor 2: Sonden im Atlas — analytische Tiefen des Kerns. ─────────
    // Alle sechs Gesichter einmal komplett auslesen (Slot 0).
    let mut maps: [Vec<f32>; 6] = Default::default();
    for (f, slot) in maps.iter_mut().enumerate() {
        let (size, map) = be.read_deferred_point_shadow_map(f).expect("Atlas-Gesicht");
        assert_eq!(size, PSH.face_size);
        assert_eq!(map.len(), (size * size) as usize);
        *slot = map;
    }
    let probe = |map: &[f32], uv: [f32; 2], depth: f32| -> (f32, f32) {
        let s = PSH.face_size as usize;
        let tx = (uv[0] * s as f32 - 0.5).round().clamp(0.0, s as f32 - 1.0) as usize;
        let ty = (uv[1] * s as f32 - 0.5).round().clamp(0.0, s as f32 - 1.0) as usize;
        (depth, map[ty * s + tx])
    };

    // Wuerfeldecke (0, 0.3, 0): liegt senkrecht unter dem Licht im
    // −Y-Gesicht (face 3), Tiefe = analytischer Kernwert.
    let top = glam::Vec3::new(0.0, 0.3, 0.0);
    let (face, uv, depth) = fit.project(top).expect("Decke projizierbar");
    assert_eq!(face, 3, "Decke gehoert unters Licht (−Y-Gesicht)");
    let (want, got) = probe(&maps[face], uv, depth);
    assert!(got < 1.0, "Decke muss ins Atlas schreiben");
    assert!(
        (want - got).abs() <= 5e-3,
        "Deckentiefe {got} vs analytisch {want}"
    );
    // Bodenpunkt (2, −1, 1.5): schraeg unter dem Licht, ebenfalls face 3.
    let fp = glam::Vec3::new(2.0, -1.0, 1.5);
    let (face, uv, depth) = fit.project(fp).expect("Boden projizierbar");
    let (want, got) = probe(&maps[face], uv, depth);
    assert!(got < 1.0, "Boden muss ins Atlas schreiben");
    assert!(
        (want - got).abs() <= 5e-3,
        "Bodentiefe {got} vs analytisch {want}"
    );
    // Freie Luft ueber dem Licht: +Y-Gesicht, mittig, nichts gezeichnet.
    let air = glam::Vec3::new(0.0, 4.0, 0.15);
    let (face, uv, _) = fit.project(air).expect("Luft projizierbar");
    assert_eq!(face, 2, "Luft ueber dem Licht gehoert ins +Y-Gesicht");
    let (_, got) = probe(&maps[face], uv, 0.5);
    assert_eq!(got, 1.0, "freie Luft darf keinen Tiefeneintrag haben");

    // ── Tor 3: jeder Bodenpixel gegen den CPU-Kern. ────────────────────
    let gb = be.read_gbuffer().expect("read_gbuffer");
    let depth_buf = be.read_deferred_depth().expect("read_depth");
    let hdr_rb = be.read_hdr().expect("read_hdr");
    let layout = GBufferLayout::deferred_v1();
    let (fw, fh) = (hdr_rb.width, hdr_rb.height);
    let ivp = cam.view_proj().inverse();
    let (near, far) = cam.depth_range().expect("Perspektive");
    let sun_toward = glam::Vec3::from(LIGHT_DIR).normalize();
    let pa = cam.proj.x_axis.x;
    let pb = cam.proj.y_axis.y;
    let light_w = glam::Vec3::from(LIGHT_POS);
    let mut umbra = 0usize;
    let mut lit = 0usize;
    let mut umbra_sum = 0.0f64;
    let mut lit_sum = 0.0f64;
    for y in 0..fh {
        for x in 0..fw {
            let z = depth_buf[(y * fw + x) as usize];
            if z >= 1.0 {
                continue;
            }
            // Welt-Rekonstruktion wie im Shader: Clip -> inv_view_proj.
            let ndc = glam::Vec4::new(
                2.0 * (x as f32 + 0.5) / fw as f32 - 1.0,
                1.0 - 2.0 * (y as f32 + 0.5) / fh as f32,
                z,
                1.0,
            );
            let h = ivp * ndc;
            let world = h.truncate() / h.w;
            if (world.y + 1.0).abs() > 0.02 {
                continue; // nur der Boden ist Empfaenger
            }
            // View-Raum wie im Referenz-Test (tests/deferred.rs): die
            // Cluster-Mathe rechnet in Sichtkoordinaten.
            let d = near * far / (far - z * (far - near));
            let ndc_x = 2.0 * (x as f32 + 0.5) / fw as f32 - 1.0;
            let ndc_y = 1.0 - 2.0 * (y as f32 + 0.5) / fh as f32;
            let p = glam::Vec3::new(ndc_x * d / pa, ndc_y * d / pb, -d);
            let vel = gb.velocity(x, y);
            let surf =
                layout.unpack(&[gb.t0_f32(x, y), gb.t1_f32(x, y), [vel[0], vel[1], 0.0, 0.0]]);
            let ndl_sun = surf.normal.dot(sun_toward).max(0.0);
            let mut sum = [0.0f32; 3];
            let mut shadow_span = [0.0f32; 3]; // groesmoegliche Penumbra-Wirkung
            for (i, l) in lights.iter().enumerate() {
                let lv = cam.view.transform_point3(glam::Vec3::from(l.position));
                let v = lv - p;
                let dist = v.length();
                let t = (1.0 - dist / l.range).clamp(0.0, 1.0);
                let att = t * t;
                if att <= 0.0 {
                    continue;
                }
                let ndl = surf.normal.dot(v / dist.max(1e-7)).max(0.0);
                let vis = if i == 0 {
                    // Gespiegeltes point_visibility: Gesicht, uv, Bias,
                    // 3x3-Box gegen dieselbe Atlas-Schicht.
                    match fit.project(world) {
                        Some((face, uv, depth))
                            if uv[0] >= 0.0 && uv[0] <= 1.0 && uv[1] >= 0.0 && uv[1] <= 1.0 =>
                        {
                            let fall = (world - light_w).normalize();
                            let bias =
                                depth_bias(surf.normal, fall, PSH.bias_constant, PSH.bias_slope);
                            pcf_box3x3(&maps[face], PSH.face_size as usize, uv, depth - bias)
                        }
                        _ => 1.0,
                    }
                } else {
                    1.0 // Kontroll-Licht bleibt unbeschattet
                };
                for k in 0..3 {
                    let contrib = l.color[k] * l.intensity * att * ndl;
                    sum[k] += contrib * vis;
                    if i == 0 {
                        shadow_span[k] = contrib;
                    }
                }
            }
            for k in 0..3 {
                let expected = surf.albedo[k] * ((0.1 + 0.9 * ndl_sun) + sum[k]);
                let got = hdr_px(&hdr_rb, x, y, k);
                // Kernschatten/Volllicht: alle neun Taps stimmen ueerein.
                // Penumbra: eine Tap-Differenz (1/9 des Beitrags) ist
                // durch die Mischungsreihenfolge erlaubt.
                let tol = if shadow_span[k] == 0.0 {
                    2e-3
                } else {
                    2e-3 + surf.albedo[k] * shadow_span[k] / 9.0
                };
                assert!(
                    (got - expected).abs() <= tol,
                    "Bodenpixel ({x},{y}) Kanal {k}: gpu {got} vs Kern {expected}"
                );
            }
            // Sichtbarkeits-Einordnung ueber dem Kern-Term selbst: vis
            // == 0 (Kernschatten) bzw. 1 (Volllicht) nur bei einwandfrei
            // liegenden Sonden.
            let vis_probe = fit
                .project(world)
                .filter(|(_, uv, _)| uv[0] >= 0.0 && uv[0] <= 1.0 && uv[1] >= 0.0 && uv[1] <= 1.0)
                .map(|(face, uv, depth)| {
                    let fall = (world - light_w).normalize();
                    let bias = depth_bias(surf.normal, fall, PSH.bias_constant, PSH.bias_slope);
                    pcf_box3x3(&maps[face], PSH.face_size as usize, uv, depth - bias)
                })
                .unwrap_or(1.0);
            if vis_probe == 0.0 {
                umbra += 1;
                umbra_sum += hdr_px(&hdr_rb, x, y, 0) as f64;
            } else if vis_probe == 1.0 {
                lit += 1;
                lit_sum += hdr_px(&hdr_rb, x, y, 0) as f64;
            }
        }
    }
    assert!(umbra >= 50, "Punktlicht-Kernschatten fehlt: {umbra} Pixel");
    assert!(lit >= 50, "beleuchteter Boden fehlt: {lit} Pixel");
    // Der Schatten dunkelt wirklich ab: Kernschatten deutlich dunkler —
    // nur moeglich, weil das Kontroll-Licht dort nicht hinreicht.
    assert!(
        umbra_sum / (umbra as f64) < 0.5 * lit_sum / (lit as f64),
        "Kernschatten {umbra_sum}/{umbra} nicht dunkler als Licht {lit_sum}/{lit}"
    );

    // ── Tor 4: Determinismus — zweiter Frame bitidentisch. ─────────────
    be.render_deferred(
        &cam,
        &batches,
        hdr,
        &lights,
        None,
        None,
        Some(PSH),
        None,
        None,
        None,
        None,
    )
    .expect("zweiter Punktlicht-Schatten-Frame");
    let again = be.read_hdr().expect("read_hdr 2");
    for y in 0..fh {
        for x in 0..fw {
            assert_eq!(
                again.pixel(x, y).map(f32::to_bits),
                hdr_rb.pixel(x, y).map(f32::to_bits),
                "zwei Frames müssen bitidentisch sein ({x},{y})"
            );
        }
    }

    // ── Sichtbeleg (opt-in): PNG nur, wenn ein Pfad gesetzt ist. ───────
    if let Ok(path) = std::env::var("RE_PSHADOW_PNG") {
        be.export_deferred_png(&path).expect("PNG-Export");
        eprintln!("PNG nach {path}");
    }
}
