//! Beweis fuer M16 Kiste 8: Anisotropie wirkt, wo sie versprochen ist.
//!
//! Der Kachel-Sampler (`samp_kachel`, 8-fach geklemmt) ist der einzige
//! Pfade-Sampler mit Mip-Kette — Material-, Terrain- und Splat-Graph
//! tappen durch ihn. Diese Suite misst das Versprechen der Roadmap:
//! „ground stays legible at grazing angles". Eine Streifenkarte
//! (Periode eine halbe Weltkachel) liegt flach in der Landschaft;
//! eine Perspektiv-Kamera blickt aus 90 cm Hoehe fast horizontal
//! darueber hin. Am Horizont komprimiert die Tiefe die Tastreihen
//! um den Faktor ~20 gegen die Querreihen — isotropes Mip-Steigen
//! muesste die Streifen dort zu rosa Brei mitteln (Streifenperiode
//! unter einem Anisotropie-Flecken). Haelt die GPU vollen Rot↔Weiss-
//! Ausschlag und Dutzende Uebergange, filtert sie anisotrop.
//!
//! Ehrlichkeits-Riegel: meldet der Adapter kein
//! `ANISOTROPIC_FILTERING` (Backend klemmt dann auf 1), gibt der Test
//! die Erwartung frei statt zu scheitern — `anisotropie_stufe()` ist
//! die dafuer geeichte Fuehler-Tuer. Meer und Schaum sind rein
//! prozedural (kein Sampler), die Basis-Pipeline bleibt bewusst auf
//! Mip 0 festgenagelt (CPU-Paritaet) — beides ist hier nichts zu
//! beweisen, sondern die dokumentierte Grenze.
//!
//! Laeuft headless (Software-Adapter llvmpipe); ohne Adapter wird
//! uebersprungen, nie gefaelscht.

use image::RgbaImage;
use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::material::{Ausgaenge, Knoten, KnotenEintrag, MaterialDoc, Quelle, Wert};
use re_editor::terrain::{boden_graph, SplatRegel};
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;

const SIZE: u32 = 256;

