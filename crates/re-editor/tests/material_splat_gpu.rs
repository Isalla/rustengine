//! Beweis fuer M16 Kiste 6: Splat-Kacheln — `kachelung` zerlegt die
//! Weltlage, `schicht` miszt zwei Karten des am Viewport gebundenen
//! Splat-Arrays — auf der GPU so wie die CPU-Referenz tappt.
//!
//! Szene wie in Box AE: Ortho-Kamera von vorn, Plaette in der XY-Ebene
//! (Welt-x von 0 bis 1). Der Graph zapft NUR das Splat-Array — die
//! Batch-Albedo bleibt ungebunden, damit keine zweite Multiplikation
//! das Bild veraendert.
//!
//! Tor 1: Maske 0 / 0.5 / 1 an einfarbigen Schichten — Rot, Rot+Gruen,
//!   Gruen; die CPU-Referenz liefert dieselbe Mischformel.
//! Tor 2: Kachel-Wrap durch das Array — ueber uv 0..2 (teilung 0.5)
//!   muss die zweite Kachel exakt wie die erste tappen; klemmte der
//!   Sampler, faele u=1.25 ans gruene Randtexel statt aufs rote.
//! Tor 3: ohne gebundenes Set haelt die weisse Fallback-Schicht —
//!   neutral grau, ehrlich; zwei Frames sind bitidentisch.
//!
//! Laeuft headless (Software-Adapter llvmpipe); ohne Adapter wird
//! uebersprungen, nie gefaelscht.

use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::material::{
    Ausgaenge, Kachelvorlage, Knoten, KnotenEintrag, MaterialDoc, Quelle, Taster, Wert,
};
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;

const SIZE: u32 = 128;
const KANTE: u32 = 16;

