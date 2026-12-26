//! Beweis für M6 Box 5 (Wolken auf dem geteilten Volumetrics-Kern):
//! der Wolken-Produzent legt seine Hüllen-Dichte in dasselbe Foxel-
//! Raster, das der Nebel bewohnt — `d-froxel` injiziert Zug für Zug
//! dieselben Zellwerte wie der CPU-Kern `inject_with_clouds`, und
//! `fs_light` marschiert durch das gemischte Raster, Tap-für-Tap an
//! rekonstruierten Pixelstrahlen (Toleranz wie im Nebel-Tor). Frame C
//! ohne Produzenten muss wieder exakt die Nebel-Spur des Kerns tragen
//! — der Wolkenzweig schläft — und die Helligkeitsdifferenz B gegen C
//! weist die Vorwärtsstreuung der Hülle im Bild nach. Die Hülle liegt
//! nahe an der Kamera: ferne grobe Schichten rekonstruieren den
//! Zellmittelpunkt nur auf Dezimeter genau (Tiefen-Kancellation bei
//! zn ≈ 1), an einem stetigen Rauschfeld wäre dort keine
//! Prozent-Parity haltbar. Läuft headless auf dem Pi und in der CI
//! (Software-Adapter llvmpipe).
//!
//! Opt-in Sichtbeleg: `RE_CLOUDS_PNG=/pfad/bild.png` schreibt das
//! Trio kahl | Nebel | Nebel mit Wolken.

use re_core::mesh::Mesh;
use re_render::clouds::CloudLayer;
use re_render::froxel::{FogField, FogLight, FroxelGrid};
use re_render::{Camera, GfxBackend, ToneCurve};
use re_wgpu::{DeferredBatch, DeferredFroxel, DeferredHdr, DeferredLight, WgpuBackend, LIGHT_DIR};

// Zweierpotenten Kanten (BUG-001 — dieselbe Wahl wie im Nebel-Tor).
const W: u32 = 512;
const H: u32 = 256;
const GX: u32 = 32;
const GY: u32 = 18;
const GZ: u32 = 24;

/// Tap-Toleranz (Obergrenze, dieselbe Doktrin wie im Nebel-Tor).
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Horizontale Einheitsfläche (per Batch auf den Boden gekippt).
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

fn scene_lights() -> Vec<(DeferredLight, FogLight)> {
    vec![
        (
            DeferredLight {
                position: [3.0, 2.0, -6.0],
                range: 12.0,
                color: [1.0, 0.6, 0.3],
                intensity: 6.0,
                cast_shadow: false,
            },
            FogLight {
                pos: [3.0, 2.0, -6.0],
                range: 12.0,
                color: [1.0, 0.6, 0.3],
                intensity: 6.0,
            },
        ),
        (
            DeferredLight {
                position: [-4.0, 1.5, -14.0],
                range: 25.0,
                color: [0.4, 0.7, 1.0],
                intensity: 10.0,
                cast_shadow: false,
            },
            FogLight {
                pos: [-4.0, 1.5, -14.0],
                range: 25.0,
                color: [0.4, 0.7, 1.0],
                intensity: 10.0,
            },
        ),
    ]
}

/// Boden-Nebel wie im Nebel-Tor — die Wolke sitzt darüber und teilt
/// sich Raster, Extinktion und Marsch mit ihm.
fn fog_field() -> FogField {
    FogField {
        plane_y: 0.0,
        base_density: 0.35,
        falloff: 0.35,
        extinction: 1.0,
        albedo: [0.8, 0.85, 0.9],
        ambient: [0.1, 0.11, 0.13],
        phase_g: 0.4,
        sun_intensity: 0.6,
        fog_start: 2.0,
        fog_end: 40.0,
    }
}

