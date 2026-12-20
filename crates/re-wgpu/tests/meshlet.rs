//! Beweis für M19 Box 1 (Meshlet-Pfad): `cs_msl` entscheidet je
//! (Instanz, Meshlet)-Paar auf der GPU über Frustum und Hi-Z und
//! kompaktiert in die Meshlet-Schubladen — eine Feinstufe tiefer als
//! der Getrieben-Pfad M5. Erstes Tor: der Graph führt `d-msl` vor die
//! Geometrie und `d-hiz` hinter sie; Frame 1 cullt gegen die initial
//! durchlässige Pyramide. Zweites Tor: Frame 2 trennt im Gitter hinter
//! der Wand meshlet-weise — verdeckte Ballen fallen, freie bleiben,
//! und das bei EINER Instanz (der Maschen-Pfad könnte hier nur alles
//! oder nichts entscheiden). Drittes Tor (Spiegel): der CPU-Kern
//! `re_render::meshlet::cull` fällt über dieselbe Geometrie, dieselbe
//! Tabelle und dieselbe Pyramide (aus Frame-1-Depth gebaut) exakt
//! dieselben Urteile — Anzahlen, Arg-Zeilen und sichtbare Mengen je
//! Meshlet. Viertes Tor: der Meshlet-Pfad malt kanalidentisch zum
//! klassischen per-Batch-Pfad. Läuft headless auf llvmpipe (devki und CI).

use re_core::mesh::Mesh;
use re_render::gdr::mesh_bounds;
use re_render::{gdr as gdr_core, meshlet as msl_core, Camera, GfxBackend, HiZPyramid, ToneCurve};
use re_wgpu::{DeferredHdr, DeferredLight, GdrFrame, GdrInstance, WgpuBackend};

const W: u32 = 64;
const H: u32 = 64;

/// 0.3-Würfel mit harten Kanten (Face-Normalen) — wie im gdr-Test.
fn cube() -> Mesh {
    let c = 0.3f32;
    let mut pos: Vec<[f32; 3]> = Vec::with_capacity(24);
    let mut nrm: Vec<[f32; 3]> = Vec::with_capacity(24);
    let mut idx: Vec<u32> = Vec::with_capacity(36);
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [[-c, -c, c], [c, -c, c], [c, c, c], [-c, c, c]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[c, -c, -c], [-c, -c, -c], [-c, c, -c], [c, c, -c]],
        ),
        (
            [1.0, 0.0, 0.0],
            [[c, -c, c], [c, -c, -c], [c, c, -c], [c, c, c]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[-c, -c, -c], [-c, -c, c], [-c, c, c], [-c, c, -c]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[-c, c, c], [c, c, c], [c, c, -c], [-c, c, -c]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[-c, -c, c], [c, -c, c], [c, -c, -c], [-c, -c, -c]],
        ),
    ];
    for (n, corners) in faces {
        let base = pos.len() as u32;
        pos.extend_from_slice(&corners);
        nrm.extend_from_slice(&[n; 4]);
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh {
        positions: pos,
        normals: Some(nrm),
        uvs: None,
        indices: Some(idx),
        ..Default::default()
    }
}

