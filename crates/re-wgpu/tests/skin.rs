//! Beweis für M8 Animation Box B: das GPU-Linear-Blend-Skinning des
//! Vorwärtspfads ist die Zug-fuer-Zug-Spiegelung des CPU-Referenz-
//! kerns `re_world::pose::blend_bone`/`skin_vertex`.
//!
//! Die Szene ist bewusst analytisch: orthografische Kamera, ein
//! Viereck in der XY-Ebene, Bone-Matrizen nur aus Rotation/
//! Translation — die erwarteten Pixelorte rechnet der Test selbst
//! mit dem CPU-Kern, nicht mit einer zweiten Implementierung.
//!
//! Tor 1: Bone = 90°-Drehung — das Viereck liegt gehäutet in
//!   Quadrant II, Quadrant I (Bind-Ort) bleibt leer.
//! Tor 2: dieselbe Szene ohne Bones (n=0-Block) — Bild liegt an der
//!   Bind-Position (Identitäts-Pfad bitgleich zum Weg vor Box B).
//! Tor 3: Zwei-Gelenk-Mischung 0.5/0.5 — der CPU-Referenzkern sagt
//!   den gemischten Ort voraus, die GPU malt genau dort.
//! Tor 4: zwei Frames bitidentisch (Determinismus des Hauttons).
//!
//! Läuft headless auf dem Pi und in der CI (Software-Adapter
//! llvmpipe); ohne Adapter wird übersprungen, nie gefälscht.

use re_core::id::SkeletonId;
use re_core::material::Material;
use re_core::mesh::{Mesh, Skin};
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;
use re_world::pose::{blend_bone, skin_vertex};

const SIZE: u32 = 128;

/// Einheits-Viereck in der XY-Ebene, Front +Z, Haut komplett an
/// Gelenk 0 (Gewicht 1).
fn skinned_quad() -> Mesh {
    Mesh {
        name: "flagge".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        skin: Some(Skin {
            skeleton: SkeletonId(1),
            joints: vec![[0u16, 0, 0, 0]; 4],
            weights: vec![[1.0f32, 0.0, 0.0, 0.0]; 4],
        }),
        ..Default::default()
    }
}

/// Ortho-Kamera gerade von vorn: Welt-x/y == Bildschirm-x/y.
fn cam_front() -> Camera {
    let mut c = Camera::orthographic(
        glam::Vec3::new(0.5, 0.5, 5.0),
        glam::Vec3::new(0.5, 0.5, 0.0),
        glam::Vec3::Y,
        2.0,
        1.0,
    );
    c.clear_color = [0.02, 0.03, 0.05, 1.0];
    c
}

/// Ortho-Abbildung Welt-(x,y) → Pixel (Zeile 0 = oben), Höhe 2.0,
/// zentriert auf (0.5, 0.5).
fn px(x: f32, y: f32) -> (u32, u32) {
    let u = (x - (0.5 - 1.0)) / 2.0; // 0..1 von links
    let v = (y - (0.5 - 1.0)) / 2.0; // 0..1 von unten
    (
        (u * SIZE as f32).clamp(1.0, SIZE as f32 - 2.0) as u32,
        ((1.0 - v) * SIZE as f32).clamp(1.0, SIZE as f32 - 2.0) as u32,
    )
}

fn ink(img: &[u8], w: u32, x: u32, y: u32) -> (u8, u8, u8) {
    let i = ((y * w + x) as usize) * 4;
    (img[i], img[i + 1], img[i + 2])
}

/// Farbtupfer-Test: deutlich rot-töniger als der Clear-Hintergrund?
fn is_ink(p: (u8, u8, u8)) -> bool {
    p.0.saturating_sub(p.2) > 40 && p.0 > 60
}

fn render_scene(bones: Option<&[glam::Mat4]>) -> (u32, u32, Vec<u8>) {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlägt fehl");
    be.resize(SIZE, SIZE);
    let mesh = skinned_quad();
    let mat = Material {
        name: "rot".into(),
        base_color: [0.85, 0.15, 0.15, 1.0],
        ..Default::default()
    };
    let batches = [DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones,
        terrain: false,
    }];
    be.render(&cam_front(), &batches).expect("render");
    be.readback_rgba().expect("readback")
}

