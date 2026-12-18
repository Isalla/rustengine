//! Beweis für M19 Kiste 3: Zwei-Pfad-Parität. Dieselbe Szene, vier
//! Stufen — klassisch (Batch-Liste), getrieben (Instanz-Tabelle),
//! Maschen (Meshlet-Indirect) und Sichtpuffer (Materialisierung) —
//! malen das **Endbild Byte für Byte gleich**, Szene für Szene.
//!
//! Die Kette hinter der Geometrie (Licht, Schatten, Temporal, Tonemap)
//! ist allen Stufen gemeinsam; die Parität beweist, daß die schwere
//! Geometrie-Stufe dieselben G-Buffer-Kanäle, dieselbe Tiefe und — seit
//! dieser Kiste — auch dieselben Schatten-Werfer aus der Tabelle stellt
//! wie die klassische Batch-Zeichnung. Okklusions-Szenen laufen über
//! mehrere Frames: die Hi-Z-Pyramide zwingt die Meshlet-Stufe zu
//! anderen (konservativeren) Verwerfungen als die Batch-Stufe — die
//! sichtbaren Pixel müssen trotzdem identisch bleiben.
//!
//! Ohne Adapter wird ehrlich übersprungen (Hausdoktrin); in der CI
//! läuft das Tor auf llvmpipe.

use re_core::mesh::Mesh;
use re_render::{meshlet as msl_core, Camera, GfxBackend, ToneCurve};
use re_wgpu::{
    DeferredBatch, DeferredHdr, DeferredLight, DeferredPointShadow, DeferredShadow,
    DeferredTemporal, DeferredUpscale, GdrFrame, GdrInstance, WgpuBackend,
};

const W: u32 = 64;
const H: u32 = 64;

/// 0.3-Würfel mit harten Kanten — wie in `meshlet.rs`/`shadow.rs`.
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

