//! M21 Kiste 10: geteilte Fläche — `render_splits` malt mehrere Ansichten
//! mit eigener Kamera in eigene Viewport-Rechtecke desselben Ziels.
//! Läuft headless auf dem Software-Adapter (llvmpipe) — derselbe Weg,
//! den die Bild-Pins gehen; ohne Adapter wird ehrlich übersprungen.

use re_core::material::Material;
use re_core::mesh::Mesh;
use re_render::{split_views, Camera, DrawBatch, GfxBackend, Viewport};
use re_wgpu::{SplitView, WgpuBackend};

/// Deckflächige Platte in Ortho-Nähe: füllt ihr Viewport ganz.
fn plane(half: f32) -> Mesh {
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

fn mat(name: &str, rgba: [f32; 4]) -> Material {
    Material {
        name: name.into(),
        base_color: rgba,
        ..Default::default()
    }
}

/// Ortho-Kamera, die die Platte (halb `half`) deckend rahmt — der
/// Viewport-Aspekt sorgt dafür, dass die Naht proportional steht.
fn cam(half: f32, vp: &Viewport) -> Camera {
    let height = 2.0 * half * 1.1;
    let mut c = Camera::orthographic(
        glam::Vec3::new(0.0, 0.0, 2.0),
        glam::Vec3::ZERO,
        glam::Vec3::Y,
        height,
        vp.aspect(),
    );
    c.clear_color = [0.0, 0.0, 0.0, 1.0];
    c
}

fn shot_dir(tag: &str) -> std::path::PathBuf {
    let wurzel = std::env::temp_dir().join(format!("re-split-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&wurzel);
    std::fs::create_dir_all(&wurzel).unwrap();
    wurzel
}

fn pixel(bild: &re_io::tex::Decoded, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * bild.width + x) as usize) * 4;
    let mut p = [0u8; 4];
    p.copy_from_slice(&bild.rgba[i..i + 4]);
    p
}

fn rot(p: [u8; 4]) -> bool {
    p[0] as i16 > p[1] as i16 + 60 && p[0] as i16 > p[2] as i16 + 60
}
fn blau(p: [u8; 4]) -> bool {
    p[2] as i16 > p[0] as i16 + 60 && p[2] as i16 > p[1] as i16 + 60
}
fn gruen(p: [u8; 4]) -> bool {
    p[1] as i16 > p[0] as i16 + 60 && p[1] as i16 > p[2] as i16 + 60
}

#[test]
fn zwei_ansichten_malen_links_rot_und_rechts_blau() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(64, 32);
    let mesh = plane(6.0);
    let rot_mat = mat("rot", [0.9, 0.1, 0.1, 1.0]);
    let blau_mat = mat("blau", [0.1, 0.2, 0.9, 1.0]);
    let rote = [DrawBatch {
        mesh: &mesh,
        material: &rot_mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
        terrain: false,
    }];
    let blaue = [DrawBatch {
        mesh: &mesh,
        material: &blau_mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
        terrain: false,
    }];
    let vp = split_views(2, 64, 32);
    // Warmer Rahmen über den Einkamera-Weg (Pipeline-Wege laufen an).
    let ganz = cam(2.5, &Viewport::full(64, 32));
    be.render(&ganz, &rote).expect("Warmer Rahmen");
    let pfad = shot_dir("zwei").join("split-0001.png");
    be.shoot_png(pfad.clone());
    let ansichten = [
        SplitView {
            viewport: vp[0],
            camera: cam(2.5, &vp[0]),
            batches: &rote,
        },
        SplitView {
            viewport: vp[1],
            camera: cam(2.5, &vp[1]),
            batches: &blaue,
        },
    ];
    be.render_splits(&ansichten).expect("Split-Rahmen");
    be.take_shot_report()
        .expect("Bericht kommt im selben Frame")
        .expect("PNG geschrieben");
    let bild = re_io::tex::decode(&pfad).expect("lesbares PNG");
    assert_eq!((bild.width, bild.height), (64, 32), "Maße stimmen");
    // Linke Hälfte rot, rechte blau — je Mitte und an den Ecken.
    for y in [2u32, 16, 29] {
        assert!(
            rot(pixel(&bild, 8, y)),
            "links oben rot, ist {:?}",
            pixel(&bild, 8, y)
        );
        assert!(
            blau(pixel(&bild, 56, y)),
            "rechts blau, ist {:?}",
            pixel(&bild, 56, y)
        );
    }
    // Die Naht: Pixel 31 gehört links, Pixel 32 rechts.
    assert!(rot(pixel(&bild, 31, 16)), "Naht links");
    assert!(blau(pixel(&bild, 32, 16)), "Naht rechts");
    let _ = std::fs::remove_dir_all(pfad.parent().unwrap());
}

#[test]
fn vier_viertel_treffen_sich_in_der_mitte() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(40, 24);
    let mesh = plane(6.0);
    let m = [
        mat("rot", [0.9, 0.1, 0.1, 1.0]),
        mat("gruen", [0.1, 0.8, 0.2, 1.0]),
        mat("blau", [0.1, 0.2, 0.9, 1.0]),
        mat("weiss", [0.9, 0.9, 0.9, 1.0]),
    ];
    let batches: Vec<[DrawBatch; 1]> = m
        .iter()
        .map(|material| {
            [DrawBatch {
                mesh: &mesh,
                material,
                world: glam::Mat4::IDENTITY,
                sprite: None,
                cell: None,
                bones: None,
                terrain: false,
            }]
        })
        .collect();
    let vp = split_views(4, 40, 24);
    let ansichten: Vec<SplitView> = vp
        .iter()
        .enumerate()
        .map(|(k, v)| SplitView {
            viewport: *v,
            camera: cam(2.5, v),
            batches: &batches[k],
        })
        .collect();
    let warm = cam(2.5, &Viewport::full(40, 24));
    be.render(&warm, &batches[0]).expect("Warmer Rahmen");
    let pfad = shot_dir("vier").join("split-0001.png");
    be.shoot_png(pfad.clone());
    be.render_splits(&ansichten).expect("Viertel-Rahmen");
    be.take_shot_report()
        .expect("Bericht")
        .expect("PNG geschrieben");
    let bild = re_io::tex::decode(&pfad).expect("lesbares PNG");
    let (hi, li) = (5u32, 5u32);
    let (he, le) = (35u32, 19u32);
    assert!(rot(pixel(&bild, li, hi)), "oben links rot");
    assert!(gruen(pixel(&bild, he, hi)), "oben rechts gruen");
    assert!(blau(pixel(&bild, li, le)), "unten links blau");
    let w = pixel(&bild, he, le);
    assert!(
        w[0] > 120 && w[1] > 120 && w[2] > 120,
        "unten rechts weiss, ist {w:?}"
    );
    let _ = std::fs::remove_dir_all(pfad.parent().unwrap());
}

#[test]
fn leere_ansichtenliste_und_ohne_init_sagen_ehrlich_ab() {
    let mut be = WgpuBackend::new();
    let c = cam(1.0, &Viewport::full(8, 8));
    let b: Vec<DrawBatch> = Vec::new();
    let view = [SplitView {
        viewport: Viewport::full(8, 8),
        camera: c,
        batches: &b,
    }];
    assert!(be.render_splits(&view).is_err(), "ohne init: Absage");
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    assert!(be.render_splits(&[]).is_err(), "ohne Ansichten: Absage");
    assert!(
        be.render_splits(&view).is_ok(),
        "eine Ansicht geht auch hier"
    );
}