#[test]
fn gpu_haeutet_drehung_an_den_vorausgerechneten_ort() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    drop(be);
    let rot90 = glam::Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let bones = [rot90];
    let (w, _h, img) = render_scene(Some(&bones));

    // CPU-Referenz: Ecken des Vierecks durch genau den Kern, den die
    // WGSL-Seite spiegelt.
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    let got: Vec<[f32; 3]> = corners
        .iter()
        .map(|c| {
            skin_vertex(
                [0, 0, 0, 0],
                [1.0, 0.0, 0.0, 0.0],
                &bones,
                [c[0], c[1], 0.0],
            )
        })
        .collect();
    // Drehung um Z: (x,y) → (-y,x) — Kern und Analyse müssen sich einig sein.
    for (c, p) in corners.iter().zip(&got) {
        assert!(
            (p[0] + c[1]).abs() < 1e-5 && (p[1] - c[0]).abs() < 1e-5,
            "Kern dreht falsch"
        );
    }
    // Innenpunkt des gehäuteten Vierecks: (x,y) ∈ Quadrant II.
    let inside = px(-0.5, 0.5);
    assert!(
        is_ink(ink(&img, w, inside.0, inside.1)),
        "gehäutetes Viereck fehlt bei {:?}",
        inside
    );
    // Bind-Ort (Quadrant I) muss leer sein.
    let old = px(0.5, 0.5);
    assert!(
        !is_ink(ink(&img, w, old.0, old.1)),
        "Bind-Position noch bemalt bei {:?}",
        old
    );
}

#[test]
fn ohne_bones_bleibt_die_bind_position() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    drop(be);
    let (w, _h, img) = render_scene(None);
    let here = px(0.5, 0.5);
    assert!(is_ink(ink(&img, w, here.0, here.1)), "Bind-Raute fehlt");
    let dort = px(-0.5, 0.5);
    assert!(!is_ink(ink(&img, w, dort.0, dort.1)), "trotz n=0 gehäutet");
}

#[test]
fn zwei_gelenke_mischen_wie_der_cpu_kern() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    drop(be);
    // Gelenk 0: Identität; Gelenk 1: +0.5 in y.
    let bones = [
        glam::Mat4::IDENTITY,
        glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.5, 0.0)),
    ];
    let joints = [0u16, 1, 0, 0];
    let weights = [0.5f32, 0.5, 0.0, 0.0];
    let mesh = Mesh {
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
            joints: vec![joints; 4],
            weights: vec![weights; 4],
        }),
        ..Default::default()
    };
    let mat = Material {
        name: "rot".into(),
        base_color: [0.85, 0.15, 0.15, 1.0],
        ..Default::default()
    };
    // Eigenen Backend-Aufbau wie render_scene, mit diesem Mesh.
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok());
    be.resize(SIZE, SIZE);
    let batches = [DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: Some(&bones),
        terrain: false,
    }];
    be.render(&cam_front(), &batches).expect("render");
    let (w, _h, img) = be.readback_rgba().expect("readback");

    // Referenzkern: 0.5·I + 0.5·T(0,0.5,0) → Probe (0.5,0.15) liegt
    // nach Mischung bei (0.5,0.4): unterhalb der Mischkante? — der
    // Vertex 0 sitzt bei (0,0.25) (Gewichtsmittel der Translation),
    // das Viereck wandert also als Ganzes um +0.25 in y.
    let probe = skin_vertex(joints, weights, &bones, [0.5, 0.15, 0.0]);
    assert!((probe[1] - 0.4).abs() < 1e-5, "Mischkern: {probe:?}");
    let dort = px(probe[0], probe[1]);
    assert!(
        is_ink(ink(&img, w, dort.0, dort.1)),
        "Mischbild fehlt bei {dort:?}"
    );
    let alt = px(0.5, 0.15);
    assert!(
        !is_ink(ink(&img, w, alt.0, alt.1)),
        "ungehäutete Position noch bemalt"
    );
}

#[test]
fn zwei_frames_bitidentisch() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    drop(be);
    let rot90 = glam::Mat4::from_rotation_z(std::f32::consts::FRAC_PI_2);
    let bones = [rot90];
    let a = render_scene(Some(&bones));
    let b = render_scene(Some(&bones));
    assert_eq!(a, b, "Haut-Takt nicht deterministisch");
}

/// Der Kern filtert Gelenke jenseits der übergebenen Liste — die GPU
/// spiegelt das über das `n`-Feld. Reine CPU-Behauptung als Anker
/// für die Shader-Ausfilterung (Tor 3 nutzt nur gültige Indizes).
#[test]
fn referenzkern_filtert_wie_abgesprochen() {
    let bones = [glam::Mat4::IDENTITY];
    let m = blend_bone([0, 7, 0, 0], [0.5, 0.5, 0.0, 0.0], &bones);
    // Gelenk 7 existiert nicht → zählt nicht; bleibt 0.5·I als Summe.
    assert_eq!(m, glam::Mat4::IDENTITY * 0.5);
}
