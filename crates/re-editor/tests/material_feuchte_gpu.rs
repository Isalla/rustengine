//! Beweis fuer M17-B3: die Szenen-Eingaenge `feuchte` und `schaum`
//! zapfen Wertblaetter — und die GPU tappt bitgenau dieselben
//! Mattenwerte wie der CPU-Interpreter.
//!
//! Wieder analytisch: orthografische Kamera von vorn, Plaette in der
//! XY-Ebene (Welt-z = 0 ueberall), Matte mit Streifen entlang x. Die
//! naechste-Texel-Regel (Ganzzahl, Randklemme, kein Filter)
//! entscheidet scharf ueber hell/dunkel; Linearfilterung wuerde an
//! den Saumen grau mischen. Dazwischen sitzt der `band`-Knoten —
//! genau die Maske, die „Nasser Fels" spaeter ueber die Basis legt.
//! Ohne gebundenes Blatt haelt ein 1×1-Nullblatt die GPU-Bindung
//! (liest 0 ueberall), waehrend die CPU ehrlich verweigert —
//! asymmetrisch mit Absicht, wie beim Reliefblatt vorlebirt.
//!
//! Laeuft headless auf dem Build-Rechner und in der CI
//! (Software-Adapter llvmpipe); ohne Adapter wird uebersprungen.

use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::felsfeuchte::FelsMatte;
use re_editor::flachwasser::FlachKarte;
use re_editor::material::{
    Ausgaenge, Knoten, KnotenEintrag, MaterialDoc, Quelle, Szeneingang, Taster, Wert, Wertblatt,
};
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;

const SIZE: u32 = 128;

/// Plaette in der XY-Ebene, Normal +z, volle UV — Welt-z = 0.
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

/// Streifen-Matte: 8×8 Texel, 0,25 m Schritt, Zeile 0 nach Muster,
/// alle uebrigen Zeilen 0. Die Plaette liegt auf Welt-z = 0, darum
/// tappt jeder Pixel in Zeile 0.
fn streifen_blatt(muster: [f32; 8]) -> Wertblatt {
    let mut werte = vec![0.0f32; 64];
    werte[..8].copy_from_slice(&muster);
    Wertblatt {
        origin: [0.0, 0.0],
        step: 0.25,
        seite: 8,
        werte,
    }
}

fn farbe(f: [f32; 4]) -> Quelle {
    Quelle::Direkt {
        wert: Wert::Farbe(f),
    }
}

fn verkettet(id: u32) -> Quelle {
    Quelle::Verkettet { knoten: id }
}

/// Graph-Skelett: schwarze Basis (1), Szenen-Eingang (2), harte
/// Schwelle am Wert 0,5 (5), Emissiv = mischung schwarz→weiß nach
/// der Schwelle (4). Nass malt weiß, trocken schwarz — die Maske,
/// die `schicht` spaeter steuert, hier ohne Splat-Array bewiesen.
fn doc_am_eingang(eingang: Szeneingang) -> MaterialDoc {
    let knoten = vec![
        KnotenEintrag {
            knoten: 1,
            graph: Knoten::Farbe {
                farbe: [0.0, 0.0, 0.0, 1.0],
            },
        },
        KnotenEintrag {
            knoten: 2,
            graph: Knoten::Eingang { quelle: eingang },
        },
        KnotenEintrag {
            knoten: 5,
            graph: Knoten::Band {
                wert: verkettet(2),
                kante: 0.5,
                breite: 0.0,
            },
        },
        KnotenEintrag {
            knoten: 4,
            graph: Knoten::Mischung {
                a: verkettet(1),
                b: farbe([1.0, 1.0, 1.0, 1.0]),
                alpha: verkettet(5),
            },
        },
    ];
    MaterialDoc {
        knoten,
        naechste_id: 6,
        ausgaenge: Ausgaenge {
            basis: Some(1),
            emissiv: Some(4),
            ..Default::default()
        },
    }
}

