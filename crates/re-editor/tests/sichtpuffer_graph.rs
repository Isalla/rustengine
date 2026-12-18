//! Beweis fuer M19 Kiste 2: das kompilierte Materialprogramm des
//! Materialdokuments steuert auch den Sichtpuffer-Pfad.
//!
//! Die Szene ist analytisch: drei Karten seitlich versetzt hinter-
//! einander, jede mit eigenem Mischgrad (`graph_mix` 1 / 0.5 / 0).
//! Der Graph kommt aus dem echten Generator (`MaterialDoc::wgsl`),
//! die Referenz aus dem echten Interpreter (`MaterialDoc::auswerten`)
//! — Compiler, Interpret und Shader müssen sich auf dieselben Werte
//! einigen. Der CPU-Spiegel `re_render::sichtpuffer` rechnet Palette,
//! Mischung und Octahedron vor; die GPU liefert bytegenaue Paritaet.
//!
//! Tor 1: ohne Bindung regiert das Record-Material — jeder Pixel
//!   Zug um Zug zum Spiegel ohne Graph, reine Palette, kein Graph-Rot.
//! Tor 2: mit Bindung malt jede Karte ihre Mischung aus Record und
//!   Graph, Wort fuer Wort gleich dem Spiegel mit Graph-Ausgabe.
//! Tor 3: loesen malt bitgleich wie vor der Bindung.
//!
//! Laeuft headless auf dem Build-Rechner und in der CI
//! (Software-Adapter llvmpipe); ohne Adapter wird uebersprungen.

use re_core::mesh::Mesh;
use re_editor::material::{Ausgaenge, Knoten, KnotenEintrag, MaterialDoc};
use re_render::gdr::mesh_bounds;
use re_render::sichtpuffer::{
    self as vis, GraphOut, TextureArray, VisCamera, VisFrame, VisMaterial,
};
use re_render::{gdr as gdr_core, meshlet as msl_core, Camera, GfxBackend, ToneCurve};
use re_wgpu::{DeferredHdr, DeferredLight, GdrFrame, GdrInstance, WgpuBackend};

const W: u32 = 64;
const H: u32 = 64;

