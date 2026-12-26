//! Beweis für den Wolkenkasten, zweiten Schlag (die Szene als
//! Wind-Verbraucher): der Wolkenzweig von `d-froxel` kennt die
//! Wind-Uniforme und injiziert Zug-für-Zug dieselben Zellwerte wie der
//! CPU-Kern `inject_with_cloud_wind` — Wirbel, Drift, Dehnung und
//! Riss-Blende sitzen in der verformten Dichte. Zwei Winde müssen zwei
//! verschiedene Decken malen (sonst wäre die Parity gegen einen
//! schlafenden Zweig bewiesen), und Wind ohne bestellte Hülle muss das
//! Raster bitgenau unverändert lassen. Dieselbe Doktrin und dieselbe
//! Band-Toleranz wie in `tests/clouds.rs`: nahe der Kamera trifft die
//! Tap-Toleranz, jenseits ~150 m trägt die Tiefen-Kancellation einige
//! Zentimeter in den Zellmittelpunkt, dort gilt die 5-%-Kappe. Läuft
//! headless auf dem Software-Adapter (llvmpipe).

use re_render::clouds::CloudLayer;
use re_render::froxel::{FogField, FogLight, FroxelGrid};
use re_render::wolkenform::{Wirbel, Wolkenwind};
use re_render::{Camera, GfxBackend, ToneCurve};
use re_wgpu::{DeferredBatch, DeferredFroxel, DeferredHdr, DeferredLight, WgpuBackend, LIGHT_DIR};

// Zweierpotenten Kanten (BUG-001 — dieselbe Wahl wie im Nebel-Tor).
const W: u32 = 512;
const H: u32 = 256;
const GX: u32 = 32;
const GY: u32 = 18;
const GZ: u32 = 24;