/// Ein Frame: Plaette mit (optional) gebundenen Wertblaettern und Graph.
fn malen(graph: Option<&str>, feuchte: Option<&Wertblatt>, schaum: Option<&Wertblatt>) -> Vec<u8> {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    if let Some(b) = feuchte {
        be.bind_feuchte(b.origin, b.step, b.seite, &b.werte)
            .expect("feuchte-blatt bindbar");
    }
    if let Some(b) = schaum {
        be.bind_schaum(b.origin, b.step, b.seite, &b.werte)
            .expect("schaum-blatt bindbar");
    }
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
    be.render(&cam_front(), &batches).expect("render");
    let (w, h, img) = be.readback_rgba().expect("readback");
    assert_eq!((w, h), (SIZE, SIZE));
    img
}

/// Pixel-Anker: Mitte der Bildzeile, Spalte `ix`.
fn pixel(img: &[u8], ix: u32) -> (u8, u8, u8) {
    let i = ((SIZE / 2 * SIZE + ix) as usize) * 4;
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

/// Welt-x am Pixelmittelpunkt (Ortho: Spalte 32 ↔ x=0, Spalte 96 ↔ x=1).
fn welt_x(px: u32) -> f32 {
    (px as f32 - 32.0) / 64.0
}

#[test]
fn feuchte_eingang_tappt_auf_der_gpu_bitgleich_zur_cpu() {
    if !gpu_da() {
        return;
    }
    let blatt = streifen_blatt([0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0]);
    let doc = doc_am_eingang(Szeneingang::Feuchte);
    let text = doc.wgsl().expect("kompiliert");
    let img = malen(Some(&text), Some(&blatt), None);

    // Anker mittig in den Texelfeldern: der CPU-Kern tappt mit
    // demselben Blatt und sagt dasselbe wie das Pixel.
    for px in [34u32, 38, 44, 52, 60, 64, 68, 76, 84, 90] {
        let x = welt_x(px);
        let tast = Taster {
            welt: [x, 0.5, 0.0],
            feuchte: Some(blatt.clone()),
            ..Default::default()
        };
        let Wert::Farbe(c) = doc.werten_getastet(4, &tast).expect("getastet") else {
            unreachable!("mischung liefert farbe")
        };
        let (r, g, b) = pixel(&img, px);
        if c[0] < 0.5 {
            assert!(
                r < 40 && g < 40 && b < 40,
                "Pixel {px} soll dunkel: ({r},{g},{b})"
            );
        } else {
            assert!(
                r > 180 && g > 180 && b > 180,
                "Pixel {px} soll hell: ({r},{g},{b})"
            );
        }
    }
    // Discriminator gegen Linearfilterung: Spalte 57 (Welt-x 0,390625)
    // faellt nach der Ganzzahl-Regel auf Texel 2 (Muster 0 → dunkel),
    // ein linear gefilterter Tap waertete dort noch ~0,94 (hell).
    let (r, g, _) = pixel(&img, 57);
    assert!(r < 40 && g < 40, "naechster Texel, kein Filter: ({r},{g})");
}

#[test]
fn schaum_eingang_tappt_dieselbe_regel() {
    if !gpu_da() {
        return;
    }
    // Anderes Muster als der Feuchte-Tor — die Matte haengt am
    // Eingang, nicht an einem geteilten Blatt.
    let blatt = streifen_blatt([1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    let doc = doc_am_eingang(Szeneingang::Schaum);
    let text = doc.wgsl().expect("kompiliert");
    let img = malen(Some(&text), None, Some(&blatt));
    for px in [34u32, 38, 44, 52, 60, 64, 68, 76, 84, 90] {
        let x = welt_x(px);
        let tast = Taster {
            welt: [x, 0.5, 0.0],
            schaum: Some(blatt.clone()),
            ..Default::default()
        };
        let Wert::Farbe(c) = doc.werten_getastet(4, &tast).expect("getastet") else {
            unreachable!("mischung liefert farbe")
        };
        let (r, g, b) = pixel(&img, px);
        if c[0] < 0.5 {
            assert!(
                r < 40 && g < 40 && b < 40,
                "Pixel {px} soll dunkel: ({r},{g},{b})"
            );
        } else {
            assert!(
                r > 180 && g > 180 && b > 180,
                "Pixel {px} soll hell: ({r},{g},{b})"
            );
        }
    }
}

#[test]
fn zwei_frames_mit_matte_sind_bitgleich() {
    if !gpu_da() {
        return;
    }
    let blatt = streifen_blatt([0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0]);
    let doc = doc_am_eingang(Szeneingang::Feuchte);
    let text = doc.wgsl().expect("kompiliert");
    let a = malen(Some(&text), Some(&blatt), None);
    let b = malen(Some(&text), Some(&blatt), None);
    assert_eq!(a, b, "Wertblatt-Frames sind bitidentisch");
}

#[test]
fn ohne_blatt_liest_die_gpu_null_und_die_cpu_verweigert() {
    if !gpu_da() {
        return;
    }
    // GPU: das 1×1-Nullblatt haelt die Bindung — ueberall 0, die
    // Schwelle bei 0,5 faellt partout dunkel.
    let doc = doc_am_eingang(Szeneingang::Feuchte);
    let text = doc.wgsl().expect("kompiliert");
    let img = malen(Some(&text), None, None);
    for px in [34u32, 52, 64, 76, 90] {
        let (r, g, b) = pixel(&img, px);
        assert!(
            r < 40 && g < 40 && b < 40,
            "Nullblatt: Pixel {px} soll dunkel ({r},{g},{b})"
        );
    }
    // CPU: ohne Matte im Taster verweigert der Eingang ehrlich.
    let tast = Taster {
        welt: [0.3, 0.5, 0.0],
        ..Default::default()
    };
    assert!(
        doc.werten_getastet(4, &tast).is_err(),
        "feuchte ohne Blatt muss die CPU verweigern"
    );
}

#[test]
fn bind_wertblaetter_verweigern_unsaubere_matten_ehrlich() {
    if !gpu_da() {
        return;
    }
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    for tuer in 0..2 {
        let mut schritt = |o: [f32; 2], s: f32, n: u32, w: &[f32]| {
            if tuer == 0 {
                be.bind_feuchte(o, s, n, w)
            } else {
                be.bind_schaum(o, s, n, w)
            }
        };
        assert!(
            schritt([0.0, 0.0], 0.0, 4, &[0.0; 16]).is_err(),
            "schritt 0"
        );
        assert!(schritt([0.0, 0.0], 1.0, 0, &[]).is_err(), "seite 0");
        assert!(schritt([0.0, 0.0], 1.0, 4, &[0.0; 15]).is_err(), "laenge");
        let mut nan = vec![0.0f32; 16];
        nan[3] = f32::NAN;
        assert!(schritt([0.0, 0.0], 1.0, 4, &nan).is_err(), "NaN-Wert");
        // Danach bindet die saubere Matte weiterhin.
        schritt([0.0, 0.0], 1.0, 4, &[0.0; 16]).expect("saubere Matte nach Absagen weiter bindbar");
    }
}

#[test]
fn matte_und_flachkarte_backen_getreue_wertblaetter() {
    // Felsfeuchte: Texelzentren auf den Zellmitten (Anker + halbe
    // Masche), Raster und Werte wandeln exakt.
    let mut matte = FelsMatte::trocken(8, 0.5, [10.0, 20.0]).expect("matte");
    matte.feuchte[0] = 1.0;
    matte.feuchte[9] = 0.5; // Zelle (1,1) — Mitte [10,75 / 20,75]
    let blatt = matte.blatt();
    assert_eq!(blatt.origin, [10.25, 20.25]);
    assert_eq!(blatt.step, 0.5);
    assert_eq!(blatt.seite, 8);
    assert_eq!(blatt.wert([10.25, 20.25]), 1.0);
    assert_eq!(blatt.wert([10.75, 20.75]), 0.5);

    // Flachwasser: das Schaumfeld traegt dieselbe Regel, Anker von aussen.
    let karte = FlachKarte::setze(8, 1.0, 10.0, 0.0).expect("karte");
    let schaumblatt = karte.schaum_blatt([-40.0, -40.0]);
    assert_eq!(schaumblatt.origin, [-39.5, -39.5]);
    assert_eq!(schaumblatt.step, 1.0);
    assert_eq!(schaumblatt.seite, 8);
    assert_eq!(schaumblatt.wert([-39.5, -39.5]), 0.0); // jungferlich trocken
                                                       // Randklemme: weit aussen klemmt die Regel an den Rand, plaedt nicht.
    assert_eq!(schaumblatt.wert([999.0, -999.0]), 0.0);
}
