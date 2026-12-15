//! Beweis für M8 Animation Box-C-Folge: das GPU-Skinning des
//! DEFERRED-Pfads (Geometrie- und beide Schatten-Pässe teilen sich
//! `vs_geometry`) ist dieselbe Zug-fuer-Zug-Spiegelung des
//! CPU-Referenzkerns `re_world::pose::blend_bone`/`skin_vertex` wie
//! im Vorwärtspfad.
//!
//! Die Kamera steht gerade auf −Z, damit projizierte Pixelorte eine
//! geschlossene Formel haben (FoV-Tangens, Aspect 1) — erwartet wird
//! ausschließlich, was der CPU-Kern vorgerechnet, nie eine zweite
//! Implementierung.
//!
//! Tor 1: gehäutetes Viereck (Bone = +2 x) sitzt im Depth-Buffer an
//!   der neuen Stelle; die Bind-Position ist leer.
//! Tor 2: identischer Bone-Block (Identität, Gewicht 1) malt
//!   bitgleich wie `bones: None` — der n-Filter verändert nichts.
//! Tor 3: Vorwärts- und Deferred-Pfad häuten Zug um Zug an
//!   denselben Pixel — die beiden WGSL-Module sind textgleich.
//! Tor 4: der Schatten folgt der Häutung — in der Map steht an der
//!   gehäuteten Position Kern-Tiefe, an der Bind-Position Nichts.
//! Tor 5: Haut-Batch + Getrieben-Frame mischen nicht: der GDR-Zweig
//!   bleibt ohne Bone-Slots, also zeichnet der klassische Ast die
//!   Häutung trotzdem (ehrlicher Fallback, keine stille Bind-Pose).
//!
//! Läuft headless auf dem Pi und in der CI (Software-Adapter
//! llvmpipe); ohne Adapter wird übersprungen, nie gefälscht.

use re_core::id::SkeletonId;
use re_core::material::Material;
use re_core::mesh::{Mesh, Skin};
use re_render::{
    cascade_for_depth, fit_cascade, project_shadow, Camera, CascadeFit, CascadeSetup, GfxBackend,
    ToneCurve,
};
use re_wgpu::{
    DeferredBatch, DeferredHdr, DeferredShadow, GdrFrame, GdrInstance, WgpuBackend, LIGHT_DIR,
};
use re_world::pose::skin_vertex;

const SIZE: u32 = 128;

/// Kleine, feste Schatten-Konfiguration (wie tests/shadow.rs) —
/// groß genug für scharfe Sonden, klein genug für llvmpipe.
const SHADOW: DeferredShadow = DeferredShadow {
    map_size: 1024,
    cascades: 2,
    lambda: 0.6,
    range: 25.0,
    bias_constant: 0.0015,
    bias_slope: 0.006,
};

/// Viereck in der XY-Ebene, ganz an Gelenk 0 (Gewicht 1).
fn skinned_quad() -> Mesh {
    Mesh {
        name: "fahne".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: None,
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        skin: Some(Skin {
            skeleton: SkeletonId(1),
            joints: vec![[0u16, 0, 0, 0]; 4],
            weights: vec![[1.0f32, 0.0, 0.0, 0.0]; 4],
        }),
        ..Default::default()
    }
}

/// Kamera gerade aus +Z auf die XY-Ebene, Mitte zwischen Bind- und
/// Häut-Ort (beide in Reichweite der Projektionsformel unten).
fn cam_front() -> Camera {
    let mut c = Camera::perspective(
        glam::Vec3::new(1.5, 0.5, 4.0),
        glam::Vec3::new(1.5, 0.5, 0.0),
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        1.0,
    );
    c.clear_color = [0.02, 0.03, 0.05, 1.0];
    c
}

/// Geschlossene Ortho-Projektion der geraden Kamera: Welt-x/y →
/// Pixel (Zeile 0 = oben). Tiefe ist immer 4 (Ebene z = 0).
fn px(x: f32, y: f32) -> (u32, u32) {
    let tan = (std::f32::consts::FRAC_PI_3 * 0.5).tan(); // halbe FoE
    let ndc_x = (x - 1.5) / (4.0 * tan);
    let ndc_y = (y - 0.5) / (4.0 * tan);
    (
        ((ndc_x * 0.5 + 0.5) * SIZE as f32).clamp(1.0, SIZE as f32 - 2.0) as u32,
        ((1.0 - (ndc_y * 0.5 + 0.5)) * SIZE as f32).clamp(1.0, SIZE as f32 - 2.0) as u32,
    )
}

/// Kleinster Depth-Wert im 3×3-Fenster um (x, y) — Geometrie < 1,
/// leere Luft = Clear 1.0.
fn depth_at(depth: &[f32], x: u32, y: u32) -> f32 {
    let mut best = f32::MAX;
    for dy in 0..3 {
        for dx in 0..3 {
            let xx = x.saturating_sub(1) + dx;
            let yy = y.saturating_sub(1) + dy;
            best = best.min(depth[(yy * SIZE + xx) as usize]);
        }
    }
    best
}

