//! Szenen-Viewport (M8 Editor-Häutung): Projekt-Inhalte werden Batches.
//!
//! Der Editor-Viewport streamte bisher nur Terrain und HLOD-Quads — das
//! geladene Projekt (Import, Outliner, Szene-Panel) erreichte ihn als
//! Geometrie nie, nur als Drahtgitter-Overlay. Diese Box schließt die
//! Lücke: dieselbe Traversal, die `re-demo` für den Offline-Pfad nutzt,
//! liefert dem Viewport `DrawBatch`-Liste aus dem Projekt — statisch,
//! als TileMap-Zellen und, mit Häut-Bindung, geglättet über die
//! Bone-Matrizen aus [`AnimDoc::bones`](crate::anim::AnimDoc::bones)
//! (Zug um Zug der `PoseSystem`-Referenz aus M8 Box B).
//!
//! Parität: Die Bone-Tabelle kommt unverändert aus dem CPU-Kern; was
//! der Viewport häutet, ist exakt das, was `re_world::pose` vorgibt.
//! Ohne Bind-Tabelle bleiben gehäutete Knoten in der Bund-Pose — der
//! `bones: None`-Ast des Shaders ist bitgleich zum Weg vor Box B.

use std::collections::BTreeMap;

use glam::{Mat4, Vec3};
use re_core::id::SkeletonId;
use re_core::material::Material;
use re_core::project::Project;
use re_core::scene::NodeKind;
use re_render::DrawBatch;

/// Obergrenze an Bone-Matrizen pro Batch — spiegelt das Uniform-Limit
/// der GPU-Pipeline (`re_wgpu::MAX_BONES`). Ein Tor vergleicht beide
/// Zahlen, damit die Klemme hier nie hinter dem Shader zurückfällt.
pub const MAX_BONES: usize = 64;

/// Bone-Matrizen pro Skelett, wie der Viewport sie häutend anwendet.
pub type BoneTable = BTreeMap<SkeletonId, Vec<Mat4>>;

/// Projekt-Szene → Batch-Liste.
///
/// * `fallback` — Material für Knoten ohne eigenen Verweis.
/// * `bones` — Bind-Tabelle des Viewports: ein Mesh mit `skin` wird
///   gehäutet, sobald sein Skelett in der Tabelle steht; sonst bleibt
///   es in der Bund-Pose (`bones: None`, klassischer Ast).
///
/// Unsichtbare Knoten fehlen; TileMap-Zellen expandieren wie im
/// Offline-Pfad (`re-demo::gather`). Die Batches borgen Mesh und
/// Material aus dem Projekt — die Lebenszeit folgt dem Rahmen.
pub fn scene_batches<'a>(
    project: &'a Project,
    fallback: &'a Material,
    bones: Option<&'a BoneTable>,
) -> Vec<DrawBatch<'a>> {
    let lib = &project.library;
    let mut batches: Vec<DrawBatch<'a>> = Vec::new();

    let skin_for = |mesh: &re_core::mesh::Mesh| -> Option<&'a [Mat4]> {
        let skin = mesh.skin.as_ref()?;
        let table = bones?;
        let raw = table.get(&skin.skeleton)?;
        // Das Uniform-Limit klemmt; Gelenke dahinter bleiben in der
        // Bund-Pose (dokumentierte Grenze, wie im Deferred-Pfad).
        Some(&raw[..raw.len().min(MAX_BONES)])
    };

    let mut push = |mesh: &'a re_core::mesh::Mesh, material: &'a Material, world: Mat4| {
        batches.push(DrawBatch {
            mesh,
            material,
            world,
            sprite: None,
            cell: None,
            bones: skin_for(mesh),
        });
    };

    project.scene.walk(|id, node| {
        if !node.visible {
            return;
        }
        let world = project.scene.world_transform(id).to_mat4();
        match &node.kind {
            NodeKind::MeshInstance { mesh, material, .. } => {
                if let Some(m) = lib.meshes.get(mesh) {
                    let mat = material
                        .as_ref()
                        .and_then(|mid| lib.materials.get(mid))
                        .unwrap_or(fallback);
                    push(m, mat, world);
                }
            }
            NodeKind::TileMapInstance { tilemap } => {
                let Some(tm) = lib.tilemaps.get(tilemap) else {
                    return;
                };
                let Some(ts) = lib.tilesets.get(&tm.tileset) else {
                    return;
                };
                for cell in &tm.cells {
                    let Some(tile) = ts.tiles.get(cell.tile as usize) else {
                        continue;
                    };
                    let Some(m) = lib.meshes.get(&tile.mesh) else {
                        continue;
                    };
                    let mat = tile
                        .material
                        .as_ref()
                        .and_then(|mid| lib.materials.get(mid))
                        .unwrap_or(fallback);
                    let cell_world =
                        world * ts.cell_transform(cell.x, cell.z).to_mat4() * tile.offset.to_mat4();
                    push(m, mat, cell_world);
                }
            }
            _ => {}
        }
    });

    batches
}

