//! Beweis für M6 Box 3 (Foxel-Nebel): der Compute-Pass `d-froxel` der
//! Deferred-Kette injiziert in jedem Frame dieselben Zellwerte
//! (In-Streuung, Extinktion) wie der CPU-Kern `re_render::froxel`, und
//! `fs_light` marschiert durch das Raster Zug für Zug wie dessen
//! `march` — Tap-für-Tap an rekonstruierten Pixelstrahlen. Dazu kommt
//! der Effekt: Hintergrund-Pixel ohne Geometrie werden dunstig, ein
//! ferner Bodenpunkt dunkler, und ohne bestellte Stufe bleibt das Bild
//! Bit für Bit das alte. Frame D legt Kegel-Produzenten (Lichtschaechte)
//! auf dasselbe Raster — wieder Parity Zug für Zug, plus der sichtbare
//! Schacht in der Bildmitte. Frames E–G schalten den temporalen
//! Accumulator: Reset übernimmt hart, Mischung hält den Kegel als Geist
//! zurück, und der Marsch läuft durch das gemischte Raster. Läuft
//! headless auf dem Pi und in der CI (Software-Adapter llvmpipe).
//!
//! Opt-in Sichtbeleg: `RE_FROXEL_PNG=/pfad/bild.png` schreibt ein
//! Nebeneinander Nebel aus | Nebel an | Lichtschacht.

use re_core::mesh::Mesh;
use re_render::froxel::{FogField, FogLight, FogSpot, FroxelGrid};
use re_render::{Camera, GfxBackend, ToneCurve};
use re_wgpu::{DeferredBatch, DeferredFroxel, DeferredHdr, DeferredLight, WgpuBackend, LIGHT_DIR};

// Zweierpotenten Kanten: der Hiz-Init-Pfad der Kette hat bei
// nicht-zweierpotenten Achsen eine bekannte Eigenheit (BUG-001) —
// dieselbe Wahl wie im GI-Tor.
const W: u32 = 512;
const H: u32 = 256;
/// Foxel-Raster: X·Y Zellen je Schicht, Z quadratische Tiefenschichten.
const GX: u32 = 32;
const GY: u32 = 18;
const GZ: u32 = 24;

/// Tap-Toleranz: FMA-Kontraktion und cos-Ulps kosten Rechenpfad-Ulps;
/// der Wert ist eine Obergrenze, die echten Abweichungen liegen
/// Größenordnungen darunter (dieselbe Doktrin wie im GI-Tor).
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Horizontale Einheitsfläche in der xy-Ebene mit konstanter Normale
/// (wird per Batch auf den Boden gekippt).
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

/// Die zwei Nebel-/Kettenlichter: Welt-Position, Reichweite, Farbe,
/// Intensitaet — dieselben Werte gehen an die Kette (`DeferredLight`)
/// und an die Injektion (`FogLight`), damit das Glühen im Bild und der
/// Raster-Beweis dieselbe Quelle zeigen.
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

/// Boden-Nebel mit Nahe-Aufblendung: volle Dichte bis 40 m, ab 2 m
/// beginnend — die Kamera steht in klarer Luft, die Ferne dunstet.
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

fn camera() -> Camera {
    Camera::perspective(
        glam::Vec3::new(0.0, 2.8, 12.0),
        glam::Vec3::new(0.0, 1.2, -4.0),
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        W as f32 / H as f32,
    )
}

/// NDC eines Pixels — dieselbe Formel wie in `fs_light` (Zeile 0 =
/// oben, y-Achse im NDC zeigt nach oben).
fn pixel_ndc(x: u32, y: u32) -> (f32, f32) {
    (
        2.0 * (x as f32 + 0.5) / W as f32 - 1.0,
        1.0 - 2.0 * (y as f32 + 0.5) / H as f32,
    )
}

/// Lineare Sichttiefe aus nicht-linearem Depth (perspective_rh, 0..1)
/// — die Umkehrung der zn-Formel des Kettensaums.
fn linear_depth(z: f32, near: f32, far: f32) -> f32 {
    near * far / (far - z * (far - near))
}

/// Welt-Rekonstruktion aus Depth (für die Boden-Suche): NDC aus den
/// Vollmaßen, inv(view_proj) — Zug um Zug wie in `fs_light`.
struct Recon {
    inv: glam::Mat4,
}

