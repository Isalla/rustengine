//! Beweis für M6 Box 1 (Radiance Cascades): der WGSL-Compute-Spiegel
//! `rc.wgsl` (getrieben von `re_wgpu::RcGpu`) liefert dasselbe
//! Kaskadenfeld wie der CPU-Kern `re_render::gi` — Tap für Tap, über
//! alle Level, Richtungen und Kanäle. Zwei Szenen: die Deckplatte mit
//! Schlitz (harte Verdeckung — prüft Extinktion und Klemmung) und der
//! offene Flächenemitter mit Ambient (Fixpunkt von Hand: 61·e plus
//! Endlevel und Ambient — prüft Einheiten und Trapezbeiträge). Läuft
//! headless auf dem Pi und in der CI (Software-Adapter llvmpipe).

use re_render::gi::{grid_dim, RcCascades, RcConfig, RcScene};
use re_wgpu::RcGpu;

/// Toleranz: FMA-Kontraktion und cos/sin-Ulps auf der GPU kosten
/// Rechenpfad-Ulps; die Werte skalieren mit der Schrittweite, daher
/// relativ plus fester Sockel.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 1e-3 + 1e-5 * a.abs().max(b.abs())
}

/// Gate-Konfiguration wie im Kern-Modul: acht Richtungen auf allen
/// Leveln, dazu ein Ambient-Signal (prüft den Endlevel-Pfad).
fn cfg(start: usize, n_levels: usize) -> RcConfig {
    RcConfig {
        start_texels: start,
        angles: vec![8; n_levels],
        ambient: [0.1, 0.2, 0.3],
    }
}

/// Himmel ab y 34, schwarze Deckplatte y 32..33 mit Schlitz x 24..39.
fn deckplatte() -> RcScene {
    let mut s = RcScene::new(64, 64);
    s.fill_rect(0, 34, 64, 30, [255, 255, 255, 0]);
    s.fill_rect(0, 32, 64, 2, [0, 0, 0, 255]);
    s.fill_rect(24, 32, 16, 2, [0, 0, 0, 0]);
    s
}

/// Volles Bild emittert, Deckung überall 0 — der von Hand rechenbare
/// Fall (Fixpunkt 61·e plus Ambient-Kette).
fn emitter() -> RcScene {
    let mut s = RcScene::new(64, 64);
    s.fill_rect(0, 0, 64, 64, [200, 100, 50, 0]);
    s
}

/// Tap-für-Tap-Vergleich beider Felder: gleiche Levelzahl, gleiche
/// Raster, jeder Wert innerhalb der Toleranz.
fn vergleiche(name: &str, cpu: &RcCascades, gpu: &[Vec<[f32; 3]>]) {
    assert_eq!(cpu.levels.len(), gpu.len(), "{name}: Levelzahl weicht ab");
    for (l, (c, g)) in cpu.levels.iter().zip(gpu).enumerate() {
        assert_eq!(c.len(), g.len(), "{name}: Level {l} Länge");
        for (i, (a, b)) in c.iter().zip(g).enumerate() {
            for k in 0..3 {
                assert!(
                    within(a[k], b[k]),
                    "{name}: Level {l} Tap {i} Kanal {k}: cpu {:?} gpu {:?} (g = {})",
                    a,
                    b,
                    grid_dim(&cpu.cfg, cpu.max_dim, l)
                );
            }
        }
    }
    // Spot-Probe: ein Gitterpunkt mit Blick aus der Schlitzspalte
    // muss auf beiden Seiten hell sein.
    let cpu_hell = cpu.sample(0, 8, 6, 2);
    let g = grid_dim(&cpu.cfg, cpu.max_dim, 0);
    let n = cpu.cfg.angles[0].max(1);
    let gpu_hell = gpu[0][(6 * g + 8) * n + 2];
    assert!(
        cpu_hell[0] > 1.0 && within(cpu_hell[0], gpu_hell[0]),
        "Spot-Probe Schlitz: cpu {cpu_hell:?} gpu {gpu_hell:?}"
    );
}

#[test]
fn rc_gpu_spiegelt_den_cpu_kern_tap_fuer_tap() {
    let gpu = match RcGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("kein Adapter ({e}) — Test übersprungen");
            return;
        }
    };
    let c = cfg(4, 8);

    // Tor 1: harte Verdeckung — Klemmung und Extinktion Zug für Zug.
    let scene = deckplatte();
    let mut cpu = RcCascades::new(c.clone(), scene.width, scene.height);
    cpu.run(&scene, 12);
    let out = gpu.run(&scene, &c, 12).expect("rc-deckplatte");
    vergleiche("deckplatte", &cpu, &out);

    // Tor 2: offener Emitter — Einheiten und Trapez über alle Level.
    let scene = emitter();
    let mut cpu = RcCascades::new(c.clone(), scene.width, scene.height);
    cpu.run(&scene, 12);
    let out = gpu.run(&scene, &c, 12).expect("rc-emitter");
    vergleiche("emitter", &cpu, &out);

    // Tor 3: ein einzelner Zug (kein Fixpunkt) — spiegelt auch den
    // Zwischenzustand, damit keine Akkumulation Unterschiede kaschiert.
    let scene = deckplatte();
    let mut cpu = RcCascades::new(c.clone(), scene.width, scene.height);
    cpu.run(&scene, 1);
    let out = gpu.run(&scene, &c, 1).expect("rc-ein-zug");
    vergleiche("ein zug", &cpu, &out);
}

/// M17 Kasten 2: derselbe Beweis mit Weltfenster — der Kern rechnet
/// verankert (`anchored`), der Treiber spiegelt das Fenster
/// (`run_anchored`): Szeneproben über `k·ws + f`, Extinktion in
/// Welt-Texeln, Flug- und Gitterindex im Fenster-Raum. Ein Streifen
/// und eine Deckplatte sitzen im Fenster, damit das Tor nicht gegen
/// lauter Nullen vergleicht.
#[test]
fn rc_gpu_anchored_spiegelt_den_anchored_kern() {
    let gpu = match RcGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("kein Adapter ({e}) — Test übersprungen");
            return;
        }
    };
    let c = cfg(4, 8);
    // Fenster [0.25, 0.35]·0.5: Texel x 16..48, y 22.4..54.4.
    let w = [0.25, 0.35];
    let mut welt = RcScene::new(64, 64);
    welt.fill_rect(20, 26, 12, 4, [255, 255, 255, 0]); // Streifen im Fenster
    welt.fill_rect(16, 44, 32, 2, [0, 0, 0, 255]); // Deckplatte darüber
    let mut cpu = RcCascades::anchored(c.clone(), welt.width, welt.height, w, 0.5);
    cpu.run(&welt, 12);
    let out = gpu.run_anchored(&welt, &c, 12, w, 0.5).expect("rc-fenster");
    assert_eq!(cpu.levels.len(), out.len(), "Levelzahl weicht ab");
    let mut hell = false;
    for (l, (cf, gf)) in cpu.levels.iter().zip(&out).enumerate() {
        assert_eq!(cf.len(), gf.len(), "Level {l} Länge");
        for (i, (a, b)) in cf.iter().zip(gf).enumerate() {
            for k in 0..3 {
                assert!(
                    within(a[k], b[k]),
                    "Fenster-Parität: Level {l} Tap {i} Kanal {k}: cpu {a:?} gpu {b:?}"
                );
            }
        }
        hell |= cf.iter().any(|v| v[0] > 1.0);
    }
    assert!(
        hell,
        "kein Licht im Fenster — das Tor vergleicht nur Nullen"
    );
}