fn is_ink(p: (u8, u8, u8)) -> bool {
    p.0.saturating_sub(p.2) > 40 && p.0 > 60
}

fn ink(img: &[u8], x: u32, y: u32) -> (u8, u8, u8) {
    let mut best = (0u8, 0u8, 0u8);
    for dy in 0..3 {
        for dx in 0..3 {
            let xx = x.saturating_sub(1) + dx;
            let yy = y.saturating_sub(1) + dy;
            let i = ((yy * SIZE + xx) as usize) * 4;
            if img[i] > best.0 {
                best = (img[i], img[i + 1], img[i + 2]);
            }
        }
    }
    best
}

/// Deferred-Rahmen: ein Batch mit optionalen Bones, optionalem
/// Schatten und optionalem Getrieben-Frame; liefert den Depth-Kanal.
fn render_depth(bones: Option<&[glam::Mat4]>, shadow: bool, gdr: Option<&GdrFrame>) -> Vec<f32> {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlägt fehl");
    be.resize(SIZE, SIZE);
    let mesh = skinned_quad();
    let batches = [DeferredBatch {
        mesh: &mesh,
        world: glam::Mat4::IDENTITY,
        albedo: [0.85, 0.15, 0.15],
        metallic: 0.0,
        roughness: 0.6,
        material_id: 2,
        bones,
    }];
    let hdr = DeferredHdr {
        exposure: 1.0,
        light_intensity: 1.0,
        curve: ToneCurve::Aces,
    };
    be.render_deferred(
        &cam_front(),
        &batches,
        hdr,
        &[],
        None,
        if shadow { Some(SHADOW) } else { None },
        None,
        None,
        gdr,
        None,
        None,
    )
    .expect("render_deferred");
    be.read_deferred_depth().expect("read_deferred_depth")
}

#[test]
fn deferred_haeutet_an_den_vorausgerechneten_ort() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    drop(be);
    let bones = [glam::Mat4::from_translation(glam::Vec3::new(2.0, 0.0, 0.0))];
    let depth = render_depth(Some(&bones), false, None);
    // CPU-Referenz: Mitte des Vierecks durch genau den Kern.
    let moved = skin_vertex([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0], &bones, [0.5, 0.5, 0.0]);
    assert!((moved[0] - 2.5).abs() < 1e-5 && (moved[1] - 0.5).abs() < 1e-5);
    let dort = px(moved[0], moved[1]);
    assert!(
        depth_at(&depth, dort.0, dort.1) < 0.999,
        "gehäutetes Viereck fehlt im Depth bei {dort:?}"
    );
    let hier = px(0.5, 0.5);
    assert!(
        depth_at(&depth, hier.0, hier.1) >= 0.999,
        "Bind-Position immer noch bemalt bei {hier:?}"
    );
}

#[test]
fn identitaets_bone_malt_bitgleich_wie_none() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    drop(be);
    let bones = [glam::Mat4::IDENTITY];
    let mit = render_depth(Some(&bones), false, None);
    let ohne = render_depth(None, false, None);
    assert_eq!(mit, ohne, "Identitäts-Block verändert das Bild");
    // Und die Bind-Position steht tatsächlich da (kein Schwarz-in-Schwarz).
    let hier = px(0.5, 0.5);
    assert!(depth_at(&ohne, hier.0, hier.1) < 0.999, "Bind-Raute fehlt");
}

#[test]
fn vorwaerts_und_deferred_haeuten_an_denselben_pixel() {
    let mut probe = WgpuBackend::new();
    if probe.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    drop(probe);
    let bones = [glam::Mat4::from_translation(glam::Vec3::new(2.0, 0.0, 0.0))];
    let mesh = skinned_quad();
    let mat = Material {
        name: "rot".into(),
        base_color: [0.85, 0.15, 0.15, 1.0],
        ..Default::default()
    };

    // Vorwärtspfad.
    let mut fw = WgpuBackend::new();
    assert!(fw.init().is_ok());
    fw.resize(SIZE, SIZE);
    let batches = [re_render::DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: Some(&bones),
        terrain: false,
    }];
    fw.render(&cam_front(), &batches).expect("forward render");
    let (_w, _h, img) = fw.readback_rgba().expect("readback");

    // Deferred-Pfad.
    let depth = render_depth(Some(&bones), false, None);

    let dort = px(2.5, 0.5);
    let hier = px(0.5, 0.5);
    assert!(
        is_ink(ink(&img, dort.0, dort.1)),
        "Vorwärts: Häutung fehlt bei {dort:?}"
    );
    assert!(
        !is_ink(ink(&img, hier.0, hier.1)),
        "Vorwärts: Bind-Position noch bemalt"
    );
    assert!(
        depth_at(&depth, dort.0, dort.1) < 0.999,
        "Deferred: Häutung fehlt bei {dort:?} — die Module driften"
    );
    assert!(
        depth_at(&depth, hier.0, hier.1) >= 0.999,
        "Deferred: Bind-Position noch bemalt — die Module driften"
    );
}

