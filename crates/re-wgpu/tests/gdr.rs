//! Beweis für M5 Box 3 (GPU-getriebener Draw-Pfad): `cs_gdr` entscheidet
//! pro Instanz Frustum- und Hi-Z-Sichtbarkeit auf der GPU, kompaktiert in
//! die Mesh-Schubladen und zählt die Indirect-Argumente hoch — über zwei
//! Frames (Frame 1 gegen die initial durchlässige Pyramide, Frame 2 gegen
//! die aus Frame 1 erbaute) — und der CPU-Kern `re_render::gdr` fällt
//! über dieselbe Pyramide dieselben Urteile Zug für Zug (Spiegel-Tor mit
//! Readback der echten Depth-Buffer). Viertes Tor: der Getrieben-Pfad
//! malt kanalidentisch zum klassischen per-Batch-Pfad — gleiche
//! G-Buffer-Bytes, obwohl die Transformations- und Materialwerte je
//! Instanz aus der Storage-Tabelle kommen. Läuft headless auf dem Pi und
//! in der CI (Software-Adapter llvmpipe).

use re_core::mesh::Mesh;
use re_render::gdr::{self as core, mesh_bounds};
use re_render::{Camera, GfxBackend, HiZPyramid, ToneCurve};
use re_wgpu::{DeferredHdr, DeferredLight, GdrFrame, GdrInstance, WgpuBackend};

const W: u32 = 64;
const H: u32 = 64;

/// 0.3-Würfel mit harten Kanten (Face-Normalen) — wie im Deferred-Test.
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
            [[-c, -c, -c], [c, -c, -c], [c, -c, c], [-c, -c, c]],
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

/// Die Wand: 3×3-Quad in der xy-Ebene, normale +Z.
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

/// Kamera mit engem Depth-Intervall (0.5..50) — bei der Standard-Far-
/// Ebene 4000 liegen 6 und 14 Einheiten NDC-tief zu nah beieinander,
/// um die Okklusions-Marge von 0.01 sauber zu trennen.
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

/// Fünf Instanzen: vorn Mitte, weit rechts außerhalb des Frustums,
/// hinter der Wand verborgen, frei rechts neben der Wand, die Wand selbst.
fn instances() -> Vec<GdrInstance> {
    let t = |x: f32, z: f32| glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, z));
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
            world: t(-1.5, -12.0),
            albedo: [0.5, 0.5, 0.5, 0.0],
            params: [0.37, 173.0 / 255.0, 0.0, 0.0],
            mesh: 0,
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
            mesh: 1,
        },
    ]
}

