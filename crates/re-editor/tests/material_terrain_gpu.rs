//! Beweis fuer M16 Kiste 7: Terrain-Splattierung im Viewport — das
//! Terrain-Programm (`bind_terrain_graph`) laeuft nur ueber Batches mit
//! `terrain: true`, maskeiert [`re_editor::terrain::boden_graph`] nach
//! der Oberflaechen`neigung` und tappt das per `bind_splats_bytes`
//! eingebettete Karten-Set — so, wie die CPU-Referenz des Graphen tappt.
//!
//! Szene: Ortho-Kamera senkrecht von oben (screen-up = Welt +Z). Zwei
//! Terrainschollen in einem Frame — die flache Scholle (Normal +Y,
//! Neigung 0) muss die Schicht 0 (rot = Gras-Karte) zeigen, die 60°
//! geneigte (Neigung 0,5) die Schicht 1 (gruen = Fels-Karte). Daneben
//! eine nicht-terrain Blau-Platte: sie laeuft durch die Basis-Pipeline,
//! das Terrain-Programm darf nicht auf sie durchsickern.
//!
//! Tor 1: gras ueber fels nach Neigung (Dominanz der Farbkanaele).
//! Tor 2: Routing — terrain-Fahne ohne gebundenes Programm faellt auf
//!   die Basis zurueck (weiss, kein Karten-Tast).
//! Tor 3: zwei Frames derselben Bindung sind bitidentisch.
//!
//! Laeuft headless (Software-Adapter llvmpipe); ohne Adapter wird
//! uebersprungen, nie gefaelscht.

use image::RgbaImage;
use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::terrain::{boden_graph, SplatRegel};
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;

const SIZE: u32 = 128;
const KANTE: u32 = 16;

/// Farbtafeln als PNG-Bytes — dieselbe Bytes-Route, die das Fenster fuer
/// die eingebetteten Karten spielt (kein Dateisystem-Pfad im Browser).
fn karte_als_bytes(farbe: [u8; 3]) -> Vec<u8> {
    let bild = RgbaImage::from_fn(KANTE, KANTE, |_, _| {
        image::Rgba([farbe[0], farbe[1], farbe[2], 255])
    });
    let mut puffer = Vec::new();
    image::DynamicImage::ImageRgba8(bild)
        .write_to(
            &mut std::io::Cursor::new(&mut puffer),
            image::ImageFormat::Png,
        )
        .expect("png kodieren");
    puffer
}