#[test]
fn der_schatten_folgt_der_haeutung() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(SIZE, SIZE);
    let mesh = skinned_quad();
    let bones = [glam::Mat4::from_translation(glam::Vec3::new(2.0, 0.0, 0.0))];
    let batches = [DeferredBatch {
        mesh: &mesh,
        world: glam::Mat4::IDENTITY,
        albedo: [0.85, 0.15, 0.15],
        metallic: 0.0,
        roughness: 0.6,
        material_id: 2,
        bones: Some(&bones),
    }];
    let hdr = DeferredHdr {
        exposure: 1.0,
        light_intensity: 1.0,
        curve: ToneCurve::Aces,
    };
    let cam = cam_front();
    be.render_deferred(
        &cam,
        &batches,
        hdr,
        &[],
        None,
        Some(SHADOW),
        None,
        None,
        None,
        None,
        None,
    )
    .expect("Deferred-Frame mit Schatten");

    // Dieselben Kern-Aufrufe, die render() pro Frame tat (tests/shadow.rs).
    let (near, far) = cam.depth_range().expect("Perspektive");
    let setup = CascadeSetup::new(SHADOW.cascades, near, far.min(SHADOW.range), SHADOW.lambda);
    let bounds = setup.boundaries();
    let fall = -glam::Vec3::from(LIGHT_DIR).normalize();
    let fits: Vec<CascadeFit> = setup
        .cascade_ranges()
        .iter()
        .map(|&r| fit_cascade(r, &cam.view, &cam.proj, fall, SHADOW.map_size, true))
        .collect();
    let maps: Vec<Vec<f32>> = (0..SHADOW.cascades)
        .map(|c| be.read_deferred_shadow_map(c).expect("Shadow-Map").1)
        .collect();
    let probe_map = |p: glam::Vec3| -> (usize, f32, f32) {
        let d = -(cam.view.transform_point3(p)).z;
        let c = cascade_for_depth(&bounds, d).expect("Sonde in Reichweite");
        let q = project_shadow(&fits[c], p);
        let s = SHADOW.map_size as usize;
        let tx = (q[0] * s as f32 - 0.5).round().clamp(0.0, s as f32 - 1.0) as usize;
        let ty = (q[1] * s as f32 - 0.5).round().clamp(0.0, s as f32 - 1.0) as usize;
        (c, q[2], maps[c][ty * s + tx])
    };
    // Gehäutete Mitte: die Map muss die Kern-Tiefe des Vierecks
    // tragen (derselbe Toleranzrahmen wie tests/shadow.rs).
    let (c_m, want_m, got_m) = probe_map(glam::Vec3::new(2.5, 0.5, 0.0));
    assert!(
        (want_m - got_m).abs() <= 5e-3,
        "Schattenhäutung fehlt in Kaskade {c_m}: {got_m} vs analytisch {want_m}"
    );
    // Bind-Mitte: nach der Häutung zeichnet dort nichts mehr — die
    // Map bleibt beim Clear-Wert.
    let (c_b, _, got_b) = probe_map(glam::Vec3::new(0.5, 0.5, 0.0));
    assert!(
        got_b >= 0.999,
        "Schatten malt noch an die Bind-Position (Kaskade {c_b})"
    );
}

#[test]
fn haut_batch_erzwingt_den_klassischen_ast() {
    let mut check = WgpuBackend::new();
    if check.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    drop(check);
    let bones = [glam::Mat4::from_translation(glam::Vec3::new(2.0, 0.0, 0.0))];
    let mesh = skinned_quad();
    // Getrieben-Frame mit demselben Mesh — ohne den Fallback würde
    // die Bone-Slot-lose Instanz-Tabelle stumm in Bind-Position
    // zeichnen.
    let meshes = [&mesh];
    let instances = [GdrInstance {
        world: glam::Mat4::IDENTITY,
        albedo: [0.85, 0.15, 0.15, 0.0],
        params: [0.6, 2.0 / 255.0, 0.0, 0.0],
        mesh: 0,
    }];
    let gdr = GdrFrame::new(&meshes, &instances);
    let depth = render_depth(Some(&bones), false, Some(&gdr));
    let dort = px(2.5, 0.5);
    let hier = px(0.5, 0.5);
    assert!(
        depth_at(&depth, dort.0, dort.1) < 0.999,
        "Getriebener Modus hat die Häutung verschluckt"
    );
    assert!(
        depth_at(&depth, hier.0, hier.1) >= 0.999,
        "stille Bind-Pose statt klassischem Ast"
    );
}