/// Dieselbe Szene im klassischen Pfad — identische Materialwerte pro
/// Objekt, die Würfel teilen sich das Batch-Material des Getrieben-Frames.
fn classic_batches<'m>(cb: &'m Mesh, wl: &'m Mesh) -> Vec<re_wgpu::DeferredBatch<'m>> {
    let t = |x: f32, z: f32| glam::Mat4::from_translation(glam::Vec3::new(x, 0.0, z));
    let w = [t(0.0, -3.0), t(30.0, -3.0), t(-1.5, -12.0), t(1.5, -8.0)];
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
/// (`mesh_bounds`), damit Spiegel-Tor und Adapter identische Zahlen sehen.
fn core_instances(meshes: &[&Mesh], insts: &[GdrInstance]) -> Vec<core::GdrInstance> {
    let bounds = |m: &Mesh| {
        let mut mn = glam::Vec3::splat(f32::MAX);
        let mut mx = glam::Vec3::splat(f32::MIN);
        for p in &m.positions {
            mn = mn.min(glam::Vec3::from(*p));
            mx = mx.max(glam::Vec3::from(*p));
        }
        (mn, mx)
    };
    insts
        .iter()
        .map(|i| {
            let (mn, mx) = bounds(meshes[i.mesh]);
            let (center, half) = mesh_bounds(&i.world, mn, mx);
            core::GdrInstance {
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
fn getriebener_pfad_cullt_auf_der_gpu_und_malt_kanalgleich() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test übersprungen");
        return;
    }
    be.resize(W, H);
    let cam = camera();
    let cb = cube();
    let wl = wall();
    let meshes: Vec<&Mesh> = vec![&cb, &wl];
    let insts = instances();
    let li = lights();
    let h = hdr();
    let frame = GdrFrame::new(&meshes, &insts);

    // ── Tor 1: Der Plan führt den Getrieben-Pfad vor die Geometrie und
    // die Pyramide hinter sie; Frame 1 cullt gegen die initial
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
    .expect("Getrieben-Frame 1");
    assert_eq!(
        be.deferred_pass_order().expect("Pass-Folge"),
        [
            "d-cull",
            "d-gdr",
            "d-geometry",
            "d-hiz",
            "d-light",
            "d-tonemap"
        ],
        "d-gdr vor d-geometry (Argumente), d-hiz danach (Pyramide aus dem Depth)"
    );
    let args1 = be.read_deferred_gdr_args().expect("args 1");
    assert_eq!(args1.len(), 2);
    assert_eq!(args1[0].0, 36, "Würfel: 36 Indizes aus dem Pack");
    assert_eq!(args1[1].0, 6, "Wand: 6 Indizes");
    assert_eq!(args1[0].1, 3, "Frame 1: vorn, verborgen, frei — 3 Würfel");
    assert_eq!(args1[1].1, 1, "Frame 1: die Wand");
    assert_eq!(args1[0].2, 0, "first_index Würfel");
    assert_eq!(args1[1].2, 36, "first_index Wand = hinter dem Würfel-Pack");
    assert_eq!(args1[0].3, 0, "base_vertex Würfel");
    assert_eq!(args1[1].3, 24, "base_vertex Wand = hinter 24 Würfel-Ecken");
    assert_eq!(args1[0].4, 0, "first_instance Würfel");
    assert_eq!(
        args1[1].4, 4,
        "first_instance Wand = hinter 4 Würfel-Plätzen"
    );
    let list1_all = be.read_deferred_gdr_list().expect("list 1");
    // Gueltig sind nur die besetzten Plaetze je Schublade — der Rest des
    // Buffers traegt Alte Werte (atomicAdd fuellt nur bis `count`).
    let mut list1: Vec<u32> =
        list1_all[args1[0].4 as usize..args1[0].4 as usize + args1[0].1 as usize].to_vec();
    list1.extend_from_slice(
        &list1_all[args1[1].4 as usize..args1[1].4 as usize + args1[1].1 as usize],
    );
    list1.sort_unstable();
    assert_eq!(&list1[..], &[0, 2, 3, 4], "Instanz 1 liegt außerhalb");
    let depth1 = be.read_deferred_depth().expect("depth 1");

    // ── Tor 2: Frame 2 cullt gegen die Pyramide aus Frame 1 — der
    // Würfel hinter der Wand fällt weg, die Nachbarn bleiben.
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
    .expect("Getrieben-Frame 2");
    let args2 = be.read_deferred_gdr_args().expect("args 2");
    assert_eq!(args2[0].1, 2, "Frame 2: nur vorn + frei");
    assert_eq!(
        args2[1].1, 1,
        "Frame 2: die Wand bleibt (Selbst-Tiefen-Marge)"
    );
    let list2_all = be.read_deferred_gdr_list().expect("list 2");
    let mut list2: Vec<u32> =
        list2_all[args2[0].4 as usize..args2[0].4 as usize + args2[0].1 as usize].to_vec();
    list2.extend_from_slice(
        &list2_all[args2[1].4 as usize..args2[1].4 as usize + args2[1].1 as usize],
    );
    list2.sort_unstable();
    assert_eq!(&list2[..], &[0, 3, 4], "der verdeckte Würfel (2) fehlt");

    // ── Tor 3 (Spiegel): der CPU-Kern fällt über dieselbe Tabelle und
    // dieselbe Pyramide (aus Frame-1-Depth aufgebaut) exakt dieselben
    // Urteile — Anzahlen und sichtbare Mengen je Mesh-Schublade.
    let mut pyr = HiZPyramid::new(W, H);
    pyr.build_from_depth(&depth1);
    let ci = core_instances(&meshes, &insts);
    let index_counts: Vec<u32> = vec![
        cb.indices.as_ref().unwrap().len() as u32,
        wl.indices.as_ref().unwrap().len() as u32,
    ];
    let vp = cam.view_proj();
    let r = core::cull(
        &ci,
        &index_counts,
        &vp,
        Some((W, H)),
        Some((&pyr, frame.hiz_epsilon)),
    );
    assert_eq!(
        r.args[0].instance_count, args2[0].1,
        "Würfel-Anzahl GPU == Kern"
    );
    assert_eq!(
        r.args[1].instance_count, args2[1].1,
        "Wand-Anzahl GPU == Kern"
    );
    assert_eq!(&r.bases[..], &[0, 4], "Schubladen-Anfang je Kapazitaet");
    for (m, fi, cnt) in [
        (0usize, args2[0].4, args2[0].1),
        (1, args2[1].4, args2[1].1),
    ] {
        let base = r.bases[m] as usize;
        let mut cpu_ids = r.list[base..base + cnt as usize].to_vec();
        cpu_ids.sort_unstable();
        let mut gpu_ids = list2_all[fi as usize..fi as usize + cnt as usize].to_vec();
        gpu_ids.sort_unstable();
        assert_eq!(cpu_ids, gpu_ids, "sichtbare Mengen je Schublade gleich");
    }
    // Frame 1 gegen leere Pyramide: der Kern sagt dasselbe wie die GPU.
    let empty = HiZPyramid::new(W, H);
    let r1 = core::cull(
        &ci,
        &index_counts,
        &vp,
        Some((W, H)),
        Some((&empty, frame.hiz_epsilon)),
    );
    assert_eq!(r1.args[0].instance_count, args1[0].1);
    assert_eq!(r1.args[1].instance_count, args1[1].1);

    // ── Tor 4 (kanalgleich): der Getrieben-Frame malt dieselben
    // G-Buffer-Bilder wie der klassische per-Batch-Pfad — der
    // ausgelassene verdeckte Würfel liegt hinter der Wand, die
    // Tiefenprüfung macht seinen Verzicht unsichtbar.
    let mut nat = WgpuBackend::new();
    nat.init().expect("Adapter auch für nativ");
    nat.resize(W, H);
    let bs = classic_batches(&cb, &wl);
    nat.render_deferred(&cam, &bs, h, &li, None, None, None, None, None, None, None)
        .expect("klassischer Vergleichsframe");
    let (_, _, native) = nat.read_deferred_rgba().expect("read nativ");
    let (_, _, driven) = be.read_deferred_rgba().expect("read getrieben");
    assert_eq!(
        native, driven,
        "Getrieben-Pfad und klassischer Pfad müssen kanalidentisch malen"
    );
}
