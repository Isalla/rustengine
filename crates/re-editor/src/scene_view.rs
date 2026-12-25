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
            terrain: false,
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

// ── Box Z: Pixel-Kern (Durchklick-Picking + Gizmo-Grundlage) ──────────
//
// Reine CPU-Referenz (Paritaets-Doktrin): Die Fenster-Ereignisschleife
// und die `level.gizmo.*`-Werkzeuge rufen GENAU diese Funktionen auf —
// was die Agentin per Pixel sagt, tut die Maus haargenau.

use crate::EditorCamera;

/// Blickrichtung (normalisiert) durch einen Viewport-Pixel — dieselbe
/// Mathematik wie [`EditorCamera::camera`]: vertikaler Oeffnungswinkel
/// der Kamera (`fov`, sonst [`crate::FOV_EDITOR`]), Seitenverhaeltnis Breite/Hoehe,
/// Pixel von oben links.
/// Die Basis folgt exakt der `look_at`-Konstruktion der Renderkamera
/// (`rechts = vor x Y`, `hoch = rechts x vor`), damit trifft, was man
/// sieht. `None` bei leerer Flaeche oder entarteter Richtung.
pub fn pixel_strahl(
    cam: &EditorCamera,
    breite: f32,
    hoehe: f32,
    px: f32,
    py: f32,
) -> Option<[f32; 3]> {
    if breite.is_nan() || hoehe.is_nan() || breite <= 0.0 || hoehe <= 0.0 {
        return None;
    }
    let vor = cam.forward();
    let rechts = cam.right();
    let hoch = rechts.cross(vor);
    let schraege = (cam.fov_wirksam() * 0.5).tan();
    let nx = (px - breite * 0.5) / (breite * 0.5) * schraege * (breite / hoehe);
    let ny = (hoehe * 0.5 - py) / (hoehe * 0.5) * schraege;
    let richtung = (vor + rechts * nx + hoch * ny).normalize_or_zero();
    if richtung.length_squared() < 1e-12 {
        return None;
    }
    Some(richtung.to_array())
}

/// Umkehrprojektion: Weltunkt → Viewport-Pixel; `None` hinter der
/// Kamera (oder auf ihr). Prazise Inverse zu [`pixel_strahl`] —
/// dieselben Groessen, nur umgestellt.
pub fn pixel_aus_welt(
    cam: &EditorCamera,
    breite: f32,
    hoehe: f32,
    welt: [f32; 3],
) -> Option<[f32; 2]> {
    if breite.is_nan() || hoehe.is_nan() || breite <= 0.0 || hoehe <= 0.0 {
        return None;
    }
    let rel = Vec3::from_array(welt) - cam.position;
    let vor = cam.forward();
    let rechts = cam.right();
    let hoch = rechts.cross(vor);
    let zz = rel.dot(vor);
    if zz <= 1e-6 {
        return None;
    }
    let schraege = (cam.fov_wirksam() * 0.5).tan();
    Some([
        (0.5 + 0.5 * rel.dot(rechts) / zz / schraege / (breite / hoehe)) * breite,
        (0.5 - 0.5 * rel.dot(hoch) / zz / schraege) * hoehe,
    ])
}

/// Achsenvorschub eines Pixelstrahls: wo entlang der Achse
/// `(achse_ursprung, achse_richtung)` (Richtung normiert) der Strahl
/// `(ursprung, richtung)` die Achsenebene schneidet — gemessen als
/// vorzeichenbehafteter Abstand vom Achsenursprung. Die Ebene enthält
/// die Achse und steht mit ihrer Normalen auf der Komponente des
/// Kamerablicks `blick` senkrecht zur Achse; sie ist damit die
/// natürlichste Ebene, in der der Griff sichtbar gleitet, und schneidet
/// den Strahl in jedem normalen Fall. `blick` parallel zur Achse weicht
/// auf die Kameralebene durch den Achsenursprung aus; schneidet der
/// Strahl auch sie nicht (oder hinter der Kamera), gibt es `None` —
/// ehrlicher als ein erfundener Vorschub.
pub fn achsen_vorschub(
    ursprung: [f32; 3],
    richtung: [f32; 3],
    achse_ursprung: [f32; 3],
    achse_richtung: [f32; 3],
    blick: [f32; 3],
) -> Option<f32> {
    let o = Vec3::from_array(ursprung);
    let r = Vec3::from_array(richtung);
    let a = Vec3::from_array(achse_ursprung);
    let d = Vec3::from_array(achse_richtung).normalize_or_zero();
    let f = Vec3::from_array(blick).normalize_or_zero();
    if d.length_squared() < 1e-12 || f.length_squared() < 1e-12 {
        return None;
    }
    // Normale der Achsenebene: Blickanteil senkrecht zur Achse.
    let mut n = f - d * f.dot(d);
    if n.length_squared() < 1e-9 {
        // Blick entlang der Achse: Kameralebene durch den Achsenursprung.
        n = f;
    } else {
        n = n.normalize();
    }
    let dn = r.dot(n);
    if dn.abs() < 1e-6 {
        return None; // Strahl parallel zur Ebene — kein Schnitt erfinden.
    }
    let t = (a - o).dot(n) / dn;
    if t < 0.0 {
        return None; // Schnittpunkt hinter der Kamera — kein Vorschub.
    }
    Some((o + r * t - a).dot(d))
}