impl Recon {
    fn new(cam: &Camera) -> Self {
        Self {
            inv: cam.view_proj().inverse(),
        }
    }

    fn world(&self, x: u32, y: u32, z: f32) -> [f32; 3] {
        let (ndc_x, ndc_y) = pixel_ndc(x, y);
        let wh = self.inv * glam::Vec4::new(ndc_x, ndc_y, z, 1.0);
        let w3 = glam::Vec3::new(wh.x, wh.y, wh.z) / wh.w;
        [w3.x, w3.y, w3.z]
    }
}

#[test]
fn foxel_nebel_injiziert_und_marschiert_wie_der_kern_und_macht_einen_efekt() {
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

    // ── Frame A: Nebel aus ──
    be.render_deferred(
        &cam, &bs, hdr, &chain, None, None, None, None, None, None, None,
    )
    .expect("Frame A (Nebel aus)");
    let order_off = be.deferred_pass_order().expect("Pass-Folge A");
    assert!(
        !order_off.iter().any(|p| *p == "d-froxel"),
        "ohne bestellte Stufe darf nicht injiziert werden: {order_off:?}"
    );
    let hdr_a = be.read_hdr().expect("read_hdr A");
    let a_rgba = be.read_deferred_rgba().expect("readback A");

    // ── Frame B: Nebel an ──
    let frox = DeferredFroxel {
        fog: &fog,
        lights: &fog_lights,
        spots: &[],
        cloud: None,
        wind: None,
        temporal: false,
        alpha: 0.0,
        grid: [GX, GY, GZ],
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
        Some(frox),
    )
    .expect("Frame B (Nebel an)");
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

    // ── Tap-für-Tap: das Raster gegen den CPU-Kern ──
    // Gleiche Felder, gleiche Lichter, gleiche Kamera, gleiches far —
    // jede Zelle muss denselben Streuungs- und Extinktionswert tragen.
    let (gx, gy, gz, gpu) = be.read_froxel_grid().expect("readback Foxel-Raster");
    let b_rgba = be.read_deferred_rgba().expect("readback B");
    assert_eq!((gx, gy, gz), (GX, GY, GZ), "Rasterachsen wie bestellt");
    let mut cpu = FroxelGrid::new(GX, GY, GZ, far);
    cpu.inject(&fog, &fog_lights, &cam, LIGHT_DIR);
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                let c = cpu.cell(x, y, z);
                for ch in 0..4 {
                    assert!(
                        within(gpu[o + ch], c[ch]),
                        "Foxel ({x},{y},{z}) Kanal {ch}: gpu {} cpu {}",
                        gpu[o + ch],
                        c[ch]
                    );
                }
            }
        }
    }

    // ── Tap-für-Tap: der Marsch an rekonstruierten Pixeln ──
    // Expected = Basis-Bild (Frame A, rohes HDR) · T + In-Streuung.
    // Die Basis kommt aus der GPU selbst — der Nebel-Zweig aendert an
    // c nichts, also ist das der exakte Vergleichspunkt.
    let depth = be.read_deferred_depth().expect("depth");
    let hdr_b = be.read_hdr().expect("read_hdr B");
    let rec = Recon::new(&cam);
    // Suchpunkte: Eckpixel, Mitte, ein Hintergrund- und ein
    // Boden-Pixel in Dunst-Entfernung.
    let mut probe: Vec<(u32, u32)> = vec![
        (0, 0),
        (W - 1, 0),
        (0, H - 1),
        (W - 1, H - 1),
        (W / 2, H / 2),
    ];
    // Hintergrund (Depth = 1) oben mitte: die Dunstzone ohne Geometrie.
    let mut bg = None;
    // Bodenpunkt 12..30 m entfernt: dunstgedaempft, aber sichtbar.
    let mut boden = None;
    for y in (0..H).step_by(7) {
        for x in (0..W).step_by(11) {
            let z = depth[(y * W + x) as usize];
            if z >= 1.0 {
                if bg.is_none() && y < H / 2 {
                    bg = Some((x, y));
                }
                continue;
            }
            let w = rec.world(x, y, z);
            if w[1].abs() < 0.02 && w[2] < -2.0 && w[2] > -22.0 && boden.is_none() {
                boden = Some((x, y));
            }
        }
    }
    let bg = bg.expect("Hintergrund-Pixel oben");
    let boden = boden.expect("Ferner Boden-Punkt");
    probe.push(bg);
    probe.push(boden);
    for &(x, y) in &probe {
        let z = depth[(y * W + x) as usize];
        let surf = if z >= 1.0 {
            far
        } else {
            linear_depth(z, near, far)
        };
        let (sum, t) = cpu.march(pixel_ndc(x, y), surf);
        let a = hdr_a.pixel(x, y);
        let b = hdr_b.pixel(x, y);
        for ch in 0..3 {
            let expected = a[ch] * t + sum[ch];
            assert!(
                within(b[ch], expected),
                "Marsch-Pixel ({x},{y}) Kanal {ch}: gpu {} erwartet {expected} (T {t})",
                b[ch]
            );
        }
    }

    // ── Der Effekt: Dunst hellt die Ferne auf, der ferne Boden
    //    bleibt hinter unnebeltem Licht zurück ──
    let a_bg = hdr_a.pixel(bg.0, bg.1);
    let b_bg = hdr_b.pixel(bg.0, bg.1);
    assert!(
        b_bg[0] > a_bg[0] * 4.0 + 0.005,
        "Hintergrund dunstet nicht auf: A {a_bg:?} B {b_bg:?}"
    );
    let a_bo = hdr_a.pixel(boden.0, boden.1);
    let b_bo = hdr_b.pixel(boden.0, boden.1);
    let (sum_bo, t_bo) = cpu.march(pixel_ndc(boden.0, boden.1), {
        let z = depth[(boden.1 * W + boden.0) as usize];
        linear_depth(z, near, far)
    });
    assert!(t_bo < 0.5, "ferner Boden ohne Dämpfung: T = {t_bo}");
    assert!(
        b_bo[0] < a_bo[0] * 0.9,
        "Boden dunstet nicht ab: A {a_bo:?} B {b_bo:?} (In-Streuung {sum_bo:?})"
    );

    // ── Zurückschalten: altes Bild bleibt Bit für Bit das alte ──
    be.render_deferred(
        &cam, &bs, hdr, &chain, None, None, None, None, None, None, None,
    )
    .expect("Frame C (Nebel wieder aus)");
    let c_rgba = be.read_deferred_rgba().expect("readback C");
    assert_eq!(c_rgba, a_rgba, "ohne Stufe darf die Kette nichts aendern");
    let hdr_c = be.read_hdr().expect("read_hdr C");
    for y in (0..H).step_by(13) {
        for x in (0..W).step_by(17) {
            for ch in 0..4 {
                assert_eq!(
                    hdr_c.pixel(x, y)[ch].to_bits(),
                    hdr_a.pixel(x, y)[ch].to_bits(),
                    "HDR ({x},{y}) Kanal {ch} nicht bitgleich nach Zurückschalten"
                );
            }
        }
    }
    // Die ausgebaute Stufe haelt nur den Platzhalter — kein Raster,
    // kein Inhalt.
    let (px, py, pz, ph) = be.read_froxel_grid().expect("readback Platzhalter");
    assert_eq!((px, py, pz), (1, 1, 2), "Platzhalter-Raster ohne Stufe");
    assert!(
        ph.iter().all(|v| *v == 0.0),
        "Platzhalter muss schwarz sein"
    );

    // ── Frame D: Lichtschacht — Kegel-Produzenten auf demselben Raster ──
    // Der Kegel sitzt einen Meter vor der Kamera auf der Blickachse und
    // öffnet sich mit ihr: Der Mittelpixel liegt Zug für Zug in der
    // Blende, die diagonalen Eckstrahlen (≈52° Abweichung) bleiben außen.
    let spots = [FogSpot {
        pos: [0.0, 2.8, 11.0],
        dir: [0.0, -0.0995, -0.995],
        cos_inner: 0.995,
        cos_outer: 0.90,
        range: 30.0,
        color: [1.0, 0.85, 0.6],
        intensity: 250.0,
    }];
    let frox_d = DeferredFroxel {
        fog: &fog,
        lights: &fog_lights,
        spots: &spots,
        cloud: None,
        wind: None,
        temporal: false,
        alpha: 0.0,
        grid: [GX, GY, GZ],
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
        Some(frox_d),
    )
    .expect("Frame D (Lichtschacht)");
    let (dx, dy, dz, gpu_d) = be.read_froxel_grid().expect("readback Foxel-Raster D");
    assert_eq!((dx, dy, dz), (GX, GY, GZ), "Rasterachsen wie bestellt");
    let mut cpu_d = FroxelGrid::new(GX, GY, GZ, far);
    cpu_d.inject_with_spots(&fog, &fog_lights, &spots, &cam, LIGHT_DIR);
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                let c = cpu_d.cell(x, y, z);
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                for ch in 0..4 {
                    assert!(
                        within(gpu_d[o + ch], c[ch]),
                        "Foxel D ({x},{y},{z}) Kanal {ch}: gpu {} cpu {}",
                        gpu_d[o + ch],
                        c[ch]
                    );
                }
            }
        }
    }
    // Der Kegel muss das Raster tatsächlich verändert haben — sonst
    // wäre die Parity oben eine Aussage über nichts.
    let mut max_diff = 0.0f32;
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                max_diff = max_diff.max((cpu_d.cell(x, y, z)[0] - cpu.cell(x, y, z)[0]).abs());
            }
        }
    }
    assert!(
        max_diff > 1e-2,
        "Kegel-Produzent verändert kein einziges Foxel"
    );

    // Tap-für-Tap: auch der Marsch läuft durch das neue Raster — wieder
    // Basis aus Frame A · T + In-Streuung des Kernels mit Kegel.
    let hdr_d = be.read_hdr().expect("read_hdr D");
    for &(x, y) in &probe {
        let z = depth[(y * W + x) as usize];
        let surf = if z >= 1.0 {
            far
        } else {
            linear_depth(z, near, far)
        };
        let (sum, t) = cpu_d.march(pixel_ndc(x, y), surf);
        let a = hdr_a.pixel(x, y);
        let d = hdr_d.pixel(x, y);
        for ch in 0..3 {
            let expected = a[ch] * t + sum[ch];
            assert!(
                within(d[ch], expected),
                "Marsch-Pixel D ({x},{y}) Kanal {ch}: gpu {} erwartet {expected} (T {t})",
                d[ch]
            );
        }
    }
    // Effekt: Bildmitte liegt im Schacht und muss deutlich heller
    // streuen als Frame B; die linke obere Ecke liegt außerhalb des
    // Kegels und bleibt beim alten Nebelwert.
    let mid = (W / 2, H / 2);
    let b_mid = hdr_b.pixel(mid.0, mid.1);
    let d_mid = hdr_d.pixel(mid.0, mid.1);
    assert!(
        d_mid[0] > b_mid[0] + 0.05,
        "Lichtschacht hellt die Bildmitte nicht auf: B {b_mid:?} D {d_mid:?}"
    );
    let b_ecke = hdr_b.pixel(0, 0);
    let d_ecke = hdr_d.pixel(0, 0);
    for ch in 0..3 {
        assert!(
            within(d_ecke[ch], b_ecke[ch]),
            "Kegel streut außerhalb seiner Blende: B {b_ecke:?} D {d_ecke:?}"
        );
    }

    // ── Frame E: temporaler Accumulator — der erste Frame übernimmt hart ──
    // Ohne gültige Vergangenheit (zuletzt ohne Accumulator gerendert)
    // muss das Raster exakt der frischen Injektion entsprechen: Reset
    // heißt harter Tausch, nicht Mischung gegen Müll.
    let mut frox_e = frox_d;
    frox_e.temporal = true;
    frox_e.alpha = 0.6;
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
        Some(frox_e),
    )
    .expect("Frame E (Akku-Reset)");
    let (_, _, _, gpu_e) = be.read_froxel_grid().expect("readback Foxel-Raster E");
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                let c = cpu_d.cell(x, y, z);
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                for ch in 0..4 {
                    assert!(
                        within(gpu_e[o + ch], c[ch]),
                        "Foxel E ({x},{y},{z}) Kanal {ch}: gpu {} cpu {} — Reset mischt statt zu übernehmen",
                        gpu_e[o + ch],
                        c[ch]
                    );
                }
            }
        }
    }

    // ── Frame F: Kegel aus, Akku an — der Schacht geistert nach ──
    // Die frische Injektion ist Frame B ohne Kegel; erwartet wird die
    // Mischung aus E (Kegel drin) und frisch mit alpha = 0.6 — der
    // Kegel bleibt als Rest zu 40 % stehen, Zug für Zug.
    let mut frox_f = frox_d;
    frox_f.spots = &[];
    frox_f.temporal = true;
    frox_f.alpha = 0.6;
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
        Some(frox_f),
    )
    .expect("Frame F (Akku mischt)");
    let expected_f = FroxelGrid::accumulated(&cpu_d, &cpu, 0.6);
    let (_, _, _, gpu_f) = be.read_froxel_grid().expect("readback Foxel-Raster F");
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                let c = expected_f.cell(x, y, z);
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                for ch in 0..4 {
                    assert!(
                        within(gpu_f[o + ch], c[ch]),
                        "Foxel F ({x},{y},{z}) Kanal {ch}: gpu {} cpu {} (prev {} fresh {})",
                        gpu_f[o + ch],
                        c[ch],
                        cpu_d.cell(x, y, z)[ch],
                        cpu.cell(x, y, z)[ch]
                    );
                }
            }
        }
    }
    // Der Geist muss real sein: ohne Accumulator wäre das Raster gleich
    // Frame B — die Differenz ist die nachgewogene Kegel-Energie.
    let mut ghost = 0.0f32;
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                ghost = ghost.max(expected_f.cell(x, y, z)[0] - cpu.cell(x, y, z)[0]);
            }
        }
    }
    assert!(
        ghost > 0.05,
        "Accumulator hält keinen Kegel zurück: {ghost}"
    );

    // Tap-für-Tap: der Marsch läuft durch das gemischte Raster.
    let hdr_f = be.read_hdr().expect("read_hdr F");
    for &(x, y) in &probe {
        let z = depth[(y * W + x) as usize];
        let surf = if z >= 1.0 {
            far
        } else {
            linear_depth(z, near, far)
        };
        let (sum, t) = expected_f.march(pixel_ndc(x, y), surf);
        let a = hdr_a.pixel(x, y);
        let p = hdr_f.pixel(x, y);
        for ch in 0..3 {
            let expected = a[ch] * t + sum[ch];
            assert!(
                within(p[ch], expected),
                "Marsch-Pixel F ({x},{y}) Kanal {ch}: gpu {} erwartet {expected} (T {t})",
                p[ch]
            );
        }
    }

    // ── Frame G: Accumulator aus — frische Injektion, kein Geist ──
    let mut frox_g = frox_f;
    frox_g.temporal = false;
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
        Some(frox_g),
    )
    .expect("Frame G (Akku aus)");
    let (_, _, _, gpu_g) = be.read_froxel_grid().expect("readback Foxel-Raster G");
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                let c = cpu.cell(x, y, z);
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                for ch in 0..4 {
                    assert!(
                        within(gpu_g[o + ch], c[ch]),
                        "Foxel G ({x},{y},{z}) Kanal {ch}: Accumulator aus, aber gpu {} cpu {}",
                        gpu_g[o + ch],
                        c[ch]
                    );
                }
            }
        }
    }

    // Opt-in Sichtbeleg: A | B | D nebeneinander (Nebel aus | an | Schacht).
    if let Ok(path) = std::env::var("RE_FROXEL_PNG") {
        let (aw, ah, a) = &a_rgba;
        let (_, _, b) = &b_rgba;
        let d_rgba = be.read_deferred_rgba().expect("readback D");
        let (_, _, d) = &d_rgba;
        let mut combo = image::RgbaImage::new(aw * 3 + 8, *ah);
        for y in 0..*ah {
            for x in 0..*aw {
                let i = ((y * aw + x) as usize) * 4;
                combo.put_pixel(x, y, image::Rgba([a[i], a[i + 1], a[i + 2], 255]));
                combo.put_pixel(x + aw + 4, y, image::Rgba([b[i], b[i + 1], b[i + 2], 255]));
                combo.put_pixel(
                    x + 2 * (aw + 4),
                    y,
                    image::Rgba([d[i], d[i + 1], d[i + 2], 255]),
                );
            }
        }
        combo.save(&path).expect("png");
        eprintln!("Sichtbeleg Nebel aus|an|Schacht -> {path}");
    }
}