fn karte_als_bytes(farbe: fn(u32) -> [u8; 3]) -> Vec<u8> {
    let bild = RgbaImage::from_fn(64, 64, |x, _| {
        let c = farbe(x);
        image::Rgba([c[0], c[1], c[2], 255])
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

/// Vertikale Halbreiz-Streifen: Periode 16 Texel — bei zwei Metern
/// Kartenkante eine halbe Weltmeter Streifenperiode.
fn streifen(x: u32) -> [u8; 3] {
    if x % 16 < 8 {
        [255, 0, 0]
    } else {
        [255, 255, 255]
    }
}

fn blau(_x: u32) -> [u8; 3] {
    [0, 0, 255]
}

/// Streifenkarte durch die Ansicht-Route: `kachelung` (2 m) speist
/// `schicht`, Maske 0 tappt immer Karte 0.
fn doc_streifen() -> MaterialDoc {
    MaterialDoc {
        knoten: vec![
            KnotenEintrag {
                knoten: 1,
                graph: Knoten::Kachelung {
                    teilung: Quelle::Direkt {
                        wert: Wert::Zahl(2.0),
                    },
                },
            },
            KnotenEintrag {
                knoten: 2,
                graph: Knoten::Schicht {
                    maske: Quelle::Direkt {
                        wert: Wert::Zahl(0.0),
                    },
                    uv: Quelle::Verkettet { knoten: 1 },
                    karte_a: 0,
                    karte_b: 1,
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

fn grund_mat() -> Material {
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

/// Flach liegende Grund-Platte (Welt-xz), uves null — getappt wird
/// ueber die Weltlage (`kachelung`).
fn grund() -> Mesh {
    Mesh {
        name: "grabens-grund".into(),
        positions: vec![
            [-12.0, 0.0, 0.5],
            [12.0, 0.0, 0.5],
            [12.0, 0.0, 40.0],
            [-12.0, 0.0, 40.0],
        ],
        normals: Some(vec![[0.0, 1.0, 0.0]; 4]),
        uvs: Some(vec![[0.0, 0.0]; 4]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// Kamera aus 90 cm fast horizontal ueber die Platte: der Grund
/// fuellt die untere Bildhaelfte, unmittelbar unterm Horizont
/// (Zeile ~124) stapelt die Tiefenkompression das Anisotropie-Verhaeltnis.
fn cam_graben() -> Camera {
    let mut c = Camera::perspective(
        glam::Vec3::new(0.0, 0.9, 0.0),
        glam::Vec3::new(0.0, 0.5, 10.0),
        glam::Vec3::Y,
        50f32.to_radians(),
        1.0,
    );
    c.clear_color = [0.02, 0.03, 0.05, 1.0];
    c
}

/// gibt es auf diesem Laufer uberhaupt einen Adapter? (CI-Laufer ohne
/// GPU fahren die Nachbarsuiten so: ueberspringen, nie vortauschen.)
fn gpu_da() -> bool {
    let mut be = WgpuBackend::new();
    let ok = be.init().is_ok();
    if !ok {
        eprintln!("kein Adapter — Test uebersprungen");
    }
    ok
}

/// Streifenbild malen — `terrain` waehlt die Route: Ansicht (false)
/// oder Terrain-Programm (true). Das Splat-Set traegt beide Schichten.
fn graben_malen(terrain: bool, text: &str) -> Vec<u8> {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        return Vec::new(); // Adapter weggegangen, seit gpu_da() fragte
    }
    let stufe = be.anisotropie_stufe();
    if stufe < 8 {
        eprintln!("adapter ohne anisotropie-filterung (stufe {stufe}) — Test uebersprungen");
        return Vec::new();
    }
    be.resize(SIZE, SIZE);
    let gras = karte_als_bytes(streifen);
    let fels = karte_als_bytes(if terrain { blau } else { streifen });
    be.bind_splats_bytes(&[&gras, &fels])
        .expect("Splat-Set bindbar");
    if terrain {
        be.bind_terrain_graph(Some(text));
    } else {
        be.bind_material_graph(Some(text));
    }
    let mat = grund_mat();
    let mesh = grund();
    let batches = vec![DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
        terrain,
    }];
    be.render(&cam_graben(), &batches).expect("render");
    let (w, h, img) = be.readback_rgba().expect("readback");
    assert_eq!((w, h), (SIZE, SIZE));
    img
}

/// G-Kanal-Profil einer Pixelreihe: Streifen modulieren G (rot hat
/// G 0, weiss G 227 nach Licht), G ist also der Kontrast-Kanal.
fn profil(img: &[u8], y: u32) -> (u8, u8, usize) {
    let reihe: Vec<u8> = (0..SIZE)
        .map(|x| img[((y * SIZE + x) as usize) * 4 + 1])
        .collect();
    let lo = *reihe.iter().min().unwrap();
    let hi = *reihe.iter().max().unwrap();
    let ueb = reihe
        .windows(2)
        .filter(|w| w[0].abs_diff(w[1]) > 40)
        .count();
    (lo, hi, ueb)
}

#[test]
fn ansicht_route_haelt_streifen_im_graben_scharf() {
    if !gpu_da() {
        return;
    }
    let text = doc_streifen().wgsl().expect("kompiliert");
    let img = graben_malen(false, &text);
    if img.is_empty() {
        return; // Adapter ohne Anisotropie — Erwartung frei, nie gefaelscht.
    }

    // Nahe Bildhaelfte: Streifen müssen sowieso scharf sein (Plausibilität).
    let (lo, hi, ueb) = profil(&img, 200);
    assert!(
        hi - lo > 180 && ueb > 12,
        "Nahbereich scharf: {lo}..{hi}, {ueb} Ueberg."
    );

    // Grabungs-Band direkt unterm Horizont (Zeilen 130..144, Welt-
    // tiefe 15 bis 30 m): das Tiefen-Querverhaeltnis liegt hier bei
    // ~20 — isotropes Mip kaeme auf Stufe ~6, die halbmeter Streifen
    // wuerden zu rosa Brei mitteln (Ausschlag ~0, keine Uebergange).
    // Waehlt der Sampler anisotrop (Minor-Achse 8-fach enger), bleibt
    // der volle Rot↔Weiss-Ausschlag stehen.
    for y in [130u32, 134, 138, 142] {
        let (lo, hi, ueb) = profil(&img, y);
        assert!(
            hi - lo > 180 && ueb >= 40,
            "Zeile {y} (Grabungsband): amp {} ueb {ueb} — isotrope Mip-Mittlung \
             haette amp ~0; AF muss die Streifen halten",
            hi - lo
        );
    }

    // Und der Horizont selbst ist nicht der Beweis: darueber liegt
    // Clear-Farbe — der Grund endet bei Welt-z 40.
    let (lo, hi, _) = profil(&img, 120);
    assert!(hi - lo < 8, "ueber dem Grund nur Himmel: {lo}..{hi}");
}

#[test]
fn bodenprogramm_splattet_scharf_im_graben() {
    // Derselbe Beweis auf dem Fenster-Weg: kuratiertes
    // Terrain-Programm (boden_graph, Kachelung 0,25 m), flacher Grund
    // — Maske 0, also durchgehend Gras-Schicht. Die Fels-Schicht ist
    // rein blau; erscheinendes Blau waere ein Masken- oder
    // Routingfehler, kein Schaerfe-Thema.
    if !gpu_da() {
        return;
    }
    let text = boden_graph(&SplatRegel::default())
        .wgsl()
        .expect("kompiliert");
    let img = graben_malen(true, &text);
    if img.is_empty() {
        return;
    }
    // Die 0,25-m-Kachelung komprimiert die Streifenperiode auf 6,25 cm —
    // scharf bleibt sie erst ab mittleren Blickwinkeln. Gemessen wird das
    // mittlere Grabungsband (Zeilen 170..200, ~12 bis 3,5 m Tiefe):
    // Verhaeltnis Tiefe/Quer ~8 bis 12 — jenseits der isotropen
    // Mittlungs-Schwelle, innerhalb der 8-fach-Anisotropie.
    let (lo_nah, hi_nah, _) = profil(&img, 240);
    assert!(hi_nah - lo_nah > 120, "Vordergrund: {lo_nah}..{hi_nah}");
    let scharf = (170u32..=200)
        .filter(|&y| {
            let (lo, hi, ueb) = profil(&img, y);
            hi - lo > 120 && ueb >= 8
        })
        .count();
    assert!(
        scharf >= 8,
        "im Band 170..200 müssen >= 8 Reihen Streifen halten (AF), scharf: {scharf}"
    );
    // Blaue Fels-Schicht quert nirgends (Flaeche → Maske 0 → Gras).
    let fels = (0..SIZE)
        .flat_map(|y| (0..SIZE).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            let i = ((y * SIZE + x) as usize) * 4;
            img[i + 2] > 120 && img[i] < 60 && img[i + 1] < 60
        })
        .count();
    assert_eq!(fels, 0, "kein Blau der Fels-Schicht auf flachem Grund");
}

#[test]
fn graben_frames_sind_bitidentisch() {
    if !gpu_da() {
        return;
    }
    let text = doc_streifen().wgsl().expect("kompiliert");
    let erster = graben_malen(false, &text);
    if erster.is_empty() {
        return;
    }
    let zweiter = graben_malen(false, &text);
    assert_eq!(erster, zweiter, "zwei Grabungs-Frames bitidentisch");
}
