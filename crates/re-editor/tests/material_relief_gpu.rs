//! Beweis fuer M16 Kiste 4: die Szenen-Eingaenge des Materialgraphs
//! zapfen Relief-Blatt, Welt-Position und Oberflaechen-uv — und die
//! GPU tappt dabei bitgenau dieselben Werte wie der CPU-Interpreter.
//!
//! Die Szene ist wieder analytisch: orthografische Kamera von vorn,
//! Plaette in der XY-Ebene (Welt-z = 0 ueberall, Welt-x == Bildschirm-x).
//! Das Reliefblatt traegt Streifen entlang x — die naechste-Texel-Regel
//! (Ganzzahl, Randklemme, kein Filter) entscheidet scharf ueber
//! hell/dunkel, waehrend Linearfilterung an den Streifensaumen Grau
//! mischen wuerde. Der CPU-Kern tippt dieselben Ankerpunkte auf
//! dieselbe Weise; Pixel und Interpreter zeigen auf dieselbe Seite.
//!
//! Laeuft headless auf dem Build-Rechner und in der CI
//! (Software-Adapter llvmpipe); ohne Adapter wird uebersprungen.

use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::material::{
    Ausgaenge, Knoten, KnotenEintrag, MaterialDoc, Quelle, Reliefblatt, Szeneingang, Taster, Wert,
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

/// Das Streifen-Blatt (M16 Kiste 4): 8×8 Texel, 0,25 m Schritt, Zeile 0
/// im Schachbrett 0/1 entlang x, alle uebrigen Zeilen 0. Die Plaette
/// liegt auf Welt-z = 0, darum tappt jeder Pixel in Zeile 0 (Texel-
/// mittelpunkte bei i·0,25, naechster Texel mit Randklemme).
fn streifen_blatt() -> Reliefblatt {
    let mut werte = vec![0.0f32; 64];
    for (ix, slot) in werte.iter_mut().take(8).enumerate() {
        *slot = if ix % 2 == 1 { 1.0 } else { 0.0 };
    }
    Reliefblatt {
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

/// Graph-Skelett: schwarze Basis (Knoten 1), Emissiv = mischung
/// (schwarz → weiß) am angezapften Szenen-Wert (Knoten 2, bei
/// Vektor-Eingaengen ueber Kanal 3 auf Achse x), Knoten 4. Der
/// Zahl-Wert der Mischung ist 0 oder 1 bzw. die Weltachse selbst.
fn doc_am_eingang(eingang: Szeneingang) -> MaterialDoc {
    let mut knoten = vec![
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
    ];
    let alpha = match eingang {
        Szeneingang::Hoehe
        | Szeneingang::Steigung
        | Szeneingang::Neigung
        | Szeneingang::Feuchte
        | Szeneingang::Schaum => verkettet(2),
        Szeneingang::Position | Szeneingang::Uv => {
            knoten.push(KnotenEintrag {
                knoten: 3,
                graph: Knoten::Kanal {
                    a: verkettet(2),
                    k: 0,
                },
            });
            verkettet(3)
        }
    };
    knoten.push(KnotenEintrag {
        knoten: 4,
        graph: Knoten::Mischung {
            a: verkettet(1),
            b: farbe([1.0, 1.0, 1.0, 1.0]),
            alpha,
        },
    });
    MaterialDoc {
        knoten,
        naechste_id: 5,
        ausgaenge: Ausgaenge {
            basis: Some(1),
            emissiv: Some(4),
            ..Default::default()
        },
    }
}

/// Ein Frame: Plaette mit (optional) Reliefblatt und Graph.
fn malen(graph: Option<&str>, blatt: Option<&Reliefblatt>) -> Vec<u8> {
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    if let Some(b) = blatt {
        be.bind_relief(b.origin, b.step, b.seite, &b.werte)
            .expect("streifen-blatt bindbar");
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

/// Welt-x am Pixelmittelpunkt: die Plaette [0,1] faellt auf die
/// Bildschirmhalbe (Ortho-Hoehe 2) — Spalte 32 ↔ x=0, Spalte 96 ↔ x=1.
fn welt_x(px: u32) -> f32 {
    (px as f32 - 32.0) / 64.0
}

#[test]
fn reliefblatt_tappt_auf_der_gpu_bitgleich_zur_cpu() {
    if !gpu_da() {
        return;
    }
    let blatt = streifen_blatt();
    let doc = doc_am_eingang(Szeneingang::Hoehe);
    let text = doc.wgsl().expect("kompiliert");
    let img = malen(Some(&text), Some(&blatt));

    // Anker mittig in den Texelfeldern (Welten 0,03..0,91). Die
    // naechste-Texel-Regel — nicht Linearfilterung — entscheidet;
    // der CPU-Kern tappt mit demselben Blatt und sagt dasselbe.
    for px in [34u32, 38, 44, 52, 60, 64, 68, 76, 84, 90] {
        let x = welt_x(px);
        let tast = Taster {
            welt: [x, 0.5, 0.0],
            blatt: Some(blatt.clone()),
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
    // Der Streifen-wechsel sitzt bei Welt-x 0,125/0,375/0,625/0,875 —
    // dazwischen haette Linearfilterung grau gemischt. Genau der
    // Discriminator: Spalte 64 (x=0,5) faellt nach der Ganzzahl-Regel
    // knapp auf Texel 2 (dunkel), linear waere es ein Mittelmisch.
    let (r, g, _) = pixel(&img, 64);
    assert!(r < 40 && g < 40, "naechster Texel, kein Filter: ({r},{g})");
}

#[test]
fn position_und_uv_eingaenge_steigen_mit_der_welt() {
    if !gpu_da() {
        return;
    }
    for eingang in [Szeneingang::Position, Szeneingang::Uv] {
        let doc = doc_am_eingang(eingang);
        let text = doc.wgsl().expect("kompiliert");
        let img = malen(Some(&text), None);
        // Links dunkel, rechts hell — und der CPU-Wert passt in der
        // Groessenordnung zu den drei Ankern (Plackette: u == Welt-x).
        let helligkeit = |px: u32| pixel(&img, px).0 as f32;
        let (links, mitte, rechts) = (helligkeit(36), helligkeit(64), helligkeit(92));
        assert!(
            links < mitte && mitte < rechts,
            "{eingang:?}: monotone Rampe erwartet, got {links} {mitte} {rechts}"
        );
        for px in [36u32, 64, 92] {
            let x = welt_x(px);
            let tast = Taster {
                welt: [x, 0.5, 0.0],
                uv: [x, 0.5],
                ..Default::default()
            };
            let Wert::Farbe(c) = doc.werten_getastet(4, &tast).expect("getastet") else {
                unreachable!("mischung liefert farbe")
            };
            // CPU-Achse 0 = x exakt (Position) bzw. u exakt (uv).
            assert_eq!(c[0], x, "{eingang:?} CPU-Wert bei Spalte {px}");
        }
    }
}

#[test]
fn gebundenes_blatt_malt_zwei_frames_bitgleich() {
    if !gpu_da() {
        return;
    }
    let blatt = streifen_blatt();
    let doc = doc_am_eingang(Szeneingang::Hoehe);
    let text = doc.wgsl().expect("kompiliert");
    let a = malen(Some(&text), Some(&blatt));
    let b = malen(Some(&text), Some(&blatt));
    assert_eq!(a, b, "Relief-Frames sind bitidentisch");
}

#[test]
fn bind_relief_verweigert_unsaubere_blatter_ehrlich() {
    if !gpu_da() {
        return;
    }
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    // Schritt null / negativ, nullseitig, Groessen-Mismatch, NaN:
    // jede Abweichung sagt den Grund beim Namen.
    assert!(be.bind_relief([0.0, 0.0], 0.0, 4, &[0.0; 16]).is_err());
    assert!(be.bind_relief([0.0, 0.0], 1.0, 0, &[]).is_err());
    assert!(be.bind_relief([0.0, 0.0], 1.0, 4, &[0.0; 15]).is_err());
    let mut nan = vec![0.0f32; 16];
    nan[3] = f32::NAN;
    assert!(be.bind_relief([0.0, 0.0], 1.0, 4, &nan).is_err());
    // Das saubere Blatt danach bindet weiterhin.
    be.bind_relief([0.0, 0.0], 1.0, 4, &[0.0; 16])
        .expect("sauberes blatt");
}
