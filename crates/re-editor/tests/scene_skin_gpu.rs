//! Beweis für M8 Editor-Häutung: der Weg Projekt → `scene_batches` →
//! GPU ist dieselbe Zug-um-Zug-Spiegelung des CPU-Kerns wie der
//! Skin-Pfad aus Box B — nur eben aus echten Projektdaten.
//!
//! Die Szene ist wieder analytisch: orthografische Kamera von vorn,
//! Viereck in der XY-Ebene, ein Gelenk, Bone = 90°-Drehung um Z.
//!
//! Tor 1: mit Bind-Tabelle liegt das gehäutete Viereck in Quadrant II,
//!   der Bund-Ort (Quadrant I) bleibt leer.
//! Tor 2: ohne Tabelle (reine Bund-Pose) malt derselbe Projekt-Stand
//!   am Bund-Ort — der `bones: None`-Ast bleibt bitgleich zu Box B.
//! Tor 3: zwei Frames bitidentisch (Determinismus des Viewport-Tons).
//! Tor 4: Die Klemm-Grenze des Viewports ist die des Shaders
//!   (`scene_view::MAX_BONES == re_wgpu::MAX_BONES`).
//!
//! Läuft headless auf dem Pi und in der CI (Software-Adapter
//! llvmpipe); ohne Adapter wird übersprungen, nie gefälscht.

use re_core::id::{MeshId, SkeletonId};
use re_core::material::Material;
use re_core::mesh::{Mesh, Skin};
use re_core::project::Project;
use re_core::scene::{Node, NodeKind};
use re_core::skeleton::Skeleton;
use re_core::transform::Transform;
use re_editor::scene_view::{scene_batches, BoneTable, MAX_BONES};
use re_render::{Camera, GfxBackend};
use re_wgpu::WgpuBackend;
use re_world::pose::{skin_vertex, PoseSystem};

const SIZE: u32 = 128;

/// Viereck in der XY-Ebene, häutend komplett an Gelenk 0.
fn flagged() -> Mesh {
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

fn rotiertes_projekt() -> (Project, Skeleton) {
    let mut skel = Skeleton::new("figur");
    skel.add_joint("root", None, Transform::default());
    skel.add_joint(
        "arm",
        Some(0),
        Transform {
            translation: [0.4, 0.0, 0.0],
            ..Transform::default()
        },
    );
    let mut p = Project::new("viewport-haut");
    p.library.meshes.insert(MeshId(1), flagged());
    p.library.skeletons.insert(SkeletonId(1), skel.clone());
    p.scene.insert(
        None,
        Node {
            name: "flagge".into(),
            visible: true,
            kind: NodeKind::MeshInstance {
                mesh: MeshId(1),
                material: None,
                skeleton_node: None,
            },
            ..Default::default()
        },
    );
    (p, skel)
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
    let u = (x - (0.5 - 1.0)) / 2.0;
    let v = (y - (0.5 - 1.0)) / 2.0;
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

fn render_scene(bones: Option<&BoneTable>) -> (u32, u32, Vec<u8>) {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlägt fehl");
    be.resize(SIZE, SIZE);
    let mat = Material {
        name: "rot".into(),
        base_color: [0.85, 0.15, 0.15, 1.0],
        ..Default::default()
    };
    let (project, _) = rotiertes_projekt();
    let batches = scene_batches(&project, &mat, bones);
    assert_eq!(batches.len(), 1, "ein Knoten, ein Batch");
    be.render(&cam_front(), &batches).expect("render");
    be.readback_rgba().expect("readback")
}

fn gpu_da() -> bool {
    let mut be = WgpuBackend::new();
    let ok = be.init().is_ok();
    if !ok {
        eprintln!("kein Adapter — Test uebersprungen");
    }
    ok
}

#[test]
fn viewport_häutet_an_den_vorausgerechneten_ort() {
    if !gpu_da() {
        return;
    }
    // Pose: 90°-Drehung an der Wurzel — der Kernweg aus Box B.
    let (project, skel) = rotiertes_projekt();
    let mut pose = re_core::anim::Pose::bind(&skel);
    pose.local[0].rotation = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_2).to_array();
    let bones = PoseSystem::bone_matrices(&skel, &pose);
    let mut table = BoneTable::new();
    table.insert(SkeletonId(1), bones.clone());

    let neutral = Material::default();
    let batches = scene_batches(&project, &neutral, Some(&table));
    assert_eq!(
        batches[0].bones.expect("Bind-Tabelle häutet").len(),
        bones.len()
    );

    let (w, _h, img) = render_scene(Some(&table));
    // CPU-Referenz: Ecken durch genau den Kern, den die WGSL-Seite spiegelt.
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
    for (c, p) in corners.iter().zip(&got) {
        assert!(
            (p[0] + c[1]).abs() < 1e-5 && (p[1] - c[0]).abs() < 1e-5,
            "Kern dreht falsch"
        );
    }
    // Innenpunkt des gehäuteten Vierecks: Quadrant II.
    let inside = px(-0.5, 0.5);
    assert!(
        is_ink(ink(&img, w, inside.0, inside.1)),
        "gehäutetes Viereck fehlt bei {:?}",
        inside
    );
    // Bund-Ort (Quadrant I) muss leer sein.
    let old = px(0.5, 0.5);
    assert!(
        !is_ink(ink(&img, w, old.0, old.1)),
        "Bund-Ort noch bemalt bei {:?}",
        old
    );
}

#[test]
fn bund_pose_ohne_tabelle_malt_an_der_bind_position() {
    if !gpu_da() {
        return;
    }
    let (w, _h, img) = render_scene(None);
    let old = px(0.5, 0.5);
    assert!(
        is_ink(ink(&img, w, old.0, old.1)),
        "Bund-Pose fehlt am Bind-Ort bei {:?}",
        old
    );
    let frei = px(-0.5, 0.5);
    assert!(
        !is_ink(ink(&img, w, frei.0, frei.1)),
        "Quadrant II ist in der Bund-Pose nicht bemalt"
    );
}

#[test]
fn zwei_frames_bitidentisch() {
    if !gpu_da() {
        return;
    }
    let (_project, skel) = rotiertes_projekt();
    let mut pose = re_core::anim::Pose::bind(&skel);
    pose.local[0].rotation = glam::Quat::from_rotation_z(0.7).to_array();
    let mut table = BoneTable::new();
    table.insert(SkeletonId(1), PoseSystem::bone_matrices(&skel, &pose));
    let (_w1, _h1, a) = render_scene(Some(&table));
    let (_w2, _h2, b) = render_scene(Some(&table));
    assert_eq!(a, b, "der Viewport-Ton ist nicht deterministisch");
}

#[test]
fn klemmgrenze_ist_die_des_shaders() {
    assert_eq!(
        MAX_BONES,
        re_wgpu::MAX_BONES,
        "Viewport-Klemme und Uniform-Limit dürfen nie auseinanderlaufen"
    );
}
