//! M21 Kiste 6: `shoot_png` legt den gerenderten Frame als PNG ab.
//! Läuft headless auf dem Software-Adapter (llvmpipe) — derselbe Weg,
//! den die Bild-Pins gehen; ohne Adapter wird ehrlich übersprungen.

use re_core::material::Material;
use re_core::mesh::Mesh;
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;

/// Deckflächiges Quad in Ortho-Nähe: füllt das ganze Ziel satt rot.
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

fn cam() -> Camera {
    let mut c = Camera::orthographic(
        glam::Vec3::new(0.0, 0.0, 2.0),
        glam::Vec3::ZERO,
        glam::Vec3::Y,
        2.2,
        37.0 / 23.0,
    );
    c.clear_color = [0.0, 0.0, 0.0, 1.0];
    c
}

#[test]
fn schuss_schreibt_png_und_meldet_einmalig() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    // Ungerade Maße: zwingt das Copy-Zeilen-Padding (256er-Alignment).
    be.resize(37, 23);
    let mesh = plane(0.9);
    let mat = Material {
        name: "rot".into(),
        base_color: [0.9, 0.1, 0.1, 1.0],
        ..Default::default()
    };
    let batches = [DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
        terrain: false,
    }];
    let c = cam();
    // Warmer Frame (Pipeline-Wege laufen an), dann der Auftrag.
    be.render(&c, &batches).expect("Warmer Frame");
    let wurzel = std::env::temp_dir().join(format!("re-schuss-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&wurzel);
    std::fs::create_dir_all(&wurzel).unwrap();
    let pfad = wurzel.join("shot-0001.png");
    assert!(
        be.take_shot_report().is_none(),
        "ohne Auftrag schweigt die Tür"
    );
    be.shoot_png(pfad.clone());
    be.render(&c, &batches).expect("Schuss-Frame");
    let bericht = be
        .take_shot_report()
        .expect("Bericht kommt im selben Frame");
    assert_eq!(bericht.as_ref().unwrap(), &pfad, "Ok zeigt auf die Datei");
    assert!(be.take_shot_report().is_none(), "Bericht ist einmalig");
    let bytes = std::fs::read(&pfad).unwrap();
    assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']), "echtes PNG");
    let bild = re_io::tex::decode(&pfad).expect("lesbares PNG");
    assert_eq!((bild.width, bild.height), (37, 23), "Maße stimmen");
    // Mitte muss rot gemalt sein (Clear schwarz, Quad rot).
    let px = &bild.rgba[(11 * 37 + 18) * 4..(11 * 37 + 18) * 4 + 4];
    assert!(
        px[0] > 180 && px[1] < 90 && px[2] < 90,
        "roter Kern, ist {px:?}"
    );
    // Kein zweiter Auftrag: der nächste Frame schreibt nichts Neues.
    be.render(&c, &batches).expect("dritter Frame");
    assert!(be.take_shot_report().is_none(), "nur auf Befehl");
    let _ = std::fs::remove_dir_all(&wurzel);
}

#[test]
fn schuss_ohne_init_verpufft_nicht_und_meldet_nicht() {
    // Ohne init gibt es keinen Frame — die Tür sagt ehrlich ab, und es
    // kommt kein Bericht (der Auftrag bleibt bewaffnet, nicht verloren).
    let mut be = WgpuBackend::new();
    be.shoot_png(std::path::PathBuf::from("nirgends.png"));
    let c = Camera::perspective(glam::Vec3::ZERO, glam::Vec3::X, glam::Vec3::Y, 1.0, 1.0);
    assert!(be.render(&c, &[]).is_err(), "ohne init: ehrliche Absage");
    assert!(be.take_shot_report().is_none());
}