/// Platte in der XY-Ebene, Normale +z, konstante UV (0.37, 0.73).
fn card(x: f32, z: f32) -> Mesh {
    let e = |dx: f32, dy: f32| [x + dx, dy, z];
    Mesh {
        positions: vec![
            e(-0.5, -0.375),
            e(0.5, -0.375),
            e(0.5, 0.375),
            e(-0.5, 0.375),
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
        clear_color: [0.0, 0.0, 0.0, 1.0],
    }
}

fn lights() -> Vec<DeferredLight> {
    vec![DeferredLight {
        position: [0.0, 0.0, 1.0],
        range: 1.0,
        color: [1.0, 1.0, 1.0],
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

/// Drei Karten: A vorn links (mix 1), B Mitte dahinter (mix 0.5),
/// C rechts am weitesten weg (mix 0) — jede haelt eine sichtbare Bahn.
fn instances() -> Vec<GdrInstance> {
    [(-0.55, -3.0), (0.0, -3.2), (0.55, -3.5)]
        .iter()
        .enumerate()
        .map(|(m, (x, z))| GdrInstance {
            world: glam::Mat4::from_translation(glam::Vec3::new(*x, 0.0, *z)),
            albedo: [1.0, 1.0, 1.0, 0.0],
            params: [180.0 / 255.0, 77.0 / 255.0, 0.0, 0.0],
            mesh: m,
        })
        .collect()
}

fn materialien() -> Vec<VisMaterial> {
    [1.0, 0.5, 0.0]
        .iter()
        .map(|mix| VisMaterial {
            albedo: [1.0, 1.0, 1.0, 0.0],
            params: [180.0 / 255.0, 77.0 / 255.0, 0.0, 0.0],
            uv_scale: [1.0, 1.0],
            uv_offset: [0.0, 0.0],
            base_layer: 0,
            graph_mix: *mix,
        })
        .collect()
}

/// Dieselbe Tabelle als CPU-Kern-Instanzen — Huellen ueber
/// `mesh_bounds` (identisch zum Upload des Adapters).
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

/// Die Indirect-Saetze der GPU als 20-Byte-Zeilen.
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

/// Das Dokument: reines Rot am basis-Ausgang, Metall 1, Rauheit 1.
fn doc_rot() -> MaterialDoc {
    MaterialDoc {
        knoten: vec![
            KnotenEintrag {
                knoten: 1,
                graph: Knoten::Farbe {
                    farbe: [1.0, 0.0, 0.0, 1.0],
                },
            },
            KnotenEintrag {
                knoten: 2,
                graph: Knoten::Zahl { wert: 1.0 },
            },
            KnotenEintrag {
                knoten: 3,
                graph: Knoten::Zahl { wert: 1.0 },
            },
        ],
        naechste_id: 4,
        ausgaenge: Ausgaenge {
            basis: Some(1),
            metallisch: Some(2),
            rauh: Some(3),
            ..Default::default()
        },
    }
}

#[test]
fn material_dokument_malt_auf_dem_sichtpfad() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    be.resize(W, H);
    let cam = camera();
    let maschen: Vec<Mesh> = [(-0.55f32, -3.0f32), (0.0, -3.2), (0.55, -3.5)]
        .iter()
        .map(|(x, z)| card(*x, *z))
        .collect();
    let meshes: Vec<&Mesh> = maschen.iter().collect();
    let geo = msl_core::build(&meshes);
    let insts = instances();
    let mats = materialien();
    let pal = TextureArray::solid(&[[201, 40, 30, 255]], 8, 8);
    let li = lights();
    let h = hdr();
    let frame = GdrFrame::new(&meshes, &insts)
        .with_meshlets(&geo)
        .with_vis()
        .with_vis_materials(&mats)
        .with_vis_palette(&pal);

    let vc = VisCamera {
        view_proj: cam.view_proj(),
        width: W,
        height: H,
    };
    let doc = doc_rot();
    let quelle = doc.wgsl().expect("Kompilat");
    let aus = doc.auswerten().expect("Interpretation");
    let graph = GraphOut {
        basis: aus.basis,
        metallisch: aus.metallisch,
        rauh: aus.rauh,
    };

    // Ein Frame: malen, Woerter und G-Buffer holen, kanalweise gegen
    // den Spiegel mit oder ohne Graph-Ausgabe pruefen.
    let gemalt = |be: &mut WgpuBackend, spiegel_graph: Option<GraphOut>| -> (Vec<u8>, Vec<u8>) {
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
        .expect("Sicht-Frame");
        let words = be.read_deferred_vis().expect("Sichtpuffer");
        let depth = be.read_deferred_depth().expect("Depth");
        let mut cpu = VisFrame::new(W, H);
        cpu.buffer = words.clone();
        cpu.depth = depth.clone();
        let keys = vis::build_keys(&geo).expect("Schluessel");
        let ci = core_instances(&geo, &insts);
        let args = arg_bytes(&be.read_deferred_msl_args().expect("args"));
        let list = be.read_deferred_msl_list().expect("Liste");
        let gb = be.read_gbuffer().expect("G-Buffer");
        let mut audit = vis::FetchAudit::default();
        for y in 0..H {
            for x in 0..W {
                let i = ((y * W + x) as usize) * 4;
                let t = vis::fetch(
                    &vc,
                    &geo,
                    &keys,
                    &ci,
                    &list,
                    &args,
                    &mats,
                    Some(&pal),
                    &cpu,
                    x,
                    y,
                    spiegel_graph,
                    &mut audit,
                )
                .expect("fetch")
                .map(|t| vis::predict_gbuffer(&t));
                match t {
                    None => {
                        assert_eq!(
                            &gb.t0[i..i + 4],
                            &[0, 0, 0, 255],
                            "gb0 Hintergrund ({x},{y})"
                        );
                    }
                    Some(rows) => {
                        assert_eq!(&gb.t0[i..i + 4], &rows[0], "gb0 ({x},{y})");
                        assert_eq!(&gb.t1[i..i + 4], &rows[1], "gb1 ({x},{y})");
                    }
                }
            }
        }
        assert_eq!(audit, vis::FetchAudit::default(), "keine Texel-Grenzfaelle");
        (gb.t0, gb.t1)
    };

    // ── Tor 1: ohne Bindung fuehrt das Record-Material ──
    assert!(!be.material_graph_bound(), "zu Beginn ungebunden");
    let (lose0, lose1) = gemalt(&mut be, None);
    let farben: Vec<[u8; 3]> = lose0.chunks_exact(4).map(|p| [p[0], p[1], p[2]]).collect();
    assert!(
        farben.contains(&[201, 40, 30]),
        "ohne Graph malt die Palette"
    );
    assert!(
        !farben.contains(&[255, 0, 0]),
        "ohne Bindung bleibt der Graph draussen"
    );

    // ── Tor 2: gebunden malt jede Karte ihre Mischung ──
    be.bind_material_graph(Some(&quelle));
    assert!(be.material_graph_bound(), "Bindung sitzt");
    let (geb0, geb1) = gemalt(&mut be, Some(graph));
    let gf: Vec<[u8; 3]> = geb0.chunks_exact(4).map(|p| [p[0], p[1], p[2]]).collect();
    assert!(gf.contains(&[255, 0, 0]), "mix 1 malt Graph-Rot");
    assert!(gf.contains(&[201, 40, 30]), "mix 0 laesst die Palette");
    assert_ne!(geb0, lose0, "der Graph aendert das Bild");
    // Die Normale ruehrt der Graph nicht an: oct-x, oct-y und die
    // Materialnummer bleiben auf allen Pixeln gleich (nur die Rauheit
    // in gb1.k mischt mit).
    for (a, b) in geb1.chunks_exact(4).zip(lose1.chunks_exact(4)) {
        assert_eq!(
            [a[0], a[1], a[3]],
            [b[0], b[1], b[3]],
            "gb1-Kanale ohne Graph-Einfluss"
        );
    }

    // ── Tor 3: loesen malt bitgleich wie vor der Bindung ──
    be.bind_material_graph(None);
    assert!(!be.material_graph_bound(), "Bindung geloest");
    let (nach0, nach1) = gemalt(&mut be, None);
    assert_eq!(nach0, lose0, "loesen stellt das Record-Material her");
    assert_eq!(nach1, lose1);
}
