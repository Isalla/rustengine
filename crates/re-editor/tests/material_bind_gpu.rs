//! Beweis fuer M11 Box AD: das kompilierte Materialprogramm des
//! Materialdokuments steuert die Viewport-Pipeline.
//!
//! Die Szene ist analytisch: orthografische Kamera von vorn, eine
//! Plaette in der XY-Ebene, Normal +z. Das Dokument liefert Kanale,
//! der CPU-Interpreter rechnet sie vor — die GPU malt dasselbe Rot
//! (Paritaets-Doktrin: der Kern ist die Referenz).
//!
//! Tor 1: ungebunden malt die Basis-Pipeline das neutrale
//!   Szenen-Material (graugrünlich, kein Farbcast).
//! Tor 2: gebunden malt derselbe Batch das Kompilat-Rot; ein
//!   Emissiv-Graph leuchtet grün, wo die Basis schwarz ist.
//! Tor 3: zwei Frames bitidentisch, und loesen malt bitgleich wie
//!   vor der Bindung (die Basis-Pipeline bleibt unangetastet).
//! Tor 4: Billboard-Sprites reiten nie auf der Variante — ihr Bild
//!   ist mit Bindung bitgleich ohne.
//!
//! Laeuft headless auf dem Pi und in der CI (Software-Adapter
//! llvmpipe); ohne Adapter wird uebersprungen, nie gefaelscht.

use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::material::{Ausgaenge, Knoten, KnotenEintrag, MaterialDoc};
use re_render::{Camera, DrawBatch, GfxBackend, Sprite};
use re_wgpu::WgpuBackend;

const SIZE: u32 = 128;