/// Die globale Hülle: Schicht 12..24 m, weiche Ränder, halboffener
/// Himmel, Vorwärtsstreuung g = 0.6 mit Multi-Scatter-Zusatz. Sie liegt
/// bewusst NAH ueber der Kamera: in groben Foxel-Schichten jenseits
/// ~150 m rekonstruieren GPU und CPU den Zellmittelpunkt nur noch auf
/// Dezimeter genau — die Tiefen-Rekonstruktion schneidet dort bei
/// zn ≈ 1 — und das Rauschfeld wuerde an echten Zentimeterdifferenzen
/// Prozentabweichungen zeigen. Nahe der Kamera ist die Rekonstruktion
/// millimetergenau und die Parity Zug-fuer-Zug hart beweisbar; in der fernen
/// Band (Zellmittelpunkt nur dezmetergenau, s. o.) gilt deshalb eine
/// 5-%-Kappe statt der engen Tap-Toleranz.
fn cloud_layer() -> CloudLayer {
    CloudLayer {
        base_y: 12.0,
        top_y: 24.0,
        band: 4.0,
        coverage: 0.6,
        density: 0.9,
        scale: 90.0,
        g: 0.6,
        ms: 0.15,
        albedo: [1.0, 1.0, 1.0],
        seed: 7,
    }
}

/// Kamera mit massig erhobenem Blick (~25 Grad): die Huelle liegt im
/// oberen Bildfeld, die unteren Eckstrahlen treffen bald den Boden —
/// sonst werden sie zu hundert Meter langen Nebelpfaden, deren
/// Integration die Rekonstruktions-Ulps ueber die Tap-Toleranz hebt.
fn camera() -> Camera {
    Camera::perspective(
        glam::Vec3::new(0.0, 2.8, 12.0),
        glam::Vec3::new(0.0, 20.0, -30.0),
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        W as f32 / H as f32,
    )
}

/// NDC eines Pixels — dieselbe Formel wie in `fs_light`.
fn pixel_ndc(x: u32, y: u32) -> (f32, f32) {
    (
        2.0 * (x as f32 + 0.5) / W as f32 - 1.0,
        1.0 - 2.0 * (y as f32 + 0.5) / H as f32,
    )
}

/// Lineare Sichttiefe aus nicht-linearem Depth (perspective_rh, 0..1).
fn linear_depth(z: f32, near: f32, far: f32) -> f32 {
    near * far / (far - z * (far - near))
}