/// Die Wand: 3×3-Quad in der xy-Ebene, normale +Z — wie im gdr-Test.
fn wall() -> Mesh {
    let s = 1.5f32;
    Mesh {
        positions: vec![[-s, -s, 0.0], [s, -s, 0.0], [s, s, 0.0], [-s, s, 0.0]],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// Gitter in der XZ-Ebene: 20×20 Kacheln à 0.5 (10×10 Einheiten),
/// Mitte im Ursprung — 800 Dreiecke, das zerlegt in ~25 Meshlets.
/// Aufgestellt wird es per Instanz-Matrix als frontparallele Wand.
fn grid() -> Mesh {
    let (nx, nz, s) = (20usize, 20usize, 0.5f32);
    let (w, h) = (nx + 1, nz + 1);
    let mut positions = Vec::new();
    for z in 0..h {
        for x in 0..w {
            positions.push([
                x as f32 * s - (nx as f32 * s) * 0.5,
                0.0,
                z as f32 * s - (nz as f32 * s) * 0.5,
            ]);
        }
    }
    let mut indices = Vec::new();
    for z in 0..nz {
        for x in 0..nx {
            let a = (z * w + x) as u32;
            let b = a + 1;
            let c = a + w as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    Mesh {
        positions,
        normals: Some(vec![[0.0, 1.0, 0.0]; w * h]),
        uvs: None,
        indices: Some(indices),
        ..Default::default()
    }
}

/// Kamera mit engem Depth-Intervall (0.5..50) — wie im gdr-Test, damit
/// die Okklusions-Marge von 0.01 sauber trennt.
fn camera() -> Camera {
    let view = glam::Mat4::look_at_rh(
        glam::Vec3::new(0.0, 0.0, 2.0),
        glam::Vec3::new(0.0, 0.0, -6.0),
        glam::Vec3::Y,
    );
    let proj = glam::Mat4::perspective_rh(1.2f32, 1.0, 0.5, 50.0);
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

/// Fünf Instanzen: vorn Mitte, weit rechts außerhalb des Frustums, das
/// Gitter tief hinter der Wand (die Meshlet-Trennung!), frei rechts
/// neben der Wand, die Wand selbst.
fn instances() -> Vec<GdrInstance> {
    let t = |x: f32, z: f32| glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, z));
    let stand = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -26.0))
        * glam::Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    vec![
        GdrInstance {
            world: t(0.0, -3.0),
            albedo: [0.5, 0.5, 0.5, 0.0],
            params: [0.37, 173.0 / 255.0, 0.0, 0.0],
            mesh: 0,
        },
        GdrInstance {
            world: t(30.0, -3.0),
            albedo: [0.5, 0.5, 0.5, 0.0],
            params: [0.37, 173.0 / 255.0, 0.0, 0.0],
            mesh: 0,
        },
        GdrInstance {
            world: stand,
            albedo: [0.3, 0.4, 0.5, 0.0],
            params: [0.5, 77.0 / 255.0, 0.0, 0.0],
            mesh: 1,
        },
        GdrInstance {
            world: t(1.5, -8.0),
            albedo: [0.5, 0.5, 0.5, 0.0],
            params: [0.37, 173.0 / 255.0, 0.0, 0.0],
            mesh: 0,
        },
        GdrInstance {
            world: t(-1.5, -4.0),
            albedo: [0.2, 0.6, 0.4, 0.0],
            params: [0.7, 9.0 / 255.0, 0.0, 0.0],
            mesh: 2,
        },
    ]
}

/// Dieselbe Szene im klassischen Pfad — identische Materialwerte je
/// Objekt, damit das vierte Tor Kanalgleichheit fordert, nicht Zufall.
fn classic_batches<'m>(
    cb: &'m Mesh,
    gr: &'m Mesh,
    wl: &'m Mesh,
) -> Vec<re_wgpu::DeferredBatch<'m>> {
    let t = |x: f32, z: f32| glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, z));
    let stand = glam::Mat4::from_translation(glam::Vec3::new(0.0, 0.0, -26.0))
        * glam::Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
    let w = [t(0.0, -3.0), t(30.0, -3.0), t(1.5, -8.0)];
    let mut v: Vec<_> = w
        .iter()
        .map(|m| re_wgpu::DeferredBatch {
            mesh: cb,
            world: *m,
            albedo: [0.5, 0.5, 0.5],
            metallic: 0.0,
            roughness: 0.37,
            material_id: 173,
            bones: None,
        })
        .collect();
    v.push(re_wgpu::DeferredBatch {
        mesh: gr,
        world: stand,
        albedo: [0.3, 0.4, 0.5],
        metallic: 0.0,
        roughness: 0.5,
        material_id: 77,
        bones: None,
    });
    v.push(re_wgpu::DeferredBatch {
        mesh: wl,
        world: t(-1.5, -4.0),
        albedo: [0.2, 0.6, 0.4],
        metallic: 0.0,
        roughness: 0.7,
        material_id: 9,
        bones: None,
    });
    v
}

/// Die CPU-Seite derselben Tabelle: Welt-Hüllen über den Kern
/// (`mesh_bounds`) auf der lokalen Huelle der Meshlet-Geometrie —
//  identische Mathematik wie im Upload des Adapters.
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

