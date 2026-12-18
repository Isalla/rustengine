//! Beweis fuer M19 Box 2 (Sichtpuffer): die Geometrie-Zeichnung wirft
//! nur das gepackte Sicht-Wort (Meshlet 15 | Schiene 12 | Dreieck 5)
//! ins R32Uint-Target plus Tiefe, und `cs_vis` holt die Oberflaeche aus
//! Schluessel-Pool, Instanz-Tabelle, Material-Platte und Textur-Palette
//! in den G-Buffer — ADR-0003: derselbe Beleuchtungs-Pass, andere
//! Fetch-Stufe. Referenz ist der CPU-Spiegel `re_render::sichtpuffer`.
//!
//! Tor 1: der Graph fuehrt `d-vis` nach `d-hiz` und vor `d-light`.
//! Tor 2: der CPU-Spiegel faellt dasselbe Bild — Sicht-Wort fuer Wort
//!   exakt, Tiefe mit Kante, Randfaelle null.
//! Tor 3: der G-Buffer stimmt bytegenau mit `fetch` + `predict_gbuffer`
//!   (Hintergrund-Pixel auf Clear-Werten, Velocity schwarz).
//! Tor 4: ohne Palette malt der Sichtpfad kanalidentisch zum
//!   Meshlet-Pfad (Beleg: Mischung aus ist exakt das Record-Material).
//! Tor 5: die Palette routing — Schicht 0 rot, Schicht 1 gruen, ohne
//!   Schicht Konstante; der Spiegel sagt jede Faserbyte voraus.
//! Tor 6: ein gebundenes Materialprogramm mischt (mix 1, mix 0.5,
//!   mix 0 nebeneinander) — Zug um Zug zum Spiegel mit Graph-Ausgabe.
//!
//! Laeuft headless auf llvmpipe (devki und CI); ohne Adapter wird
//! uebersprungen, nie gefaelscht.

use re_core::mesh::Mesh;
use re_render::gdr::mesh_bounds;
use re_render::sichtpuffer::{
    self as vis, GraphOut, TextureArray, VisCamera, VisFrame, VisMaterial,
};
use re_render::{gdr as gdr_core, meshlet as msl_core, Camera, GfxBackend, ToneCurve};
use re_wgpu::{DeferredHdr, DeferredLight, GdrFrame, GdrInstance, WgpuBackend};

const W: u32 = 96;
const H: u32 = 96;

/// Platte in der XY-Ebene bei z = -3, Normale +z, konstante UV
/// (0.37, 0.73) — wie im CPU-Spiegel: Interpolations-Gewichte koennen
/// die Paritaet nicht brechen, und die Diagonale meidet Pixelzentren.
fn card() -> Mesh {
    Mesh {
        positions: vec![
            [-0.5, -0.375, -3.0],
            [0.5, -0.375, -3.0],
            [0.5, 0.375, -3.0],
            [-0.5, 0.375, -3.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.37, 0.73]; 4]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

fn camera() -> Camera {
    let view = glam::Mat4::look_at_rh(
        glam::Vec3::new(0.0, 0.0, 2.0),
        glam::Vec3::new(0.0, 0.0, -6.0),
        glam::Vec3::Y,
    );
    let proj = glam::Mat4::perspective_rh(0.6f32, 1.0, 0.5, 50.0);
    Camera {
        view,
        proj,
        clear_color: [0.02, 0.03, 0.05, 1.0],
    }
}

fn lights() -> Vec<DeferredLight> {
    vec![DeferredLight {
        position: [0.0, 0.0, 1.0],
        range: 1.0,
        color: [1.0, 0.6, 0.3],
        intensity: 8.0,
        cast_shadow: false,
    }]
}

fn hdr() -> DeferredHdr {
    DeferredHdr {
        exposure: 1.0,
        light_intensity: 5.0,
        curve: ToneCurve::Aces,
    }
}

/// Drei Schienen an einer Platte: A vorn Mitte, B vorn rechts ueber
/// A (naeher!), C dahinter links halb verdeckt.
fn instances() -> Vec<GdrInstance> {
    let t = |x: f32, z: f32| glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, z));
    vec![
        GdrInstance {
            world: t(0.0, 0.0),
            albedo: [0.5, 0.25, 0.75, 0.0],
            params: [102.0 / 255.0, 173.0 / 255.0, 0.0, 0.0],
            mesh: 0,
        },
        GdrInstance {
            world: t(0.35, -0.2),
            albedo: [1.0, 1.0, 1.0, 0.5],
            params: [180.0 / 255.0, 77.0 / 255.0, 0.0, 0.0],
            mesh: 0,
        },
        GdrInstance {
            world: t(-0.3, -0.5),
            albedo: [0.25, 0.5, 0.75, 0.0],
            params: [102.0 / 255.0, 200.0 / 255.0, 0.0, 0.0],
            mesh: 0,
        },
    ]
}