/// Tap-Toleranz (Obergrenze, dieselbe Doktrin wie im Nebel-Tor).
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Horizontale Einheitsfläche (per Batch auf den Boden gekippt).
fn quad(half: f32) -> re_core::mesh::Mesh {
    re_core::mesh::Mesh {
        positions: vec![
            [-half, -half, 0.0],
            [half, -half, 0.0],
            [half, half, 0.0],
            [-half, half, 0.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

fn fog_field() -> FogField {
    FogField {
        plane_y: 0.0,
        base_density: 0.35,
        falloff: 0.35,
        extinction: 1.0,
        albedo: [0.8, 0.85, 0.9],
        ambient: [0.1, 0.11, 0.13],
        phase_g: 0.4,
        sun_intensity: 0.6,
        fog_start: 2.0,
        fog_end: 40.0,
    }
}

/// Hülle wie im Wolken-Tor: Schicht 12..24 m, halboffener Himmel.
fn cloud_layer() -> CloudLayer {
    CloudLayer {
        base_y: 12.0,
        top_y: 24.0,
        band: 4.0,
        coverage: 0.6,
        density: 0.9,
        scale: 90.0,
        g: 0.6,
        ms: 0.15,
        albedo: [1.0, 1.0, 1.0],
        seed: 7,
    }
}

/// Kamera mit erhobenem Blick (~25 Grad) — dieselbe Wahl wie im
/// Wolken-Tor: die Hülle liegt im oberen Bildfeld.
fn camera() -> Camera {
    Camera::perspective(
        glam::Vec3::new(0.0, 2.8, 12.0),
        glam::Vec3::new(0.0, 20.0, -30.0),
        glam::Vec3::Y,
        std::f32::consts::FRAC_PI_3,
        W as f32 / H as f32,
    )
}

#[test]
fn der_froxel_wolkenzweig_liest_den_wind_wie_der_kern() {
    let mut be = WgpuBackend::new();
    if be.init().is_err() {
        eprintln!("kein Adapter — Test übersprungen");
        return;
    }
    be.resize(W, H);
    let floor = quad(24.0);
    let bs = vec![DeferredBatch {
        mesh: &floor,
        world: glam::Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        albedo: [0.7, 0.65, 0.55],
        metallic: 0.0,
        roughness: 0.9,
        material_id: 1,
        bones: None,
    }];
    let cam = camera();
    let (_near, far) = cam.depth_range().expect("Perspektiv-Kamera");
    let hdr = DeferredHdr {
        exposure: 1.0,
        light_intensity: 1.0,
        curve: ToneCurve::Aces,
    };
    let chain: Vec<DeferredLight> = Vec::new();
    let fog_lights: Vec<FogLight> = Vec::new();
    let fog = fog_field();
    let cloud = cloud_layer();
    // Sturm mit Wirbel — alle Verformungs-Glieder durchgeschaltet:
    // Drift, Streckung, Risse, Drall, Auge und Trichter.
    let sturm = Wolkenwind::neu(14.0, -9.0, 30.0, 0.6, 2.0, 0.5)
        .unwrap()
        .mit_wirbel(Wirbel::neu(0.0, -30.0, 2.6, 4000.0, 0.9, 0.4).unwrap());
    // Derselbe Sturm eine halbe Minute später — die Drift schiebt.
    let spaeter = Wolkenwind {
        zeit: 60.0,
        ..sturm
    };
    // Wind unter der WIND_MIN-Wächterin — die Decke rührt sich nicht.
    let stille = Wolkenwind::neu(0.03, 0.0, 3600.0, 0.6, 1.2, 0.4).unwrap();

    let bestellung = DeferredFroxel {
        fog: &fog,
        lights: &fog_lights,
        spots: &[],
        cloud: None,
        wind: None,
        temporal: false,
        alpha: 0.0,
        grid: [GX, GY, GZ],
    };
    let mut frame = |f: DeferredFroxel| {
        be.render_deferred(
            &cam,
            &bs,
            hdr,
            &chain,
            None,
            None,
            None,
            None,
            None,
            None,
            Some(f),
        )
        .expect("Frame");
        be.read_froxel_grid().expect("readback Foxel-Raster").3
    };

    // ── Raster A: nur Nebel — die Vergleichsspur ──
    let gpu_a = frame(bestellung);
    // ── Raster B: Hülle im Sturm ──
    let mit_sturm = DeferredFroxel {
        cloud: Some(&cloud),
        wind: Some(&sturm),
        ..bestellung
    };
    let gpu_b = frame(mit_sturm);
    // ── Raster C: derselbe Sturm, spaeter — die Drift zieht ──
    let spaeter_bestellt = DeferredFroxel {
        wind: Some(&spaeter),
        ..mit_sturm
    };
    let gpu_c = frame(spaeter_bestellt);
    // ── Raster D: Wind unter der Waechterin — Decke unverformt ──
    let stille_bestellt = DeferredFroxel {
        wind: Some(&stille),
        ..mit_sturm
    };
    let gpu_d = frame(stille_bestellt);
    // ── Raster E: Wind ohne bestellte Huelle — der Zweig schlaeft ──
    let wind_ohne_wolke = DeferredFroxel {
        wind: Some(&sturm),
        ..bestellung
    };
    let gpu_e = frame(wind_ohne_wolke);

    // CPU-Referenzen über die Wind-Vollspur des Kerns.
    let mut cpu_b = FroxelGrid::new(GX, GY, GZ, far);
    cpu_b
        .inject_with_cloud_wind(
            &fog,
            &fog_lights,
            &[],
            Some(&cloud),
            Some(&sturm),
            &cam,
            LIGHT_DIR,
        )
        .expect("Sturm-Injektion");
    let mut cpu_c = FroxelGrid::new(GX, GY, GZ, far);
    cpu_c
        .inject_with_cloud_wind(
            &fog,
            &fog_lights,
            &[],
            Some(&cloud),
            Some(&spaeter),
            &cam,
            LIGHT_DIR,
        )
        .expect("Drift-Injektion");
    let mut cpu_a = FroxelGrid::new(GX, GY, GZ, far);
    cpu_a.inject_with_clouds(&fog, &fog_lights, &[], Some(&cloud), &cam, LIGHT_DIR);

    // Tap-für-Tap: B gegen den Sturm-Kern, C gegen die Drift-Spur —
    // mit derselben Band-Grenze wie im Wolken-Tor.
    for (cpu, gpu, label) in [(&cpu_b, &gpu_b, "Sturm"), (&cpu_c, &gpu_c, "Drift")] {
        for z in 0..GZ {
            let dm = 0.5 * (cpu.bound(z) + cpu.bound(z + 1));
            let ferne_band = dm > 150.0;
            for y in 0..GY {
                for x in 0..GX {
                    let c = cpu.cell(x, y, z);
                    let o = (((z * GY + y) * GX + x) as usize) * 4;
                    for ch in 0..4 {
                        let (a, b) = (gpu[o + ch], c[ch]);
                        let ok = if ferne_band {
                            (a - b).abs() <= 5e-2 * a.abs().max(b.abs())
                        } else {
                            within(a, b)
                        };
                        assert!(
                            ok,
                            "{label}-Foxel ({x},{y},{z}) Kanal {ch}: gpu {a} cpu {b}"
                        );
                    }
                }
            }
        }
    }

    // Die reine Nebel-Spur des Kerns — sie steckt, welche Zellen
    // nennenswert Wolke tragen (die Huelle fuellt nur einen Teil des
    // Bildfelds; die Randzellen mit Hauch-Dichte verwässern jede Quote).
    let mut nur = FroxelGrid::new(GX, GY, GZ, far);
    nur.inject(&fog, &fog_lights, &cam, LIGHT_DIR);
    let wolkenzellen: Vec<usize> = (0..cpu_a.cells.len())
        .filter(|i| cpu_a.cells[*i][3] > nur.cells[*i][3] + 1e-2)
        .collect();
    assert!(
        wolkenzellen.len() > 200,
        "die Huelle legt kaum Zellen an: {}",
        wolkenzellen.len()
    );

    // Die verformte Decke muss eine andere sein: B gegen die windlose
    // Hüllen-Spur (cpu_a) — die Mehrzahl der Wolkenzellen unterscheidet
    // sich, sonst wäre die Parity gegen einen schlafenden Zweig bewiesen.
    let verformt = wolkenzellen
        .iter()
        .filter(|i| (cpu_a.cells[**i][3] - cpu_b.cells[**i][3]).abs() > 1e-4)
        .count();
    assert!(
        verformt > wolkenzellen.len() / 2,
        "der Sturm verformt die Kern-Decke kaum: {verformt}"
    );
    // Und die GPU malt mit: B gegen A im Raster, Drift: B gegen C.
    let gemalt = wolkenzellen
        .iter()
        .filter(|i| (gpu_a[*i * 4 + 3] - gpu_b[*i * 4 + 3]).abs() > 1e-3)
        .count();
    assert!(
        gemalt > wolkenzellen.len() / 2,
        "der Wind erreicht das GPU-Raster nicht: {gemalt}"
    );
    // Drift-Beweis: zwei Zeiten, zwei Decken. In den gesaettigten
    // Zellen — Himmel dicht zu oder ganz frei — ist die Drift
    // unschuldig, dort kann die Uhr nichts aendern; die Viertel-Marke
    // traegt der Rest allemal (der Kern misst bei diesem Sturm knapp
    // die Haelfte).
    let gewandert = wolkenzellen
        .iter()
        .filter(|i| (gpu_b[*i * 4 + 3] - gpu_c[*i * 4 + 3]).abs() > 1e-3)
        .count();
    assert!(
        gewandert > wolkenzellen.len() / 4,
        "die Weltzeit zieht die GPU-Decke nicht: {gewandert}"
    );

    // Windstille unter der Wächterin: D muss die unverformte Hüllen-
    // Spur treffen — Zug für Zug wie cpu_a (die windlose Wolken-Spur).
    for z in 0..GZ {
        let dm = 0.5 * (cpu_a.bound(z) + cpu_a.bound(z + 1));
        let ferne_band = dm > 150.0;
        for y in 0..GY {
            for x in 0..GX {
                let c = cpu_a.cell(x, y, z);
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                for ch in 0..4 {
                    let (a, b) = (gpu_d[o + ch], c[ch]);
                    let ok = if ferne_band {
                        (a - b).abs() <= 5e-2 * a.abs().max(b.abs())
                    } else {
                        within(a, b)
                    };
                    assert!(ok, "Stille-Foxel ({x},{y},{z}) Kanal {ch}: gpu {a} cpu {b}");
                }
            }
        }
    }

    // Wind ohne bestellte Hülle: E muss bitgenau die Nebel-Spur A
    // tragen — der Windzweig wirkt nur mit Produzent.
    let ruhig = (0..gpu_e.len()).all(|i| gpu_e[i].to_bits() == gpu_a[i].to_bits());
    assert!(ruhig, "Wind ohne Huelle stoert das Raster");
    // Und gegen den CPU-Nebel (nur Nebel, ohne Wolkenzweig): E traegt
    // die reine Nebel-Spur.
    for z in 0..GZ {
        for y in 0..GY {
            for x in 0..GX {
                let c = nur.cell(x, y, z);
                let o = (((z * GY + y) * GX + x) as usize) * 4;
                for ch in 0..4 {
                    assert!(
                        within(gpu_e[o + ch], c[ch]),
                        "Nebel-Foxel E ({x},{y},{z}) Kanal {ch}: gpu {} cpu {}",
                        gpu_e[o + ch],
                        c[ch]
                    );
                }
            }
        }
    }
}