#[test]
fn meshlet_pfad_cullt_auf_der_gpu_und_malt_kanalgleich() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test übersprungen");
        return;
    }
    be.resize(W, H);
    let cam = camera();
    let cb = cube();
    let gr = grid();
    let wl = wall();
    let meshes: Vec<&Mesh> = vec![&cb, &gr, &wl];
    let geo = msl_core::build(&meshes);
    // Die Zerlegung selbst ist Teil des Beweises: Würfel und Wand
    // bleiben ein Ballen, das Gitter reißt in viele.
    assert_eq!(geo.ranges.len(), 3);
    let (f0, n0) = (
        geo.ranges[0].first_msl as usize,
        geo.ranges[0].n_msl as usize,
    );
    let (f1, n1) = (
        geo.ranges[1].first_msl as usize,
        geo.ranges[1].n_msl as usize,
    );
    let (f2, n2) = (
        geo.ranges[2].first_msl as usize,
        geo.ranges[2].n_msl as usize,
    );
    assert_eq!((n0, n2), (1, 1), "Würfel und Wand je ein Ballen");
    assert!(n1 >= 8, "das Gitter zerlegt in {n1} Ballen (≥ 8)");
    let insts = instances();
    let li = lights();
    let h = hdr();
    let frame = GdrFrame::new(&meshes, &insts).with_meshlets(&geo);

    // ── Tor 1: Der Plan führt `d-msl` vor die Geometrie und die
    // Pyramide hinter sie; Frame 1 cullt gegen die initial
    // durchlässige Pyramide (alle Frustum-Treffer sichtbar).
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
    .expect("Meshlet-Frame 1");
    assert_eq!(
        be.deferred_pass_order().expect("Pass-Folge"),
        [
            "d-cull",
            "d-msl",
            "d-geometry",
            "d-hiz",
            "d-light",
            "d-tonemap"
        ],
        "d-msl vor d-geometry (Argumente), d-hiz danach (Pyramide aus dem Depth)"
    );
    let args1 = be.read_deferred_msl_args().expect("args 1");
    assert_eq!(args1.len(), geo.descs.len());
    // Zeilenform: API-Laengen und absolute Offsets in den Pool.
    for (k, d) in geo.descs.iter().enumerate() {
        assert_eq!(args1[k].0, 3 * d.tri_count, "index_count Meshlet {k}");
        assert_eq!(args1[k].2, d.index_offset, "first_index Meshlet {k}");
        assert_eq!(args1[k].3, 0, "base_vertex = 0 (absolute Indizes)");
    }
    assert_eq!(args1[f0].1, 2, "Frame 1: vorn + frei rechts — 2 Würfel");
    assert_eq!(args1[f2].1, 1, "Frame 1: die Wand");
    for m in 0..n1 {
        assert_eq!(args1[f1 + m].1, 1, "Frame 1: durchlaessige Pyramide");
    }
    let list1_all = be.read_deferred_msl_list().expect("list 1");
    // Gueltig sind nur die besetzten Plaetze je Schublade — der Rest
    // traegt Alte Werte (atomicAdd fuellt nur bis `count`).
    let mut list1: Vec<u32> =
        list1_all[args1[f0].4 as usize..args1[f0].4 as usize + args1[f0].1 as usize].to_vec();
    list1.extend_from_slice(
        &list1_all[args1[f2].4 as usize..args1[f2].4 as usize + args1[f2].1 as usize],
    );
    for m in 0..n1 {
        let a = &args1[f1 + m];
        list1.extend_from_slice(&list1_all[a.4 as usize..a.4 as usize + a.1 as usize]);
    }
    list1.sort_unstable();
    list1.dedup();
    assert_eq!(&list1[..], &[0, 2, 3, 4], "Instanz 1 liegt außerhalb");
    let depth1 = be.read_deferred_depth().expect("depth 1");

    // ── Tor 2: Frame 2 cullt gegen die Pyramide aus Frame 1 — im
    // Gitter hinter der Wand fallen Ballen, benachbarte bleiben. Bei
    // EINER Instanz: der Maschen-Pfad kaeme hier nicht her.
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
    .expect("Meshlet-Frame 2");
    let args2 = be.read_deferred_msl_args().expect("args 2");
    let culled: Vec<usize> = (0..n1).filter(|m| args2[f1 + m].1 == 0).collect();
    let open: Vec<usize> = (0..n1).filter(|m| args2[f1 + m].1 == 1).collect();
    assert!(!culled.is_empty(), "Ballen hinter der Wand fallen weg");
    assert!(!open.is_empty(), "freie Ballen bleiben sichtbar");
    assert_eq!(args2[f0].1, 2, "die freien Würfel bleiben");
    assert_eq!(args2[f2].1, 1, "die Wand bleibt (Selbst-Tiefen-Marge)");

    // ── Tor 3 (Spiegel): der CPU-Kern fällt über dieselbe Geometrie,
    // dieselbe Tabelle und dieselbe Pyramide (aus Frame-1-Depth
    // aufgebaut) exakt dieselben Urteile — Anzahlen, Arg-Zeilen und
    // sichtbare Mengen je Meshlet.
    let mut pyr = HiZPyramid::new(W, H);
    pyr.build_from_depth(&depth1);
    let ci = core_instances(&geo, &insts);
    let vp = cam.view_proj();
    let r = msl_core::cull(
        &geo,
        &ci,
        &vp,
        Some((W, H)),
        Some((&pyr, frame.hiz_epsilon)),
    );
    let gpu_culled: Vec<usize> = (0..n1).filter(|m| args2[f1 + m].1 == 0).collect();
    let cpu_culled: Vec<usize> = (0..n1)
        .filter(|m| r.args[f1 + m].instance_count == 0)
        .collect();
    assert_eq!(
        cpu_culled, gpu_culled,
        "welche Ballen fallen, sagt der Kern gleich"
    );
    for (k, d) in geo.descs.iter().enumerate() {
        assert_eq!(r.args[k].instance_count, args2[k].1, "Anzahl Meshlet {k}");
        assert_eq!(r.args[k].index_count, args2[k].0);
        assert_eq!(r.args[k].first_index, args2[k].2);
        assert_eq!(r.args[k].base_vertex, args2[k].3);
        assert_eq!(
            r.args[k].first_instance, args2[k].4,
            "Listenbasis Meshlet {k}"
        );
        assert_eq!(r.capacity[k] as usize, {
            let m = d.mesh as usize;
            insts.iter().filter(|i| i.mesh == m).count()
        });
        if args2[k].1 > 0 {
            let base = r.bases[k] as usize;
            let mut cpu_ids = r.list[base..base + args2[k].1 as usize].to_vec();
            cpu_ids.sort_unstable();
            let mut gpu_ids = list2(&list1_all, args2[k].4 as usize, args2[k].1 as usize);
            gpu_ids.sort_unstable();
            assert_eq!(cpu_ids, gpu_ids, "sichtbare Mengen Meshlet {k} gleich");
        }
    }
    // Frame 1 gegen leere Pyramide: der Kern sagt dasselbe wie die GPU.
    let empty = HiZPyramid::new(W, H);
    let r1 = msl_core::cull(
        &geo,
        &ci,
        &vp,
        Some((W, H)),
        Some((&empty, frame.hiz_epsilon)),
    );
    for (k, (a, g)) in r1.args.iter().zip(args1.iter()).enumerate() {
        assert_eq!(a.instance_count, g.1, "Frame 1 Meshlet {k}");
    }

    // ── Tor 4 (kanalgleich): der Meshlet-Frame malt dieselben
    // G-Buffer-Bilder wie der klassische per-Batch-Pfad — die
    // weggelassenen Ballen liegen hinter der Wand, die Tiefenprüfung
    // macht ihren Verzicht unsichtbar.
    let mut nat = WgpuBackend::new();
    nat.init().expect("Adapter auch für nativ");
    nat.resize(W, H);
    let bs = classic_batches(&cb, &gr, &wl);
    nat.render_deferred(&cam, &bs, h, &li, None, None, None, None, None, None, None)
        .expect("klassischer Vergleichsframe");
    let (_, _, native) = nat.read_deferred_rgba().expect("read nativ");
    let (_, _, meshlet) = be.read_deferred_rgba().expect("read meshlet");
    assert_eq!(
        native, meshlet,
        "Meshlet-Pfad und klassischer Pfad müssen kanalidentisch malen"
    );
}

/// Ausschnitt der sichtbaren Liste: die besetzten Plaetze einer Schublade.
fn list2(all: &[u32], first: usize, count: usize) -> Vec<u32> {
    all[first..first + count].to_vec()
}