/// Drehwinkel (Radiant, rechte Hand um `achse_richtung`) zwischen zwei
/// Pixelstrahlen: beide Richtungen auf die Ebene senkrecht zur Achse
/// projiziert, der Winkel aus atan2 von Kreuz- und Punktprodukt. Die
/// Urspruere sind fuer die Richtungsmessung gleichgueltig und nur
/// Signatur-Parallelie zum [`achsen_vorschub`]. `None` bei entarteter
/// Achse oder wenn ein Strahl (fast) parallel zur Achse liegt — sein
/// Griff zeigt dann in keine erkennbare Drehlage.
pub fn winkel_um_achse(
    ursprung: [f32; 3],
    richtung_von: [f32; 3],
    richtung_nach: [f32; 3],
    achse_ursprung: [f32; 3],
    achse_richtung: [f32; 3],
) -> Option<f32> {
    let _ = (ursprung, achse_ursprung);
    let a = Vec3::from_array(achse_richtung).normalize_or_zero();
    if a.length_squared() < 1e-12 {
        return None;
    }
    let ebene = |r: [f32; 3]| -> Option<Vec3> {
        let v = Vec3::from_array(r) - a * Vec3::from_array(r).dot(a);
        if v.length_squared() < 1e-12 {
            None
        } else {
            Some(v.normalize())
        }
    };
    let v = ebene(richtung_von)?;
    let n = ebene(richtung_nach)?;
    Some(v.cross(n).dot(a).atan2(v.dot(n)))
}

/// Skala-Faktor eines Pixelzugs entlang der Achse: das Verhaeltnis der
/// Achsenabstaende (vom Achsenursprung aus gemessen, siehe
/// [`achsen_vorschub`]) — Griff nach aussen zieht > 1, nach innen < 1.
/// `None` bei entarteten Strahlen oder wenn der Zug am Achsenursprung
/// startet (Faktor ware unbegrenzt).
pub fn faktor_entlang_achse(
    ursprung: [f32; 3],
    richtung_von: [f32; 3],
    richtung_nach: [f32; 3],
    achse_ursprung: [f32; 3],
    achse_richtung: [f32; 3],
    blick: [f32; 3],
) -> Option<f32> {
    let d_von = achsen_vorschub(
        ursprung,
        richtung_von,
        achse_ursprung,
        achse_richtung,
        blick,
    )?;
    let d_nach = achsen_vorschub(
        ursprung,
        richtung_nach,
        achse_ursprung,
        achse_richtung,
        blick,
    )?;
    if d_von.abs() < 1e-4 {
        return None;
    }
    Some(d_nach / d_von)
}