/// Dieselbe Tabelle als CPU-Kern-Instanzen — Huellen ueber
/// `mesh_bounds` auf der Meshlet-Huelle (identische Mathematik wie im
/// Upload des Adapters, Vorbild: meshlet.rs).
fn core_instances(
    geo: &msl_core::MeshletGeometry,
    insts: &[GdrInstance],
) -> Vec<gdr_core::GdrInstance> {
    insts
        .iter()
        .map(|i| {
            let range = &geo.ranges[i.mesh];
            let (center, half) = mesh_bounds(&i.world, range.local_min, range.local_max);
            gdr_core::GdrInstance {
                world: i.world,
                center,
                half,
                albedo: i.albedo,
                params: i.params,
                mesh: i.mesh as u32,
            }
        })
        .collect()
}

/// Die Indirect-Saetze der GPU als 20-Byte-Zeilen (Little-Endian) —
/// dieselbe Form, die `cs_msl` schreibt und der Spiegel liest.
fn arg_bytes(args: &[(u32, u32, u32, i32, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(args.len() * 20);
    for (index_count, instance_count, first_index, base_vertex, first_instance) in args {
        out.extend_from_slice(&index_count.to_le_bytes());
        out.extend_from_slice(&instance_count.to_le_bytes());
        out.extend_from_slice(&first_index.to_le_bytes());
        out.extend_from_slice(&(*base_vertex as u32).to_le_bytes());
        out.extend_from_slice(&first_instance.to_le_bytes());
    }
    out
}

/// Sichtpuffer-Raster aus GPU-Worten plus GPU-Depth.
fn gpu_frame(words: &[u32], depth: &[f32]) -> VisFrame {
    let mut f = VisFrame::new(W, H);
    f.buffer = words.to_vec();
    f.depth = depth.to_vec();
    f
}

/// Das gebundene Rot-Programm — Signatur genau wie der Generator-Kopf
/// aus re-editor (das Tor in crates/re-editor bindet das echte Kompilat).
const ROT_GRAPH: &str = r#"
struct MaterialAus {
    basis: vec4<f32>,
    metallisch: f32,
    rauh: f32,
    emissiv: vec4<f32>,
}

fn material_graph(uv: vec2<f32>, welt: vec3<f32>, hoehe: f32, steigung: f32, neigung: f32, feuchte: f32, schaum: f32) -> MaterialAus {
    return MaterialAus(vec4<f32>(1.0, 0.0, 0.0, 1.0), 0.0, 0.9, vec4<f32>(0.0, 0.0, 0.0, 1.0));
}
"#;

#[test]
fn sichtpuffer_malt_wort_fuer_wot_wie_der_spiegel() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(W, H);
    let cam = camera();
    let cb = card();
    let meshes: Vec<&Mesh> = vec![&cb];
    let geo = msl_core::build(&meshes);
    assert_eq!(geo.descs.len(), 1, "die Platte bleibt ein Ballen");
    let insts = instances();
    let li = lights();
    let h = hdr();
    let frame = GdrFrame::new(&meshes, &insts)
        .with_meshlets(&geo)
        .with_vis();

    // ── Tor 1: Reihenfolge — Materialisierung nach der Pyramide, vor
    // dem Licht (ADR-0003: derselbe Beleuchtungs-Pass).
    be.render_deferred(
        &cam,
        &[],
        h,
        &li,
        None,
        None,
        None,
        None,
        Some(&frame),
        None,
        None,
    )
    .expect("Sichtpuffer-Frame 1");
    assert_eq!(
        be.deferred_pass_order().expect("Pass-Folge"),
        [
            "d-cull",
            "d-msl",
            "d-geometry",
            "d-hiz",
            "d-vis",
            "d-light",
            "d-tonemap"
        ],
        "d-vis holt den G-Buffer zwischen Pyramide und Licht"
    );

    // ── Tor 2: der CPU-Spiegel faellt dasselbe Bild.
    let words = be.read_deferred_vis().expect("Sichtpuffer");
    let depth = be.read_deferred_depth().expect("Depth");
    let args = arg_bytes(&be.read_deferred_msl_args().expect("args"));
    let list = be.read_deferred_msl_list().expect("Liste");
    let keys = vis::build_keys(&geo).expect("Schluessel");
    let ci = core_instances(&geo, &insts);
    let vc = VisCamera {
        view_proj: cam.view_proj(),
        width: W,
        height: H,
    };
    let mut cpu = VisFrame::new(W, H);
    let rep = vis::resolve(&vc, &geo, &keys, &ci, &list, &args, &mut cpu).expect("Rastern");
    assert_eq!(
        rep.borderline, 0,
        "kein randlaeufiges Pixel — Szene ist exakt gelegt"
    );
    assert!(
        rep.shaded > 0,
        "der Spiegel schreibt (shaded {})",
        rep.shaded
    );
    let gpu = gpu_frame(&words, &depth);
    let cpu_n = cpu.buffer.iter().filter(|&&v| v != vis::VIS_EMPTY).count();
    let gpu_n = gpu.buffer.iter().filter(|&&v| v != vis::VIS_EMPTY).count();
    assert_eq!(cpu_n, gpu_n, "gleiche Menge geschriebener Pixel");
    let first = (0..(W * H) as usize).find(|&i| cpu.buffer[i] != gpu.buffer[i]);
    assert_eq!(first, None, "Sicht-Wort-Differenz bei {first:?}");
    assert!(
        cpu.buffer == gpu.buffer,
        "Sicht-Wort-Differenz: cpu-full={cpu_n} gpu-full={gpu_n} erster={first:?}",
    );
    let mut filled = 0usize;
    for (i, &word) in words.iter().enumerate() {
        if word != vis::VIS_EMPTY {
            filled += 1;
            let d = (gpu.depth[i] - cpu.depth[i]).abs();
            assert!(
                d < 1e-5,
                "Tiefe Pixel {i}: GPU {} vs CPU {}",
                gpu.depth[i],
                cpu.depth[i]
            );
            let (k, slot, prim) = gpu
                .decode((i as u32) % W, (i as u32) / W)
                .expect("dekodiert");
            assert!(
                k < geo.descs.len() as u32 && slot < 3 && prim < 2,
                "Wort dekodiert sauber"
            );
        }
    }
    // `shaded` zaehlt jede Schreib inklusive der uebermalten; die
    // Enddeckung ist die Summe der drei Platten minus ihrer Ueberlaeufe.
    assert!(
        filled > 700,
        "die Platten fuellen das Bild (gedeckt {filled})"
    );

    // ── Tor 3: G-Buffer bytegenau — `cs_vis` gegen `fetch` +
    // `predict_gbuffer`. Ohne Palette und ohne Graph gilt die Record-
    // Ebene; freie Pixel tragen die Clear-Farbe.
    let mats: Vec<VisMaterial> = ci.iter().map(VisMaterial::from_instance).collect();
    let gb = be.read_gbuffer().expect("G-Buffer");
    assert_eq!((gb.width, gb.height), (W, H));
    let clear = [
        (0.02f32 * 255.0).round() as u8,
        (0.03f32 * 255.0).round() as u8,
        (0.05f32 * 255.0).round() as u8,
        255,
    ];
    let mut audit = vis::FetchAudit::default();
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) as usize) * 4;
            let t = vis::fetch(
                &vc, &geo, &keys, &ci, &list, &args, &mats, None, &cpu, x, y, None, &mut audit,
            )
            .expect("fetch")
            .map(|t| vis::predict_gbuffer(&t));
            match t {
                None => {
                    assert_eq!(&gb.t0[i..i + 4], &clear, "gb0 Hintergrund ({x},{y})");
                    assert_eq!(&gb.t1[i..i + 4], &clear, "gb1 Hintergrund ({x},{y})");
                    assert_eq!(
                        &gb.t2[i..i + 4],
                        &[0, 0, 0, 0],
                        "Velocity schwarz ({x},{y})"
                    );
                }
                Some(rows) => {
                    assert_eq!(&gb.t0[i..i + 4], &rows[0], "gb0 Pixel ({x},{y})");
                    let g1: [u8; 4] = gb.t1[i..i + 4].try_into().expect("vier Byte");
                    assert_eq!(
                        g1, rows[1],
                        "gb1 Pixel ({x},{y}) cpu={:?} gpu={:?}",
                        rows[1], g1
                    );
                    assert_eq!(&gb.t2[i..i + 4], &[0, 0, 0, 0], "Velocity Null ({x},{y})");
                }
            }
        }
    }
    assert_eq!(audit, vis::FetchAudit::default(), "keine Texel-Grenzfaelle");

    // ── Tor 4: ohne Palette malt der Sichtpfad kanalidentisch zum
    // Meshlet-Pfad — Mischung aus ist exakt das Record-Material, und
    // das ist das Inline-Material der Tabelle.
    let mut msl_be = WgpuBackend::new();
    msl_be.init().expect("Adapter auch fuer den Vergleich");
    msl_be.resize(W, H);
    let plain = GdrFrame::new(&meshes, &insts).with_meshlets(&geo);
    msl_be
        .render_deferred(
            &cam,
            &[],
            h,
            &li,
            None,
            None,
            None,
            None,
            Some(&plain),
            None,
            None,
        )
        .expect("Meshlet-Vergleichsframe");
    let gb_msl = msl_be.read_gbuffer().expect("G-Buffer Masche");
    assert_eq!(gb.t0, gb_msl.t0, "gb0: Sichtpfad == Meshlet-Pfad");
    assert_eq!(gb.t1, gb_msl.t1, "gb1: Sichtpfad == Meshlet-Pfad");

    // ── Tor 5: die Palette — Schicht 0 rot, Schicht 1 gruen, keine =
    // Konstante. Fuenf Records, UV bleibt (0.37, 0.73).
    let pal = TextureArray::solid(&[[200, 40, 30, 255], [30, 150, 60, 255]], 16, 16);
    let pal_mats = vec![
        VisMaterial {
            albedo: [1.0, 1.0, 1.0, 0.0],
            params: [64.0 / 255.0, 173.0 / 255.0, 0.0, 0.0],
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            base_layer: 0,
            graph_mix: 0.0,
        },
        VisMaterial {
            albedo: [1.0, 1.0, 1.0, 0.5],
            params: [180.0 / 255.0, 77.0 / 255.0, 0.0, 0.0],
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            base_layer: 1,
            graph_mix: 0.0,
        },
        VisMaterial {
            albedo: [0.25, 0.5, 0.75, 0.0],
            params: [102.0 / 255.0, 200.0 / 255.0, 0.0, 0.0],
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            base_layer: vis::VIS_NO_TEXTURE,
            graph_mix: 0.0,
        },
    ];
    let pframe = GdrFrame::new(&meshes, &insts)
        .with_meshlets(&geo)
        .with_vis()
        .with_vis_materials(&pal_mats)
        .with_vis_palette(&pal);
    be.render_deferred(
        &cam,
        &[],
        h,
        &li,
        None,
        None,
        None,
        None,
        Some(&pframe),
        None,
        None,
    )
    .expect("Palette-Frame");
    let gbp = be.read_gbuffer().expect("G-Buffer Palette");
    let mut audit = vis::FetchAudit::default();
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) as usize) * 4;
            match vis::fetch(
                &vc,
                &geo,
                &keys,
                &ci,
                &list,
                &args,
                &pal_mats,
                Some(&pal),
                &cpu,
                x,
                y,
                None,
                &mut audit,
            )
            .expect("fetch")
            {
                None => assert_eq!(&gbp.t0[i..i + 4], &clear, "Hintergrund bleibt"),
                Some(t) => {
                    let rows = vis::predict_gbuffer(&t);
                    assert_eq!(&gbp.t0[i..i + 4], &rows[0], "gb0 Palette ({x},{y})");
                    assert_eq!(&gbp.t1[i..i + 4], &rows[1], "gb1 Palette ({x},{y})");
                }
            }
        }
    }
    assert_eq!(
        audit,
        vis::FetchAudit::default(),
        "UV (0.37, 0.73) meidet Texelraender"
    );
    // Die drei erwarteten Fasern liegen wirklich im Bild: rot, gruen, blau-grau.
    let has = |c: [u8; 3]| gbp.t0.chunks_exact(4).any(|p| [p[0], p[1], p[2]] == c);
    assert!(has([200, 40, 30]), "Schicht 0 malt Rot");
    assert!(has([30, 150, 60]), "Schicht 1 malt Gruen");
    assert!(has([64, 128, 191]), "ohne Schicht bleibt die Konstante");

    // ── Tor 6: gebundenes Graph-Programm — mix 1 (A), mix 0 (B),
    // mix 0.5 (C) nebeneinander; der Spiegel rechnet dieselbe Mischung.
    // Die Werte sind rundungs-sicher gewaehlt: die 0.5-Mischung der
    // Konstanten (0.25/0.5/0.75) trifft keine Halbtiefe, die Palette
    // bleibt bei mix 0 byte-exakt.
    be.bind_material_graph(Some(ROT_GRAPH));
    assert!(be.material_graph_bound(), "Bindung sitzt");
    let gmix = vec![
        VisMaterial {
            graph_mix: 1.0,
            ..pal_mats[0]
        },
        VisMaterial {
            graph_mix: 0.0,
            ..pal_mats[1]
        },
        VisMaterial {
            graph_mix: 0.5,
            ..pal_mats[2]
        },
    ];
    let gframe = GdrFrame::new(&meshes, &insts)
        .with_meshlets(&geo)
        .with_vis()
        .with_vis_materials(&gmix)
        .with_vis_palette(&pal);
    be.render_deferred(
        &cam,
        &[],
        h,
        &li,
        None,
        None,
        None,
        None,
        Some(&gframe),
        None,
        None,
    )
    .expect("Graph-Frame");
    let gbg = be.read_gbuffer().expect("G-Buffer Graph");
    let rot = GraphOut {
        basis: [1.0, 0.0, 0.0, 1.0],
        metallisch: 0.0,
        rauh: 0.9,
    };
    let mut audit = vis::FetchAudit::default();
    let mut rot_punkte = 0usize;
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) as usize) * 4;
            match vis::fetch(
                &vc,
                &geo,
                &keys,
                &ci,
                &list,
                &args,
                &gmix,
                Some(&pal),
                &cpu,
                x,
                y,
                Some(rot),
                &mut audit,
            )
            .expect("fetch")
            {
                None => assert_eq!(&gbg.t0[i..i + 4], &clear, "Hintergrund bleibt"),
                Some(t) => {
                    let rows = vis::predict_gbuffer(&t);
                    assert_eq!(&gbg.t0[i..i + 4], &rows[0], "gb0 Graph ({x},{y})");
                    assert_eq!(&gbg.t1[i..i + 4], &rows[1], "gb1 Graph ({x},{y})");
                    if [t.albedo[0], t.albedo[1]] == [1.0, 0.0] {
                        rot_punkte += 1;
                    }
                }
            }
        }
    }
    assert!(
        rot_punkte > 200,
        "mix 1 faerbt A vollstandig rot ({rot_punkte})"
    );
    // B (mix 0) bleibt bei seiner Palette — der Graph ruehrt es nicht an.
    assert!(
        gbg.t0
            .chunks_exact(4)
            .any(|p| [p[0], p[1], p[2]] == [30, 150, 60]),
        "mix 0 laesst die Palette"
    );
}