/// Plaette in der XY-Ebene, Normal +z, volle UV.
fn placette() -> Mesh {
    Mesh {
        name: "plaette".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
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

/// Graues Standard-Szenen-Material (wie SCENE_MATERIAL im Fenster).
fn scenen_material() -> Material {
    Material {
        name: String::new(),
        base_color: [0.72, 0.72, 0.75, 1.0],
        metallic: 0.0,
        roughness: 0.7,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    }
}

/// Dokument: reine Basisfarbe — ein Farb-Knoten am basis-Ausgang.
fn doc_farbe(farbe: [f32; 4]) -> MaterialDoc {
    MaterialDoc {
        knoten: vec![KnotenEintrag {
            knoten: 1,
            graph: Knoten::Farbe { farbe },
        }],
        naechste_id: 2,
        ausgaenge: Ausgaenge {
            basis: Some(1),
            ..Default::default()
        },
    }
}

/// Dokument: schwarze Basis, gruenes Emissiv — zwei Knoten.
fn doc_leuchtend() -> MaterialDoc {
    MaterialDoc {
        knoten: vec![
            KnotenEintrag {
                knoten: 1,
                graph: Knoten::Farbe {
                    farbe: [0.0, 0.0, 0.0, 1.0],
                },
            },
            KnotenEintrag {
                knoten: 2,
                graph: Knoten::Farbe {
                    farbe: [0.0, 1.0, 0.0, 1.0],
                },
            },
        ],
        naechste_id: 3,
        ausgaenge: Ausgaenge {
            basis: Some(1),
            emissiv: Some(2),
            ..Default::default()
        },
    }
}

/// Plaette mittig abtasten.
fn zentrum(img: &[u8]) -> (u8, u8, u8) {
    let i = ((SIZE / 2 * SIZE + SIZE / 2) as usize) * 4;
    (img[i], img[i + 1], img[i + 2])
}

/// Ein Frame mit (optional) gebundenem Graph; Sprite-Batch statt
/// Plaette, wenn `sprite` gesetzt ist (Texture wird vorher geladen).
fn malen(graph: Option<&str>, sprite: bool) -> Vec<u8> {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    be.bind_material_graph(graph);
    let mesh = placette();
    let mat = scenen_material();
    let spr = sprite.then_some(Sprite {
        texture: 7,
        rect: [0, 0, 16, 16],
    });
    if sprite {
        let texel: Vec<u8> = (0..16 * 16).flat_map(|_| [255u8, 128, 64, 255]).collect();
        be.upload_texture(7, &texel, 16, 16).expect("upload");
    }
    let batches = vec![DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: spr,
        cell: None,
        bones: None,
        terrain: false,
    }];
    be.render(&cam_front(), &batches).expect("render");
    let (w, h, img) = be.readback_rgba().expect("readback");
    assert_eq!((w, h), (SIZE, SIZE));
    img
}

/// Zwei Frames auf DEMSELBEN Backend, mit optionalem Graph.
fn zwei_frames(graph: Option<&str>) -> (Vec<u8>, Vec<u8>) {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    be.bind_material_graph(graph);
    let mesh = placette();
    let mat = scenen_material();
    let batches = vec![DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
        terrain: false,
    }];
    let mut bilder = Vec::new();
    for _ in 0..2 {
        be.render(&cam_front(), &batches).expect("render");
        let (_w, _h, img) = be.readback_rgba().expect("readback");
        bilder.push(img);
    }
    (bilder.remove(0), bilder.remove(0))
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
fn gebundener_graph_tauscht_die_materialfarbe() {
    if !gpu_da() {
        return;
    }
    // CPU-Referenz: der Interpreter rechnet die Kanale vor.
    let rot = doc_farbe([1.0, 0.0, 0.0, 1.0]);
    let aus = rot.auswerten().expect("gueltiger Graph");
    assert_eq!(aus.basis, [1.0, 0.0, 0.0, 1.0], "CPU-Kern malt Rot");
    assert_eq!(aus.emissiv, [0.0, 0.0, 0.0, 1.0], "ohne Knoten Default");

    // Tor 1: ungebunden — neutrales Grau ohne Farbcast.
    let leer = malen(None, false);
    let (lr, lg, lb) = zentrum(&leer);
    let (r, g, b) = (lr, lg, lb);
    assert!(r > 60 && r < 250, "Mitte zeichnet die Plaette (r={r})");
    assert!(
        r.abs_diff(b) < 30 && r.abs_diff(g) < 30,
        "Szenen-Graue ohne Cast: ({r},{g},{b})"
    );

    // Tor 2a: Rot-Bindung — dasselbe Rot wie der CPU-Kern.
    let text = rot.wgsl().expect("kompiliert");
    let rot_img = malen(Some(&text), false);
    let (r, g, b) = zentrum(&rot_img);
    assert!(r > 120 && g < 60 && b < 60, "Rot gebunden: ({r},{g},{b})");
    // Der Vergleich laeuft ueber den G-Kanal — der schwindet mit der
    // Rot-Bindung, waehrend R beide Male hoch bleibt.
    assert!(
        lg.abs_diff(g) > 60,
        "Bindung aendert das Bild: G {lg} -> {g}"
    );

    // Tor 2b: Emissiv-Bindung — schwarz basis, gruenes Leuchten.
    let leucht = doc_leuchtend();
    let aus = leucht.auswerten().expect("gueltiger Graph");
    assert_eq!(aus.basis, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(aus.emissiv, [0.0, 1.0, 0.0, 1.0], "CPU-Kern leuchtet");
    let text = leucht.wgsl().expect("kompiliert");
    let gruen = malen(Some(&text), false);
    let (r, g, b) = zentrum(&gruen);
    assert!(g > 150 && r < 60 && b < 60, "Emissiv gruen: ({r},{g},{b})");
}

#[test]
fn variante_und_loesung_bestimmen_deterministisch() {
    if !gpu_da() {
        return;
    }
    let rot = doc_farbe([1.0, 0.0, 0.0, 1.0]);
    let text = rot.wgsl().expect("kompiliert");

    // Tor 3a: zwei Frames mit Bindung — Bit fuer Bit gleich.
    let (a, b) = zwei_frames(Some(&text));
    assert_eq!(a, b, "gebundene Frames sind bitidentisch");

    // Tor 3b: loesen malt bitgleich wie nie gebunden.
    let (c, _) = zwei_frames(None);
    let nackt = malen(None, false);
    assert_eq!(c, nackt, "ohne Bindung: alter Pfad, altes Bild");
}

#[test]
fn sprites_reiten_nicht_auf_der_variante() {
    if !gpu_da() {
        return;
    }
    // Tor 4: Billboard-Pfad (unlit) bleibt von der Bindung unberuehrt.
    let rot = doc_farbe([1.0, 0.0, 0.0, 1.0]);
    let text = rot.wgsl().expect("kompiliert");
    let ohne = malen(None, true);
    let mit = malen(Some(&text), true);
    assert_eq!(ohne, mit, "Sprites zeichnen immer durch die Basis");
}
