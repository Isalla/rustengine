//! Beweis fuer M11 Box AE: Textur-Knoten tappen die gebundene
//! Batch-Albedo — auf der GPU wie auf der CPU-Referenz.
//!
//! Die Szene ist wieder analytisch: Ortho-Kamera von vorn, Plaette in
//! der XY-Ebene mit vollen UV. Die Textur ist eine Schlichthaelfte —
//! links Rot, rechts Gruen — damit Texel-Anker und Bildhaelfte
//! eindeutig zusammenfallen (u=0.25 liegt exakt in der Rotseite).
//!
//! Tor 1: CPU-Paritaet zuerst — derInterpreter ertastet an u=0.25
//!   reines Rot, die GPU malt an demselben uv Rot, an u=0.75 Gruen.
//! Tor 2: ohne gebundene Textur tappt der Knoten weiss (Neutralwert,
//!   ehrlich dokumentiert) — das Bild bleibt farblos neutral.
//! Tor 3: zwei Frames mit Textur-Bindung sind bitidentisch.
//!
//! Laeuft headless auf dem Pi und in der CI (Software-Adapter
//! llvmpipe); ohne Adapter wird uebersprungen, nie gefaelscht.

use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::material::{Ausgaenge, Knoten, KnotenEintrag, MaterialDoc, Taster, Wert};
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;

const SIZE: u32 = 128;
const KANTE: u32 = 16;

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

/// Ortho-Kamera gerade von vorn: Welt-x/y == Bildschirm-x/y, Plaette
/// von Pixel 32 bis 96 — u=0.25 liegt bei Pixel 48, u=0.75 bei 80.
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