/// Viereck mit fester Normalen-Richtung: x fest ueber [0,1], z ueber
/// [z0, z1], hoehe an der z1-Kante auf `kante_hoehe`.
fn scholle(name: &str, z0: f32, z1: f32, kante_hoehe: f32, normal: [f32; 3]) -> Mesh {
    Mesh {
        name: name.into(),
        positions: vec![
            [0.0, 0.0, z0],
            [1.0, 0.0, z0],
            [1.0, kante_hoehe, z1],
            [0.0, kante_hoehe, z1],
        ],
        normals: Some(vec![normal; 4]),
        uvs: Some(vec![[0.0, 0.0]; 4]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// Draufsicht: eye ueber der Weltmitte, screen-up = Welt +Z (look_at_rh).
/// Sichtbare Welt-z-Spanne [-0.3, 1.3]; Pixelreihe y gehoert zu
/// welt_z = 1.3 - (y + 0.5) * 1.6 / SIZE.
fn cam_drauf() -> Camera {
    let mut c = Camera::orthographic(
        glam::Vec3::new(0.5, 5.0, 0.5),
        glam::Vec3::new(0.5, 0.0, 0.5),
        glam::Vec3::Z,
        1.6,
        1.0,
    );
    c.clear_color = [0.02, 0.03, 0.05, 1.0];
    c
}

fn material_mit(base: [f32; 4]) -> Material {
    Material {
        name: String::new(),
        base_color: base,
        metallic: 0.0,
        roughness: 0.5,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    }
}

/// Ein Frame: Programm und Splat-Set nach Vorgabe gebunden, drei Batches
/// (flach, geneigt, nicht-terrain). Gibt das Readback zurueck.
fn malen(programm: Option<&str>, set: Option<(&[u8], &[u8])>) -> Vec<u8> {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    if let Some((gras, fels)) = set {
        be.bind_splats_bytes(&[gras, fels])
            .expect("Splat-Bytes bindbar");
    } else {
        be.bind_splats_bytes(&[]).expect("Fallback-Bindung");
    }
    be.bind_terrain_graph(programm);
    let gras_mat = material_mit([1.0, 1.0, 1.0, 1.0]);
    let blau_mat = material_mit([0.0, 0.0, 1.0, 1.0]);
    // 60° um die x-Achse gekippt: Normal (0, 0.5, -0.866) — Neigung
    // 1 − |n·Y| = 0.5, weit ueber dem Band (kante 0,12, breite 0,16).
    let flach = scholle("flach", 0.0, 0.5, 0.0, [0.0, 1.0, 0.0]);
    let geneigt = scholle("geneigt", 0.5, 1.0, 0.866, [0.0, 0.5, -0.866]);
    let blau = scholle("blau", -0.25, 0.0 - 1e-4, 0.0, [0.0, 1.0, 0.0]);
    let batches = vec![
        DrawBatch {
            mesh: &flach,
            material: &gras_mat,
            world: glam::Mat4::IDENTITY,
            sprite: None,
            cell: None,
            bones: None,
            terrain: program_option_ist_aktiv(programm),
        },
        DrawBatch {
            mesh: &geneigt,
            material: &gras_mat,
            world: glam::Mat4::IDENTITY,
            sprite: None,
            cell: None,
            bones: None,
            terrain: program_option_ist_aktiv(programm),
        },
        DrawBatch {
            mesh: &blau,
            material: &blau_mat,
            world: glam::Mat4::IDENTITY,
            sprite: None,
            cell: None,
            bones: None,
            terrain: false,
        },
    ];
    be.render(&cam_drauf(), &batches).expect("render");
    let (w, h, img) = be.readback_rgba().expect("readback");
    assert_eq!((w, h), (SIZE, SIZE));
    img
}

/// Spiegel des Fenster-Verhaltens: die terrain-Fahne steht nur, wenn
/// ein Programm gebunden ist (ehrlicher Rueckweg ohne Bindung).
fn program_option_ist_aktiv(programm: Option<&str>) -> bool {
    programm.is_some()
}

/// Pixel an fester Position.
fn pixel(img: &[u8], x: u32, y: u32) -> (u8, u8, u8) {
    let i = ((y * SIZE + x) as usize) * 4;
    (img[i], img[i + 1], img[i + 2])
}

fn gpu_da() -> bool {
    let mut be = WgpuBackend::new();
    let ok = be.init().is_ok();
    if !ok {
        eprintln!("kein Adapter — Test uebersprungen");
    }
    ok
}

/// Zeilenmitte einer Welt-z-Spanne in Pixelreihen (Bild von oben nach
/// unten, Welt-z wachsend nach oben).
fn zeile_fuer_z(z: f32) -> u32 {
    let y = (1.3 - z) * SIZE as f32 / 1.6;
    y.round().clamp(0.0, (SIZE - 1) as f32) as u32
}

#[test]
fn terrain_program_maskeiert_gras_ueber_fels() {
    if !gpu_da() {
        return;
    }
    let gras = karte_als_bytes([255, 0, 0]);
    let fels = karte_als_bytes([0, 255, 0]);
    let text = boden_graph(&SplatRegel::default())
        .wgsl()
        .expect("kompiliert");
    let img = malen(Some(&text), Some((&gras, &fels)));

    // Tor 1: flache Scholle (welt_z 0.25) rot — Gras-Karte; geneigte
    // Scholle (welt_z 0.75) gruen — Fels-Karte.
    let (fr, fg, fb) = pixel(&img, 64, zeile_fuer_z(0.25));
    assert!(
        fr > 90 && fg < fr / 3 && fb < fr / 3,
        "Flaeche → gras: ({fr},{fg},{fb})"
    );
    let (hr, hg, hb) = pixel(&img, 64, zeile_fuer_z(0.75));
    assert!(
        hg > 90 && hr < hg / 3 && hb < hg / 3,
        "Hang → fels: ({hr},{hg},{hb})"
    );

    // Tor 2 (in demselben Frame): die nicht-terrain Blau-Platte laeuft
    // durch die Basis-Pipeline — Blau dominiert, kein Karten-Tast.
    let (br, bg, bb) = pixel(&img, 64, zeile_fuer_z(-0.125));
    assert!(
        bb > 90 && br < bb / 3 && bg < bb / 3,
        "Basis-Batch bleibt blau: ({br},{bg},{bb})"
    );

    // Tor 3: zweiter Frame — bitidentisch.
    let zweiter = malen(Some(&text), Some((&gras, &fels)));
    assert_eq!(img, zweiter, "gebundene Terrain-Frames sind bitidentisch");
}

#[test]
fn ohne_programm_faellt_terrain_auf_basis_zurueck() {
    if !gpu_da() {
        return;
    }
    // Programm nicht gebunden, aber Splat-Set schon: die Batch-Fahne
    // steht im Fenster auf false — wie dort haelt die Basis-Pipeline
    // das weisse Batch-Material (kein Rot/Gruen-Tast moeglich).
    let gras = karte_als_bytes([255, 0, 0]);
    let fels = karte_als_bytes([0, 255, 0]);
    let img = malen(None, Some((&gras, &fels)));
    let (fr, fg, fb) = pixel(&img, 64, zeile_fuer_z(0.25));
    assert!(
        fr > 60 && fr.abs_diff(fg) < 24 && fr.abs_diff(fb) < 24,
        "ohne Programm grau-weiss, kein Karten-Tast: ({fr},{fg},{fb})"
    );
}

#[test]
fn echtkarten_splattieren_gras_und_fels_verschieden() {
    if !gpu_da() {
        return;
    }
    // Die echten eingebetteten Karten des Fensters (Kiste 6, randge-
    // glaettet): kein Farb-Kanal wird hier verfochte — bewiesen wird,
    // dass die Bytes-Route mit 2K-PNGs durchlaeuft und die beiden
    // Schichten wirksam verschieden tappen (Flaeche != Hang).
    let gras: &[u8] = include_bytes!("../../../assets/karten/gras.png");
    let fels: &[u8] = include_bytes!("../../../assets/karten/fels.png");
    let text = boden_graph(&SplatRegel::default())
        .wgsl()
        .expect("kompiliert");
    let img = malen(Some(&text), Some((gras, fels)));
    let flach = pixel(&img, 64, zeile_fuer_z(0.25));
    let hang = pixel(&img, 64, zeile_fuer_z(0.75));
    let entfernung = flach.0.abs_diff(hang.0) as u32
        + flach.1.abs_diff(hang.1) as u32
        + flach.2.abs_diff(hang.2) as u32;
    assert!(
        entfernung > 24,
        "gras- und fels-Seite muessen sich unterscheiden: {flach:?} vs {hang:?}"
    );
    // Und beides ist kein Hintergrund-Rauschen (dunkles Clear).
    let heller = |p: (u8, u8, u8)| p.0.max(p.1).max(p.2);
    assert!(
        heller(flach) > 40 && heller(hang) > 40,
        "beide Schollen gezeichnet: {flach:?} {hang:?}"
    );
}