/// Kamera-Spiegel zwischen Fenster-Flugkamera und geteilter
/// Editor-Zustandskamera (das fehlende Stueck des gemeinsamen
/// Szenen-Dokuments): Hat sich der Zustand seit dem letzten Spiegel
/// veraendert (Konsole/Agentin ueber `editor.camera.set`), uebernimmt
/// das Fenster ihn; sonst schreibt es seine Flugkamera in den Zustand.
/// So rechnen Picking und Gizmo immer gegen genau die Kamera, die
/// gerendert wird — und die Agentin reicht die Kamera durch.
pub fn kamera_spiegel(
    spiegel_vorher: Option<EditorCamera>,
    zustand: &EditorCamera,
    flug: &EditorCamera,
) -> EditorCamera {
    match spiegel_vorher {
        Some(alt) if *zustand != alt => *zustand,
        _ => *flug,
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

    // ── Box Z: Pixel-Kern ─────────────────────────────────────────────

    fn kam() -> EditorCamera {
        let mut c = EditorCamera::new(Vec3::new(0.0, 0.0, -10.0));
        c.yaw = 0.3;
        c.pitch = 0.15;
        c
    }

    #[test]
    fn pixel_strahl_trifft_blick_und_ist_deterministisch() {
        let c = kam();
        // Pixelmitte = Blickrichtung, bitgenau (normierter Vektor derselben Rechnung).
        let mitte = pixel_strahl(&c, 800.0, 600.0, 400.0, 300.0).expect("Flaeche");
        let vor = c.forward().normalize_or_zero().to_array();
        assert_eq!(mitte, vor, "Pixelmitte ist die Blickrichtung");
        // Zwei Aufrufe gleicher Eingabe: bitgleich.
        assert_eq!(
            pixel_strahl(&c, 800.0, 600.0, 137.0, 421.0),
            pixel_strahl(&c, 800.0, 600.0, 137.0, 421.0)
        );
        // Leerflaeche und entartete Masche wehren.
        assert_eq!(pixel_strahl(&c, 0.0, 600.0, 0.0, 0.0), None);
        assert_eq!(pixel_strahl(&c, 800.0, -1.0, 0.0, 0.0), None);
        // Nach rechts verschobene Pixel schauen nach rechts: positiver
        // Seitenachsenanteil, wachsend mit dem Abstand zur Mitte.
        let (links, rechts) = (
            pixel_strahl(&c, 800.0, 600.0, 200.0, 300.0).unwrap(),
            pixel_strahl(&c, 800.0, 600.0, 600.0, 300.0).unwrap(),
        );
        let seite = c.right().to_array();
        let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        assert!(dot(rechts, seite) > 0.0, "{rechts:?}");
        assert!(dot(links, seite) < 0.0, "{links:?}");
    }

    #[test]
    fn umkehrprojektion_ist_deckungsgleich() {
        let c = kam();
        // Vor der Kamera liegender Punkt: Projektion -> Strahl rueckfuehrt
        // fast exakt die Richtung Auge -> Punkt.
        let ziel = c.position + c.forward() * 4.0 + c.right() * 0.7 + Vec3::Y * 0.3;
        let px = pixel_aus_welt(&c, 800.0, 600.0, ziel.to_array()).expect("sichtbar");
        assert!(
            px[0] > 0.0 && px[0] < 800.0 && px[1] > 0.0 && px[1] < 600.0,
            "{px:?}"
        );
        let richtung = pixel_strahl(&c, 800.0, 600.0, px[0], px[1]).unwrap();
        let gewollt = (ziel - c.position).normalize_or_zero().to_array();
        for k in 0..3 {
            assert!(
                (richtung[k] - gewollt[k]).abs() < 1e-5,
                "Richtungsabweichung {k}: {:?} vs {:?}",
                richtung,
                gewollt
            );
        }
        // Hinter der Kamera: kein Pixel.
        let hinten = c.position - c.forward() * 3.0;
        assert_eq!(pixel_aus_welt(&c, 800.0, 600.0, hinten.to_array()), None);
    }

    #[test]
    fn achsen_vorschub_rechnet_auf_der_achse() {
        // Achsparallele Kamerecke: Blick +z, Welt-X erscheint links.
        let c = EditorCamera::new(Vec3::new(0.0, 0.0, -10.0));
        let o = c.position.to_array();
        // Pixelmitte auf dem Achsenursprung: Vorschub exakt 0.
        let vor = c.forward().normalize_or_zero().to_array();
        let mitte = pixel_strahl(&c, 1000.0, 1000.0, 500.0, 500.0).unwrap();
        assert_eq!(
            achsen_vorschub(o, mitte, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], vor),
            Some(0.0)
        );
        // Nach links gezogen: positiver Vorschub auf +X (spiegelprobierter
        // Test) — und zwar exakt: der Strahl durch Pixel (300, 500) einer
        // 1000er-Brille bei 60° FOV trifft die X-Achse bei
        // 10 * 0.4 * tan(30°) = 2,30940107…
        let links = pixel_strahl(&c, 1000.0, 1000.0, 300.0, 500.0).unwrap();
        let dx =
            achsen_vorschub(o, links, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], vor).expect("X-Vorschub");
        let soll = 10.0 * 0.4 * (30f32.to_radians()).tan();
        assert!((dx - soll).abs() < 1e-4, "Vorschub {dx}, erwartet {soll}");
        // Determinismus: zweiter Aufruf bitgleich.
        assert_eq!(
            dx,
            achsen_vorschub(o, links, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], vor).unwrap()
        );
        // Entartete Achsenrichtung wehrt.
        assert_eq!(
            achsen_vorschub(o, mitte, [0.0, 0.0, 0.0], [0.0, 0.0, 0.0], vor),
            None
        );
        // Blick entlang der Achse: Kameralebene durch den Ursprung — ein
        // schraeger Strahl schneidet sie, der Vorschub ist seine X-Koordinate.
        let laengs = [0.0, 0.0, -12.0];
        let schraeg = pixel_strahl(&c, 1000.0, 1000.0, 400.0, 500.0).unwrap();
        assert!(achsen_vorschub(
            laengs,
            schraeg,
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0]
        )
        .is_some());
    }

    #[test]
    fn kamera_spiegel_uebernimmt_nur_agentbewegung() {
        let flug = EditorCamera::new(Vec3::new(1.0, 2.0, 3.0));
        // Ohne Spiegel zuvor: Flugkamera gewinnt.
        assert_eq!(kamera_spiegel(None, &EditorCamera::default(), &flug), flug);
        // Zustand unveraendert (gleich dem letzten Spiegel): Flug gewinnt.
        let vorher = EditorCamera::default();
        assert_eq!(kamera_spiegel(Some(vorher), &vorher, &flug), flug);
        // Agentin hat den Zustand verbogen: der gewinnt.
        let verbogen = EditorCamera::new(Vec3::new(9.0, 9.0, 9.0));
        assert_eq!(kamera_spiegel(Some(vorher), &verbogen, &flug), verbogen);
    }

    // ── Box AA: Dreh- und Skala-Kern ─────────────────────────────────

    #[test]
    fn winkel_um_achse_zaehlt_rechtshaendig() {
        // Feste Richtungsvektoren: X -> Y um Z ist exakt +90 Grad.
        let w = winkel_um_achse(
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [5.0, -2.0, 9.0],
            [0.0, 0.0, 1.0],
        )
        .expect("wohldefinierte Lage");
        assert!((w - std::f32::consts::FRAC_PI_2).abs() < 1e-6, "{w}");
        // Rueckwaerts: betraggleich negativ.
        let r = winkel_um_achse(
            [0.0; 3],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0; 3],
            [0.0, 0.0, 1.0],
        )
        .unwrap();
        assert!((r + std::f32::consts::FRAC_PI_2).abs() < 1e-6, "{r}");
        // Determinismus: zweiter Aufruf bitgleich.
        assert_eq!(
            w,
            winkel_um_achse(
                [0.0; 3],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [5.0, -2.0, 9.0],
                [0.0, 0.0, 1.0],
            )
            .unwrap()
        );
        // Strahl parallel zur Achse: keine Drehlage, keine Erfindung.
        assert_eq!(
            winkel_um_achse(
                [0.0; 3],
                [0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0],
                [0.0; 3],
                [0.0, 0.0, 1.0]
            ),
            None
        );
        // Entartete Achse wehrt.
        assert_eq!(
            winkel_um_achse(
                [0.0; 3],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0; 3],
                [0.0, 0.0, 0.0]
            ),
            None
        );
    }

    #[test]
    fn faktor_entlang_achse_ist_der_streckenquotient() {
        // Kamera auf -Z, Achse X durch den Ursprung: doppelt so weit
        // hinausgezogen == Faktor 2 — an der Weltgeraden, nicht geraten.
        let c = EditorCamera::new(Vec3::new(0.0, 0.0, -10.0));
        let o = c.position.to_array();
        let nah = c.forward().normalize_or_zero().to_array();
        let von = pixel_strahl(&c, 1000.0, 1000.0, 500.0 - 100.0, 500.0).unwrap();
        let nach = pixel_strahl(&c, 1000.0, 1000.0, 500.0 - 200.0, 500.0).unwrap();
        let _ = nah;
        let blick = c.forward().normalize_or_zero().to_array();
        let f = faktor_entlang_achse(o, von, nach, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], blick)
            .expect("Faktor");
        assert!((f - 2.0).abs() < 1e-4, "Verdopplung, war {f}");
        // Identischer Zug: Faktor 1, bitgleich bei Wiederholung.
        let e = faktor_entlang_achse(o, von, von, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], blick).unwrap();
        assert_eq!(
            e,
            faktor_entlang_achse(o, von, von, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], blick).unwrap()
        );
        assert!((e - 1.0).abs() < 1e-5, "{e}");
        // Start am Achsenursprung (Pixelmitte trifft ihn): unbegrenzt -> None.
        let mitte = pixel_strahl(&c, 1000.0, 1000.0, 500.0, 500.0).unwrap();
        assert_eq!(
            faktor_entlang_achse(o, mitte, nach, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], blick),
            None
        );
    }
}