/// Plaette mit doppeltem UV-Lauf (0..2): der Kachel-Sampler muss die
/// zweite Haelfte exakt wie die erste tappen — Naht an Naht, ohne
/// Klemmen. Bei 128 px Rahmen laeuft uv von 0 bis 2 ueber Pixel
/// 32..96, also u=0.25 bei Pixel 40 und u=1.25 bei Pixel 72.
fn placette_kachel() -> Mesh {
    Mesh {
        name: "plaette-kachel".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// Szenen-Material, optional mit Albedo-Textur (Pfad auf Platte).
fn scenen_material(albedo: Option<&std::path::Path>) -> Material {
    Material {
        name: String::new(),
        base_color: [0.72, 0.72, 0.75, 1.0],
        metallic: 0.0,
        roughness: 0.7,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: albedo.map(|p| p.to_string_lossy().into_owned()),
        normal_texture_id: None,
    }
}

/// Schlichthaelftige PNG: links Rot, rechts Gruen, deckend. Der
/// Namenszusatz haelt die Paralleltests von Testbinaries auseinander —
/// beide laufen in einem Prozess und wuerden sonst auf derselben
/// Datei herumtippen (ein Loeschen mittendrin zerstoert die Frames).
fn textur_datei(zusatz: &str) -> std::path::PathBuf {
    let pfad = std::env::temp_dir().join(format!("re-ae-{zusatz}{}.png", std::process::id()));
    let mut bild = image::RgbaImage::new(KANTE, KANTE);
    for (x, _y, px) in bild.enumerate_pixels_mut() {
        let rot = x < KANTE / 2;
        *px = image::Rgba(if rot {
            [255, 0, 0, 255]
        } else {
            [0, 255, 0, 255]
        });
    }
    bild.save(&pfad).expect("png schreiben");
    pfad
}

/// Dokument: der Textur-Knoten haengt am basis-Ausgang.
fn doc_textur(pfad: &str) -> MaterialDoc {
    MaterialDoc {
        knoten: vec![KnotenEintrag {
            knoten: 1,
            graph: Knoten::Textur {
                textur: pfad.into(),
            },
        }],
        naechste_id: 2,
        ausgaenge: Ausgaenge {
            basis: Some(1),
            ..Default::default()
        },
    }
}

/// Pixel an fester Position.
fn pixel(img: &[u8], x: u32, y: u32) -> (u8, u8, u8) {
    let i = ((y * SIZE + x) as usize) * 4;
    (img[i], img[i + 1], img[i + 2])
}

/// Ein Frame: graph optional gebunden, Albedo-Textur optional am Batch.
fn malen(graph: Option<&str>, albedo: Option<&std::path::Path>) -> Vec<u8> {
    malen_mit(&placette(), graph, albedo)
}

/// Wie `malen`, mit wahlbarer Plaette (Kachel-Test spannt uv 0..2).
fn malen_mit(mesh: &Mesh, graph: Option<&str>, albedo: Option<&std::path::Path>) -> Vec<u8> {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    be.bind_material_graph(graph);
    let mat = scenen_material(albedo);
    let batches = vec![DrawBatch {
        mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
        terrain: false,
    }];
    be.render(&cam_front(), &batches).expect("render");
    let (w, h, img) = be.readback_rgba().expect("readback");
    assert_eq!((w, h), (SIZE, SIZE));
    img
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
fn textur_knoten_tappt_wie_die_cpu_referenz() {
    if !gpu_da() {
        return;
    }
    let pfad = textur_datei("beleg");
    let pfadtext = pfad.to_string_lossy().into_owned();
    let doc = doc_textur(&pfadtext);

    // Tor 1a: CPU-Referenz — die dekodierten Vorlagen liefern an
    // u=0.25 reines Rot, an u=0.75 reines Gruen (Kante weit genug
    // weg, beide Texel-Anker fallen in je eine Haelfte).
    let bild = image::open(&pfad).expect("png lesen").to_rgba8();
    let (b, h) = (bild.width(), bild.height());
    let rgba: Vec<u8> = bild.into_raw();
    let tast_rot = Taster {
        pfad: pfadtext.clone(),
        rgba: rgba.clone(),
        breite: b,
        hoehe: h,
        uv: [0.25, 0.5],
        ..Default::default()
    };
    let Wert::Farbe(rot) = doc.werten_getastet(1, &tast_rot).expect("getastet") else {
        unreachable!("textur liefert farbe")
    };
    assert!(
        rot[0] > 0.99 && rot[1] < 0.01 && rot[2] < 0.01,
        "CPU rot: {rot:?}"
    );
    let tast_gruen = Taster {
        uv: [0.75, 0.5],
        ..tast_rot
    };
    let Wert::Farbe(gruen) = doc.werten_getastet(1, &tast_gruen).expect("getastet") else {
        unreachable!("textur liefert farbe")
    };
    assert!(gruen[1] > 0.99 && gruen[0] < 0.01, "CPU gruen: {gruen:?}");

    // Tor 1b: Dieselbe Bindung auf der GPU — Pixel 48 (u=0.25) rot,
    // Pixel 80 (u=0.75) gruen. Der Textur-Knoten sitzt am basis-
    // Ausgang; fs_graph multipliziert die Batch-Albedo ein zweites
    // Mal — 0 und 1 sind Fixpunkte, die Farbigkeit bleibt.
    let text = doc.wgsl().expect("kompiliert");
    let img = malen(Some(&text), Some(&pfad));
    let (lr, lg, lb) = pixel(&img, 48, 64);
    assert!(
        lr > 100 && lg < 40 && lb < 40,
        "GPU links rot: ({lr},{lg},{lb})"
    );
    let (rr, rg, rb) = pixel(&img, 80, 64);
    assert!(
        rg > 100 && rr < 40 && rb < 40,
        "GPU rechts gruen: ({rr},{rg},{rb})"
    );

    // Tor 2: Ohne gebundene Textur tappt der Knoten weiss — der
    // GPU-Neutralwert — das Bild bleibt neutral hellgrau.
    let leer = malen(Some(&text), None);
    let (n_r, n_g, n_b) = pixel(&leer, 48, 64);
    assert!(n_r > 80, "Platte gezeichnet: r={n_r}");
    assert!(
        n_r.abs_diff(n_g) < 8 && n_r.abs_diff(n_b) < 8,
        "Weiss-Tastung ist neutral: ({n_r},{n_g},{n_b})"
    );

    // Tor 3: Zwei Frames derselben Bindung — Bit fuer Bit gleich.
    let zweiter = malen(Some(&text), Some(&pfad));
    assert_eq!(img, zweiter, "gebundene Textur-Frames sind bitidentisch");

    let _ = std::fs::remove_file(&pfad);
}

/// M16 Kiste 5 — Fugendicht: dieselbe Karte, ueber uv 0..2 gespannt,
/// muss die zweite Kachel exakt wie die erste tappe (Repeat statt
/// Klemme). Die Links-Rechts-Schlichte ist der Gegenbeweis: klemmte
/// der Sampler, fiele u=1.25 ans rechte Randtexel — Gruen statt Rot.
#[test]
fn kachel_wrapt_ohne_naht() {
    if !gpu_da() {
        return;
    }
    let pfad = textur_datei("kachel");
    let pfadtext = pfad.to_string_lossy().into_owned();
    let doc = doc_textur(&pfadtext);
    let text = doc.wgsl().expect("kompiliert");

    // CPU-Referenz: eingewickelte uv tappen bitgleich — u und u+1
    // sind fuers Einwickeln dasselbe.
    let bild = image::open(&pfad).expect("png lesen").to_rgba8();
    let rgba = bild.as_raw().clone();
    let tast = Taster {
        pfad: pfadtext.clone(),
        rgba,
        breite: bild.width(),
        hoehe: bild.height(),
        uv: [0.25, 0.5],
        ..Default::default()
    };
    let Wert::Farbe(erste) = doc.werten_getastet(1, &tast).expect("getastet") else {
        unreachable!("textur liefert farbe")
    };
    let zweite = Taster {
        uv: [1.25, 1.5],
        ..tast
    };
    let Wert::Farbe(fort) = doc.werten_getastet(1, &zweite).expect("getastet") else {
        unreachable!("textur liefert farbe")
    };
    for k in 0..4 {
        assert!(
            (erste[k] - fort[k]).abs() < 1e-6,
            "CPU wickelt ein: {erste:?} vs {fort:?}"
        );
    }

    // GPU: u=0.25 (Pixel 40) und u=1.25 (Pixel 72) liegen eine Kachel
    // auseinander — beide muessen Rot zeigen, gleich hell. Bei Klemme
    // waere Pixel 72 Gruen (Randtexel rechts).
    let img = malen_mit(&placette_kachel(), Some(&text), Some(&pfad));
    let (a_r, a_g, a_b) = pixel(&img, 40, 64);
    let (b_r, b_g, b_b) = pixel(&img, 72, 64);
    assert!(
        a_r > 100 && a_g < 60,
        "Kachel 1 bei u=0.25: rot ({a_r},{a_g},{a_b})"
    );
    assert!(
        b_r > 100 && b_g < 60,
        "Kachel 2 bei u=1.25: rot, nicht geklemmt ({b_r},{b_g},{b_b})"
    );
    assert!(
        a_r.abs_diff(b_r) <= 2 && a_g.abs_diff(b_g) <= 2 && a_b.abs_diff(b_b) <= 2,
        "Naht ist fugendicht: ({a_r},{a_g},{a_b}) vs ({b_r},{b_g},{b_b})"
    );
    // Und die gruenen Haelften wiederholen sich ebenso.
    let (c_r, c_g, c_b) = pixel(&img, 56, 64);
    let (d_r, d_g, d_b) = pixel(&img, 88, 64);
    assert!(
        c_g > 100 && d_g > 100,
        "Gruen kachelt ebenfalls: {c_g} {d_g}"
    );
    assert!(
        c_r.abs_diff(d_r) <= 2 && c_g.abs_diff(d_g) <= 2 && c_b.abs_diff(d_b) <= 2,
        "zweite Gruen-Kachel bitnah: ({c_r},{c_g},{c_b}) vs ({d_r},{d_g},{d_b})"
    );

    let _ = std::fs::remove_file(&pfad);
}