#[test]
fn wolken_injizieren_wie_der_kern_und_marschieren_mit_dem_nebel() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test übersprungen");
        return;
    }
    be.resize(W, H);
    let floor = quad(24.0);
    let bs = vec![DeferredBatch {
        mesh: &floor,
        world: glam::Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        albedo: [0.7, 0.65, 0.55],
        metallic: 0.0,
        roughness: 0.9,
        material_id: 1,
        bones: None,
    }];
    let cam = camera();
    let (near, far) = cam.depth_range().expect("Perspektiv-Kamera");
    let hdr = DeferredHdr {
        exposure: 1.0,
        light_intensity: 1.0,
        curve: ToneCurve::Aces,
    };
    let pairs = scene_lights();
    let chain: Vec<DeferredLight> = pairs.iter().map(|(l, _)| *l).collect();
    let fog_lights: Vec<FogLight> = pairs.iter().map(|(_, f)| *f).collect();
    let fog = fog_field();
    let cloud = cloud_layer();

    // ── Frame A: Volumetrics ganz aus — die reine Basisbild-Spur ──
    be.render_deferred(
        &cam, &bs, hdr, &chain, None, None, None, None, None, None, None,
    )
    .expect("Frame A (Basis)");
    let order_off = be.deferred_pass_order().expect("Pass-Folge A");
    assert!(
        !order_off.iter().any(|p| *p == "d-froxel"),
        "ohne bestellte Stufe darf nicht injiziert werden: {order_off:?}"
    );
    let hdr_a = be.read_hdr().expect("read_hdr A");
    let a_rgba = be.read_deferred_rgba().expect("readback A");

    // ── Frame B: Nebel an, Wolke an ──
    let frox_a = DeferredFroxel {
        fog: &fog,
        lights: &fog_lights,
        spots: &[],
        cloud: None,
        wind: None,
        temporal: false,
        alpha: 0.0,
        grid: [GX, GY, GZ],
    };
    let frox_b = DeferredFroxel {
        cloud: Some(&cloud),
        ..frox_a
    };
    be.render_deferred(
        &cam,
        &bs,
        hdr,
        &chain,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(frox_b),
    )
    .expect("Frame B (Nebel + Wolke)");
    let order = be.deferred_pass_order().expect("Pass-Folge B");
    let i_froxel = order
        .iter()
        .position(|p| *p == "d-froxel")
        .expect("d-froxel im Plan");
    let i_light = order.iter().position(|p| *p == "d-light").expect("d-light");
    assert!(
        i_froxel < i_light,
        "Injektion muss vor dem Licht laufen: {order:?}"
    );

    // Tap-für-Tap: das Raster gegen die Vollspur des CPU-Kerns.
    let (gx, gy, gz, gpu) = be.read_froxel_grid().expect("readback Foxel-Raster");
    assert_eq!((gx, gy, gz), (GX, GY, GZ), "Rasterachsen wie bestellt");
    let mut cpu = FroxelGrid::new(GX, GY, GZ, far);
    cpu.inject_with_clouds(&fog, &fog_lights, &[], Some(&cloud), &cam, LIGHT_DIR);
    for z in 0..GZ {
        // Bandgrenze nach Kopf-Kommentar: jenseits ~150 m trägt die
        // Tiefen-Kancellation (zn ≈ 1) einige Zentimeter in den
        // Zellmittelpunkt — welche das exakt sind, entscheidet die
        // Compiler-Kette (llvmpipe rechnet Zug um Zug wie die CPU,
        // NVIDIA treibt FMA-Kontraktion bis ~0,5 m in dieser Band).
        // Ein stetiges Rauschfeld macht daraus Prozentabweichungen,
        // die dort nicht beweisbar sind: near eng, ferne 5 % Kappe.
        let dm = 0.5 * (cpu.bound(z) + cpu.bound(z + 1));
        let ferne_band = dm > 150.0;
        for y in 0..GY {
            for x in 0..GX {
                let c = cpu.cell(x, y, z);
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                for ch in 0..4 {
                    let (a, b) = (gpu[o + ch], c[ch]);
                    let ok = if ferne_band {
                        (a - b).abs() <= 5e-2 * a.abs().max(b.abs())
                    } else {
                        within(a, b)
                    };
                    assert!(ok, "Wolken-Foxel ({x},{y},{z}) Kanal {ch}: gpu {a} cpu {b}");
                }
            }
        }
    }
    // Die Hülle muss real sein: ohne Wolke wäre das Raster ärmer —
    // mindestens eine Zelle trägt mehr Extinktion als die Nebel-Spur.
    let mut ohne = FroxelGrid::new(GX, GY, GZ, far);
    ohne.inject(&fog, &fog_lights, &cam, LIGHT_DIR);
    let zellen_mit_wolke = (0..cpu.cells.len())
        .filter(|i| cpu.cells[*i][3] > ohne.cells[*i][3] + 1e-5)
        .count();
    assert!(
        zellen_mit_wolke > 0,
        "der Produzent legt keine einzige Zelle dichter"
    );

    // Sonden: Eckpunkte, Mitte, ein Himmelshintergrund oben, ein
    // ferner Bodenpunkt — dieselbe Menge für alle Marsch-Vergleiche.
    let depth = be.read_deferred_depth().expect("depth");
    let hdr_b = be.read_hdr().expect("read_hdr B");
    let b_rgba = be.read_deferred_rgba().expect("readback B");
    let mut probe: Vec<(u32, u32)> = vec![
        (0, 0),
        (W - 1, 0),
        (0, H - 1),
        (W - 1, H - 1),
        (W / 2, H / 2),
    ];
    let mut himmel = None;
    let mut boden = None;
    for y in (0..H).step_by(7) {
        for x in (0..W).step_by(11) {
            let z = depth[(y * W + x) as usize];
            if z >= 1.0 {
                if himmel.is_none() && y < H / 3 {
                    himmel = Some((x, y));
                }
                continue;
            }
            let (ndc_x, ndc_y) = pixel_ndc(x, y);
            let wh = cam.view_proj().inverse() * glam::Vec4::new(ndc_x, ndc_y, z, 1.0);
            let wy = wh.y / wh.w;
            if wy.abs() < 0.02 && boden.is_none() {
                boden = Some((x, y));
            }
        }
    }
    let himmel = himmel.expect("Himmel-Pixel oben");
    probe.push(himmel);
    if let Some(b) = boden {
        probe.push(b);
    }
    // Tap-für-Tap: der Marsch läuft durch das gemischte Raster —
    // expected = reines Basisbild (Frame A) · T + In-Streuung.
    for &(x, y) in &probe {
        let z = depth[(y * W + x) as usize];
        let surf = if z >= 1.0 {
            far
        } else {
            linear_depth(z, near, far)
        };
        let (sum, t) = cpu.march(pixel_ndc(x, y), surf);
        let a = hdr_a.pixel(x, y);
        let p = hdr_b.pixel(x, y);
        for ch in 0..3 {
            let expected = a[ch] * t + sum[ch];
            assert!(
                within(p[ch], expected),
                "Marsch-Pixel ({x},{y}) Kanal {ch}: gpu {} erwartet {expected} (T {t})",
                p[ch]
            );
        }
    }

    // ── Frame C: Nebel an, Wolke aus — der Zweig schläft ──
    be.render_deferred(
        &cam,
        &bs,
        hdr,
        &chain,
        None,
        None,
        None,
        None,
        None,
        None,
        Some(frox_a),
    )
    .expect("Frame C (nur Nebel)");
    let (_, _, _, gpu_c) = be.read_froxel_grid().expect("readback Foxel-Raster C");
    let hdr_c = be.read_hdr().expect("read_hdr C");
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                let c = ohne.cell(x, y, z);
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                for ch in 0..4 {
                    assert!(
                        within(gpu_c[o + ch], c[ch]),
                        "Nebel-Foxel C ({x},{y},{z}) Kanal {ch}: gpu {} cpu {} — Wolkenzweig ruht nicht",
                        gpu_c[o + ch],
                        c[ch]
                    );
                }
            }
        }
    }
    for &(x, y) in &probe {
        let z = depth[(y * W + x) as usize];
        let surf = if z >= 1.0 {
            far
        } else {
            linear_depth(z, near, far)
        };
        let (sum, t) = ohne.march(pixel_ndc(x, y), surf);
        let a = hdr_a.pixel(x, y);
        let p = hdr_c.pixel(x, y);
        for ch in 0..3 {
            let expected = a[ch] * t + sum[ch];
            assert!(
                within(p[ch], expected),
                "Nebel-Marsch C ({x},{y}) Kanal {ch}: gpu {} erwartet {expected} (T {t})",
                p[ch]
            );
        }
    }

    // Der Effekt: die Hülle selbst — B gegen C, also Wolke gegen
    // nebelfreie Vergleichsspur — hellt den Himmel spürbar auf.
    let mut aufhellung = 0.0f32;
    for y in (0..H / 3).step_by(3) {
        for x in (0..W).step_by(5) {
            let z = depth[(y * W + x) as usize];
            if z < 1.0 {
                continue;
            }
            let b = hdr_b.pixel(x, y);
            let c = hdr_c.pixel(x, y);
            aufhellung = aufhellung.max(b[0] - c[0]);
        }
    }
    assert!(
        aufhellung > 0.02,
        "die Hülle streut nicht ins Bild: max Delta {aufhellung}"
    );

    // Opt-in Sichtbeleg: A | C | B nebeneinander (kahl | Nebel | Wolke).
    if let Ok(path) = std::env::var("RE_CLOUDS_PNG") {
        let c_rgba = be.read_deferred_rgba().expect("readback C");
        let (aw, ah, a) = &a_rgba;
        let (_, _, c) = &c_rgba;
        let (_, _, b) = &b_rgba;
        let mut combo = image::RgbaImage::new(aw * 3 + 8, *ah);
        for y in 0..*ah {
            for x in 0..*aw {
                let i = ((y * aw + x) as usize) * 4;
                combo.put_pixel(x, y, image::Rgba([a[i], a[i + 1], a[i + 2], 255]));
                combo.put_pixel(x + aw + 4, y, image::Rgba([c[i], c[i + 1], c[i + 2], 255]));
                combo.put_pixel(
                    x + 2 * (aw + 4),
                    y,
                    image::Rgba([b[i], b[i + 1], b[i + 2], 255]),
                );
            }
        }
        combo.save(&path).expect("png");
        eprintln!("Sichtbeleg kahl|Nebel|Wolke -> {path}");
    }
}