/// Plaette in der XY-Ebene, Normal +z. Die Mesh-uv sind Absicht null —
/// der Graph kachelt ausschliesslich nach Welt-xz (`kachelung`).
fn placette() -> Mesh {
    Mesh {
        name: "plaette-splat".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [0.0, 0.0], [0.0, 0.0], [0.0, 0.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// Ortho-Kamera gerade von vorn: Welt-x == Bildschirm-x, Plaette von
/// Pixel 32 bis 96 — u = welt.x / teilung, bei teilung 0.5 laeuft sie
/// von 0 bis 2 (Pixel 40 → u=0.25, Pixel 72 → u=1.25).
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

/// Splat-Szene ohne Batch-Albedo — der Graph soll allein sprechen.
fn scenen_material() -> Material {
    Material {
        name: String::new(),
        base_color: [1.0, 1.0, 1.0, 1.0],
        metallic: 0.0,
        roughness: 0.5,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    }
}

/// Schlichte Splat-Karte als PNG: `mal` liefert RGBA je Texel. Der
/// Namenszusatz haelt die Paralleltests von Testbinaries auseinander —
/// dieselbe Lehre wie in Box AE (Temp-Dateien je Test).
fn splat_datei(zusatz: &str, mal: impl Fn(u32, u32) -> [u8; 4] + Sync) -> std::path::PathBuf {
    let pfad = std::env::temp_dir().join(format!("re-splat-{zusatz}{}.png", std::process::id()));
    let bild = image::RgbaImage::from_fn(KANTE, KANTE, |x, y| image::Rgba(mal(x, y)));
    bild.save(&pfad).expect("png schreiben");
    pfad
}

fn rot(_x: u32, _y: u32) -> [u8; 4] {
    [255, 0, 0, 255]
}

fn gruen(_x: u32, _y: u32) -> [u8; 4] {
    [0, 255, 0, 255]
}

/// Karte mit Senkrechter-Schlichte: links Rot, rechts Gruen.
fn schlichte(x: u32, _y: u32) -> [u8; 4] {
    if x < KANTE / 2 {
        rot(0, 0)
    } else {
        gruen(0, 0)
    }
}

/// Graph: kachelung(teilung) speist die uv der schicht, die Maske ist
/// direkt gesetzt; der Schicht-Knoten haengt am basis-Ausgang.
fn doc_splat(maske: f32, teilung: f32, karte_a: u32, karte_b: u32) -> MaterialDoc {
    MaterialDoc {
        knoten: vec![
            KnotenEintrag {
                knoten: 1,
                graph: Knoten::Kachelung {
                    teilung: Quelle::Direkt {
                        wert: Wert::Zahl(teilung),
                    },
                },
            },
            KnotenEintrag {
                knoten: 2,
                graph: Knoten::Schicht {
                    maske: Quelle::Direkt {
                        wert: Wert::Zahl(maske),
                    },
                    uv: Quelle::Verkettet { knoten: 1 },
                    karte_a,
                    karte_b,
                },
            },
        ],
        naechste_id: 3,
        ausgaenge: Ausgaenge {
            basis: Some(2),
            ..Default::default()
        },
    }
}

/// Ein Frame: Graph gebunden, Splat-Set optional — dasselbe Bindungs-
/// spiel, das spaeter das Fenster spielt (`bind_splats` wie `bind_relief`).
fn malen(graph: &str, set: Option<&[String]>) -> Vec<u8> {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    be.bind_material_graph(Some(graph));
    match set {
        Some(pfade) => be.bind_splats(pfade).expect("Splat-Set bindbar"),
        None => be.bind_splats(&[]).expect("Fallback-Bindung"),
    }
    let mat = scenen_material();
    let mesh = placette();
    let batches = vec![DrawBatch {
        mesh: &mesh,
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

/// Dekodierte Vorlage fuer die CPU-Referenz.
fn vorlage(pfad: &std::path::Path) -> Kachelvorlage {
    let bild = image::open(pfad).expect("png lesen").to_rgba8();
    Kachelvorlage {
        breite: bild.width(),
        hoehe: bild.height(),
        rgba: bild.into_raw(),
    }
}

#[test]
fn schicht_mischt_die_schichten_wie_die_cpu() {
    if !gpu_da() {
        return;
    }
    let a = splat_datei("fest-a", rot);
    let b = splat_datei("fest-b", gruen);
    let set: Vec<String> = vec![
        a.to_string_lossy().into_owned(),
        b.to_string_lossy().into_owned(),
    ];

    // Tor 1a: CPU-Referenz — einfarbige Schichten, Maske 0.5 mischt
    // exakt die Haelfte (0 und 1 sind Fixpunkte der sRGB-Kurve).
    let doc = doc_splat(0.5, 0.5, 0, 1);
    let tast = Taster {
        welt: [0.3, 0.0, 0.7],
        kacheln: vec![vorlage(&a), vorlage(&b)],
        ..Default::default()
    };
    let Wert::Farbe(mitte) = doc.werten_getastet(2, &tast).expect("getappt") else {
        unreachable!("schicht liefert farbe")
    };
    assert!(
        (mitte[0] - 0.5).abs() < 1e-6 && (mitte[1] - 0.5).abs() < 1e-6 && mitte[2] < 1e-6,
        "CPU-Mitte: {mitte:?}"
    );

    // Tor 1b: dieselbe Maske auf der GPU — Rot und Gruen je halb,
    // Blau unten; drei Masken-Stufen an festem Pixel 64.
    let mitte_img = malen(&doc.wgsl().expect("kompiliert"), Some(&set));
    let (mr, mg, mb) = pixel(&mitte_img, 64, 64);
    assert!(
        mr.abs_diff(mg) < 12 && mr > 90 && mb < mr / 3,
        "GPU-Mitte rot+gruen: ({mr},{mg},{mb})"
    );
    let null_img = malen(&doc_splat(0.0, 0.5, 0, 1).wgsl().unwrap(), Some(&set));
    let (nr, ng, nb) = pixel(&null_img, 64, 64);
    assert!(
        nr > 90 && ng < nr / 3 && nb < 40,
        "Maske 0 → rot: ({nr},{ng},{nb})"
    );
    let eins_img = malen(&doc_splat(1.0, 0.5, 0, 1).wgsl().unwrap(), Some(&set));
    let (er, eg, eb) = pixel(&eins_img, 64, 64);
    assert!(
        eg > 90 && er < eg / 3 && eb < 40,
        "Maske 1 → gruen: ({er},{eg},{eb})"
    );

    // Tor 3a: zwei Frames derselben Bindung — Bit fuer Bit gleich.
    let zweiter = malen(&doc.wgsl().expect("kompiliert"), Some(&set));
    assert_eq!(
        mitte_img, zweiter,
        "gebundene Splat-Frames sind bitidentisch"
    );

    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&b);
}

#[test]
fn splat_kachelt_ueber_die_naht() {
    if !gpu_da() {
        return;
    }
    // Karte A ist die Senkrechte-Schlichte (links Rot, rechts Gruen);
    // teilung 0.5 spannt ueber die Welt-x-Plaette uv 0..2 — zwei Kacheln.
    let a = splat_datei("kach-a", schlichte);
    let b = splat_datei("kach-b", gruen);
    let set: Vec<String> = vec![
        a.to_string_lossy().into_owned(),
        b.to_string_lossy().into_owned(),
    ];
    let doc = doc_splat(0.0, 0.5, 0, 1);
    let text = doc.wgsl().expect("kompiliert");

    // CPU-Referenz: u und u+1 tasten dank Wickel-Regel bitgleich.
    let tast = Taster {
        welt: [0.125, 0.0, 0.0],
        kacheln: vec![vorlage(&a), vorlage(&b)],
        ..Default::default()
    };
    let Wert::Farbe(erste) = doc.werten_getastet(2, &tast).expect("erste kachel") else {
        unreachable!()
    };
    let zweite = Taster {
        welt: [0.625, 0.0, 0.0],
        ..tast
    };
    let Wert::Farbe(zweite) = doc.werten_getastet(2, &zweite).expect("zweite kachel") else {
        unreachable!()
    };
    assert!(
        erste[0] > 0.99 && zweite[0] > 0.99,
        "CPU u=0.25/1.25 rot: {erste:?} {zweite:?}"
    );

    // GPU: Pixel 40 (u=0.25) und Pixel 72 (u=1.25) müssen dasselbe Rot
    // zeigen. Klemmte der Sampler, faele u=1.25 ans gruene Randtexel —
    // der Gegenbeweis, genau wie in Kiste 5 fuer die Batch-Albedo.
    let img = malen(&text, Some(&set));
    let (lr, lg, lb) = pixel(&img, 40, 64);
    let (rr, rg, rb) = pixel(&img, 72, 64);
    assert!(
        lr > 90 && lg < 60 && lb < 60,
        "erste Kachel rot: ({lr},{lg},{lb})"
    );
    assert!(
        rr > 90 && rg < 60 && rb < 60,
        "zweite Kachel rot: ({rr},{rg},{rb})"
    );
    // Und die rechte Haelfte jeder Kachel bleibt gruen (u=0.75/1.75).
    let (gr, gg, gb) = pixel(&img, 56, 64);
    assert!(gg > 90 && gr < 60, "Kachelmitte gruen: ({gr},{gg},{gb})");

    let _ = std::fs::remove_file(&a);
    let _ = std::fs::remove_file(&b);
}

#[test]
fn ohne_set_fallen_auf_weiss_zurueck() {
    if !gpu_da() {
        return;
    }
    let doc = doc_splat(0.5, 0.5, 3, 9); // Index ueber dem Fallback — Klemme
    let text = doc.wgsl().expect("kompiliert");
    let img = malen(&text, None);
    let (r, g, b) = pixel(&img, 64, 64);
    assert!(r > 80, "Platte gezeichnet: r={r}");
    assert!(
        r.abs_diff(g) < 8 && r.abs_diff(b) < 8,
        "weiss-Tastung ist neutral: ({r},{g},{b})"
    );
}