/// Horizontaler Boden in y = 0 (die Instanz-Matrix schiebt).
fn floor() -> Mesh {
    let h = 6.0f32;
    Mesh {
        positions: vec![[-h, 0.0, -h], [h, 0.0, -h], [h, 0.0, h], [-h, 0.0, h]],
        normals: Some(vec![[0.0, 1.0, 0.0]; 4]),
        uvs: None,
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

/// Die Wand: 3×3-Quad in der xy-Ebene, Normale +Z.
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

/// Gitter in der XZ-Ebene: 20×20 Kacheln à 0.5 — zerlegt in ~25 Ballen.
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

/// Eine Stufe der Paritäts-Tafel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stufe {
    Klassisch,
    Getrieben,
    Maschen,
    Sichtpuffer,
}

/// Eine Szene: dieselbe Instanz-Tabelle für alle Stufen — die
/// Batch-Liste des klassischen Pfads wird aus ihr abgeleitet, Zug um
/// Zug (albedo.a = Metallic, params = [roughness, material_id/255]).
struct Szene {
    name: &'static str,
    meshes: Vec<Mesh>,
    insts: Vec<GdrInstance>,
    cam: Camera,
    lights: Vec<DeferredLight>,
    hdr: DeferredHdr,
    shadow: Option<DeferredShadow>,
    pshadow: Option<DeferredPointShadow>,
    temporal: Option<DeferredTemporal>,
    upscale: Option<DeferredUpscale>,
    frames: u32,
}

impl Szene {
    fn batches(&self) -> Vec<DeferredBatch<'_>> {
        self.insts
            .iter()
            .map(|i| DeferredBatch {
                mesh: &self.meshes[i.mesh],
                world: i.world,
                albedo: [i.albedo[0], i.albedo[1], i.albedo[2]],
                metallic: i.albedo[3],
                roughness: i.params[0],
                material_id: (i.params[1] * 255.0 + 0.5) as u8,
                bones: None,
            })
            .collect()
    }

    /// Die Endbild-Bytes nach `frames` Frames dieser Stufe.
    fn fahre(&self, stufe: Stufe) -> (u32, u32, Vec<u8>) {
        let mut be = WgpuBackend::new();
        assert!(be.init().is_ok(), "Adapter war da, geht jetzt nicht mehr?");
        be.resize(W, H);
        let meshes: Vec<&Mesh> = self.meshes.iter().collect();
        let geo =
            matches!(stufe, Stufe::Maschen | Stufe::Sichtpuffer).then(|| msl_core::build(&meshes));
        let batches = self.batches();
        for _ in 0..self.frames {
            let rahmen = match stufe {
                Stufe::Klassisch => None,
                Stufe::Getrieben => Some(GdrFrame::new(&meshes, &self.insts)),
                Stufe::Maschen => Some(
                    GdrFrame::new(&meshes, &self.insts)
                        .with_meshlets(geo.as_ref().expect("Maschenstufe baut Ballen")),
                ),
                Stufe::Sichtpuffer => Some(
                    GdrFrame::new(&meshes, &self.insts)
                        .with_meshlets(geo.as_ref().expect("Sichtpuffer baut Ballen"))
                        .with_vis(),
                ),
            };
            be.render_deferred(
                &self.cam,
                &batches,
                self.hdr,
                &self.lights,
                self.upscale,
                self.shadow,
                self.pshadow,
                self.temporal,
                rahmen.as_ref(),
                None,
                None,
            )
            .expect("render_deferred");
        }
        be.read_deferred_rgba().expect("readback")
    }

    /// Das Tor: vier Stufen, ein Bild.
    fn parity(&self) {
        let (kw, kh, klassisch) = self.fahre(Stufe::Klassisch);
        for stufe in [Stufe::Getrieben, Stufe::Maschen, Stufe::Sichtpuffer] {
            let (w, h, schwer) = self.fahre(stufe);
            assert_eq!((kw, kh), (w, h), "Szene `{}`: Bildmaß", self.name);
            let gleich = klassisch
                .iter()
                .zip(&schwer)
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(
                gleich, 0,
                "Szene `{}`: {} Byte anders zwischen klassisch und {stufe:?}",
                self.name, gleich
            );
        }
    }

    /// Ehrlichkeit gegen Null: mit bestelltem Schatten muß das Bild
    /// gegen dieselbe Szene ohne Schatten auf mindestens `min` Bytes
    /// anders sein — sonst beweist das Schatten-Tor nichts.
    fn schatten_wirkt(&self, min: usize) {
        let (_, _, mit) = self.fahre(Stufe::Klassisch);
        let blank = Szene {
            name: self.name,
            meshes: self.meshes.clone(),
            insts: self.insts.clone(),
            cam: self.cam,
            lights: self.lights.clone(),
            hdr: self.hdr,
            shadow: None,
            pshadow: None,
            temporal: self.temporal,
            upscale: self.upscale,
            frames: self.frames,
        };
        let (_, _, ohne) = blank.fahre(Stufe::Klassisch);
        let anders = mit.iter().zip(&ohne).filter(|(a, b)| a != b).count();
        assert!(
            anders >= min,
            "Szene `{}`: Schatten ändert nur {anders} Byte (< {min}) — das Tor wäre hohl",
            self.name
        );
    }
}

fn hdr() -> DeferredHdr {
    DeferredHdr {
        exposure: 1.0,
        light_intensity: 5.0,
        curve: ToneCurve::Aces,
    }
}

fn t(x: f32, y: f32, z: f32) -> glam::Mat4 {
    glam::Mat4::from_translation(glam::Vec3::new(x, y, z))
}

/// Liegende Gitterebene auf y = 0 (der Boden des Raums).
fn laid() -> glam::Mat4 {
    glam::Mat4::IDENTITY
}

/// Stehendes Gitter (frontparallele Wand) in der xy-Ebene — dieselbe
/// Drehung wie `stand` in `meshlet.rs`.
fn stood(z: f32) -> glam::Mat4 {
    t(0.0, 0.0, z) * glam::Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2)
}

fn inst(mesh: usize, world: glam::Mat4, albedo: [f32; 4], params: [f32; 4]) -> GdrInstance {
    GdrInstance {
        world,
        albedo,
        params,
        mesh,
    }
}

const SHADOW: DeferredShadow = DeferredShadow {
    map_size: 512,
    cascades: 2,
    lambda: 0.6,
    range: 25.0,
    bias_constant: 0.0015,
    bias_slope: 0.006,
};