/// Grobe Welt-Hülle der Szenen-Batches (Kamera-Einstellhilfe, wie der
/// Offline-Pfad sie nutzt); `None` ohne jegliche Positionen.
pub fn scene_bounds(batches: &[DrawBatch<'_>]) -> Option<(Vec3, Vec3)> {
    let mut mn = Vec3::splat(f32::MAX);
    let mut mx = Vec3::splat(f32::MIN);
    for b in batches {
        for p in &b.mesh.positions {
            let q = b.world.transform_point3(Vec3::from_array(*p));
            mn = mn.min(q);
            mx = mx.max(q);
        }
    }
    if mn.x > mx.x {
        None
    } else {
        Some((mn, mx))
    }
}

// ── Tore ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use re_core::id::MeshId;
    use re_core::mesh::{Mesh, Skin};
    use re_core::scene::{Node, NodeKind};
    use re_core::skeleton::Skeleton;
    use re_core::transform::Transform;
    use re_world::pose::PoseSystem;

    /// Minimal-Skelett: Wurzel + ein Gelenk mit x-Abstand.
    fn two_bone_skel() -> Skeleton {
        let mut skel = Skeleton::new("versuch");
        skel.add_joint("root", None, Transform::default());
        skel.add_joint(
            "arm",
            Some(0),
            Transform {
                translation: [0.4, 0.0, 0.0],
                ..Transform::default()
            },
        );
        skel
    }

    /// Viereck in der XY-Ebene, vollständig an Gelenk 0 gehäutet.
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
            indices: Some(vec![0, 1, 2, 0, 2, 3]),
            skin: Some(Skin {
                skeleton: SkeletonId(7),
                joints: vec![[0u16, 0, 0, 0]; 4],
                weights: vec![[1.0f32, 0.0, 0.0, 0.0]; 4],
            }),
            ..Default::default()
        }
    }

    fn flagged_project(visible: bool) -> Project {
        let mut p = Project::new("szenen-tor");
        p.library.meshes.insert(MeshId(1), flagged());
        p.scene.insert(
            None,
            Node {
                name: "flagge".into(),
                visible,
                kind: NodeKind::MeshInstance {
                    mesh: MeshId(1),
                    material: None,
                    skeleton_node: None,
                },
                ..Default::default()
            },
        );
        p
    }

    fn mesh_node(name: &str, mesh: MeshId) -> Node {
        Node {
            name: name.into(),
            visible: true,
            kind: NodeKind::MeshInstance {
                mesh,
                material: None,
                skeleton_node: None,
            },
            ..Default::default()
        }
    }

    #[test]
    fn unsichtbare_knoten_fehlen_in_der_batch_liste() {
        let fallback = Material::default();
        let sichtbar = flagged_project(true);
        let batches = scene_batches(&sichtbar, &fallback, None);
        assert_eq!(batches.len(), 1, "ein sichtbarer Knoten, ein Batch");
        assert_eq!(batches[0].mesh.name, "flagge");
        assert!(
            batches[0].bones.is_none(),
            "ohne Tabelle bleibt die Bund-Pose"
        );
        let versteckt = flagged_project(false);
        let batches = scene_batches(&versteckt, &fallback, None);
        assert!(batches.is_empty(), "unsichtbar wird nicht gemalt");
    }

    #[test]
    fn haut_tabelle_spiegelt_den_pose_system_weg() {
        let fallback = Material::default();
        let project = flagged_project(true);
        let skel = two_bone_skel();
        // Pose mit Drehung um die Wurzel — der Kernweg aus Box B.
        let mut pose = re_core::anim::Pose::bind(&skel);
        let q = glam::Quat::from_rotation_z(0.3).to_array();
        pose.local[0].rotation = q;
        let expected = PoseSystem::bone_matrices(&skel, &pose);
        let mut table = BoneTable::new();
        table.insert(SkeletonId(7), expected.clone());
        let batches = scene_batches(&project, &fallback, Some(&table));
        let got = batches[0].bones.expect("Bind-Tabelle häutet");
        assert_eq!(got.len(), expected.len());
        for (a, b) in got.iter().zip(&expected) {
            assert_eq!(a.to_cols_array_2d(), b.to_cols_array_2d());
        }
    }

    #[test]
    fn gelenke_jenseits_des_limits_klemmen() {
        let fallback = Material::default();
        let project = flagged_project(true);
        let many = vec![Mat4::IDENTITY; MAX_BONES + 10];
        let mut table = BoneTable::new();
        table.insert(SkeletonId(7), many);
        let batches = scene_batches(&project, &fallback, Some(&table));
        assert_eq!(batches[0].bones.expect("geklemmte Haut").len(), MAX_BONES);
    }

    #[test]
    fn fremdes_skelett_bleibt_ungehäutet() {
        let fallback = Material::default();
        let project = flagged_project(true);
        let mut table = BoneTable::new();
        table.insert(SkeletonId(99), vec![Mat4::IDENTITY]);
        let batches = scene_batches(&project, &fallback, Some(&table));
        assert!(batches[0].bones.is_none());
    }

    #[test]
    fn bounds_umfassen_den_knotenraum() {
        let fallback = Material::default();
        let mut project = Project::new("huelle");
        project
            .library
            .meshes
            .insert(MeshId(2), re_core::primitives::cube(2.0, 2.0, 2.0));
        project.scene.insert(None, mesh_node("kiste", MeshId(2)));
        let batches = scene_batches(&project, &fallback, None);
        assert_eq!(batches.len(), 1);
        let (mn, mx) = scene_bounds(&batches).expect("Würfel hat Positionen");
        assert_eq!(mn, Vec3::splat(-1.0));
        assert_eq!(mx, Vec3::splat(1.0));
    }
}