const PSH: DeferredPointShadow = DeferredPointShadow {
    face_size: 256,
    lights_max: 4,
    near: 0.1,
    bias_constant: 0.002,
    bias_slope: 0.004,
};

/// Kamera wie in `meshlet.rs`: enges Depth-Intervall für saubere
/// Okklusions-Kanten.
fn kamera() -> Camera {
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

/// Kamera für die Schatten-Szenen: blickt schräg auf den Boden.
fn kamera_schraeg() -> Camera {
    let view = glam::Mat4::look_at_rh(
        glam::Vec3::new(0.0, 2.4, 4.2),
        glam::Vec3::new(0.0, 0.0, -1.0),
        glam::Vec3::Y,
    );
    let proj = glam::Mat4::perspective_rh(0.9f32, 1.0, 0.1, 60.0);
    Camera {
        view,
        proj,
        clear_color: [0.02, 0.03, 0.05, 1.0],
    }
}

/// Die Hallen-Szene: Würfel, stehendes Gitter tief, Wand, frei
/// davor — zwei Punktlichter, ein Frame.
fn szene_halle() -> Szene {
    Szene {
        name: "Halle",
        meshes: vec![cube(), grid(), wall()],
        insts: vec![
            inst(
                0,
                t(0.0, -0.25, -3.0),
                [0.5, 0.5, 0.5, 0.0],
                [0.37, 173.0 / 255.0, 0.0, 0.0],
            ),
            inst(
                0,
                t(0.9, 0.4, -5.0),
                [0.5, 0.5, 0.5, 0.0],
                [0.37, 173.0 / 255.0, 0.0, 0.0],
            ),
            inst(
                1,
                stood(-8.0),
                [0.3, 0.4, 0.5, 0.0],
                [0.5, 77.0 / 255.0, 0.0, 0.0],
            ),
            inst(
                2,
                t(-1.4, -0.2, -4.0),
                [0.2, 0.6, 0.4, 0.0],
                [0.7, 9.0 / 255.0, 0.0, 0.0],
            ),
        ],
        cam: kamera(),
        lights: vec![
            DeferredLight {
                position: [0.0, 0.0, 1.0],
                range: 8.0,
                color: [1.0, 0.6, 0.3],
                intensity: 8.0,
                cast_shadow: false,
            },
            DeferredLight {
                position: [1.5, 1.0, -2.0],
                range: 6.0,
                color: [0.4, 0.7, 1.0],
                intensity: 5.0,
                cast_shadow: false,
            },
        ],
        hdr: hdr(),
        shadow: None,
        pshadow: None,
        temporal: None,
        upscale: None,
        frames: 1,
    }
}

/// Okklusion: die Wand sitzt dicht vor der Kamera, das Gitter dahinter
/// wird über mehrere Frames von der wachsenden Pyramide verdeckt —
/// die Meshlet-Stufe verwirft dann Ballen, die die Batch-Stufe
/// trotzdem zeichnet. Die Pixel dürfen davon nichts merken.
fn szene_okklusion() -> Szene {
    Szene {
        name: "Okklusion",
        meshes: vec![wall(), grid()],
        insts: vec![
            inst(
                0,
                t(0.0, 0.0, -3.2),
                [0.7, 0.25, 0.2, 0.0],
                [0.6, 33.0 / 255.0, 0.0, 0.0],
            ),
            inst(
                1,
                stood(-8.0),
                [0.3, 0.4, 0.5, 0.0],
                [0.5, 77.0 / 255.0, 0.0, 0.0],
            ),
        ],
        cam: kamera(),
        lights: vec![DeferredLight {
            position: [0.0, 0.0, 1.5],
            range: 8.0,
            color: [1.0, 0.6, 0.3],
            intensity: 8.0,
            cast_shadow: false,
        }],
        hdr: hdr(),
        shadow: None,
        pshadow: None,
        temporal: None,
        upscale: None,
        frames: 3,
    }
}

/// Kaskaden-Schatten: Würfel über dem Boden — die Sonne (LIGHT_DIR)
/// wirft durch die Kaskaden-Kette. Seit dieser Kiste stellen die
/// Treiber-Stufen ihre Werfer aus der Instanz-Tabelle.
fn szene_schatten() -> Szene {
    Szene {
        name: "Schatten",
        meshes: vec![cube(), floor()],
        insts: vec![
            inst(
                0,
                t(0.0, 0.32, -1.0),
                [0.6, 0.6, 0.65, 0.0],
                [0.4, 200.0 / 255.0, 0.0, 0.0],
            ),
            inst(
                0,
                t(-0.8, 0.32, -2.0),
                [0.6, 0.6, 0.65, 0.0],
                [0.4, 200.0 / 255.0, 0.0, 0.0],
            ),
            inst(
                1,
                laid(),
                [0.35, 0.4, 0.45, 0.0],
                [0.8, 12.0 / 255.0, 0.0, 0.0],
            ),
        ],
        cam: kamera_schraeg(),
        lights: vec![DeferredLight {
            position: [2.0, 3.0, 2.0],
            range: 12.0,
            color: [1.0, 0.7, 0.4],
            intensity: 6.0,
            cast_shadow: false,
        }],
        hdr: hdr(),
        shadow: Some(SHADOW),
        pshadow: None,
        temporal: None,
        upscale: None,
        frames: 1,
    }
}

/// Punktlicht-Schatten: das werfende Licht hängt über dem Würfel,
/// der Atlas läuft über die sechs Würfel-Gesichter je Slot.
fn szene_punktschatten() -> Szene {
    Szene {
        name: "Punktschatten",
        meshes: vec![cube(), floor()],
        insts: vec![
            inst(
                0,
                t(0.0, 0.32, -1.0),
                [0.6, 0.6, 0.65, 0.0],
                [0.4, 200.0 / 255.0, 0.0, 0.0],
            ),
            inst(
                1,
                laid(),
                [0.35, 0.4, 0.45, 0.0],
                [0.8, 12.0 / 255.0, 0.0, 0.0],
            ),
        ],
        cam: kamera_schraeg(),
        lights: vec![
            DeferredLight {
                position: [0.0, 2.2, -1.0],
                range: 6.0,
                color: [1.0, 0.8, 0.6],
                intensity: 9.0,
                cast_shadow: true,
            },
            DeferredLight {
                position: [1.6, 1.2, 1.2],
                range: 4.0,
                color: [0.3, 0.6, 1.0],
                intensity: 3.0,
                cast_shadow: false,
            },
        ],
        hdr: hdr(),
        shadow: None,
        pshadow: Some(PSH),
        temporal: None,
        upscale: None,
        frames: 1,
    }
}

/// Zeit und Lupe: halbe interne Auflösung, TAA mit Jitter, FSR-RCAS —
/// über drei Frames. Der Jitter ist Stufen-unabhängig (Frame-Zähler),
/// die Geschichte muß Zug um Zug mitwachsen.
fn szene_zeit_lupe() -> Szene {
    let mut s = szene_halle();
    s.name = "Zeit und Lupe";
    s.frames = 3;
    s.temporal = Some(DeferredTemporal {
        scale: 2,
        blend: 0.1,
        box_k: 1.25,
        box_extend: 0.6,
        jitter_frames: 16,
        sharpness_stops: 2.0,
    });
    s.upscale = Some(DeferredUpscale {
        scale: 2,
        sharpness_stops: 2.0,
    });
    s
}

#[test]
fn schwere_und_klassische_stufe_malen_bytegleich() {
    let mut probe = WgpuBackend::new();
    if probe.init().is_err() {
        eprintln!("kein Adapter — Test uebersprungen");
        return;
    }
    for sz in [
        szene_halle(),
        szene_okklusion(),
        szene_schatten(),
        szene_punktschatten(),
        szene_zeit_lupe(),
    ] {
        sz.parity();
        println!("PARITAET OK: {}", sz.name);
    }
    // Wirksamkeits-Gegenprobe: die Schatten-Szenen müssen wirklich
    // werfen — sonst wäre ihr Tor hohl.
    szene_schatten().schatten_wirkt(16);
    println!("PARITAET OK: Schatten werfen nachweislich");
    szene_punktschatten().schatten_wirkt(16);
    println!("PARITAET OK: Punktlicht-Atlas wirft nachweislich");
}
