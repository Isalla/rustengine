//! Beweis für M17 Kasten 1 (Box C): der WGSL-Spiegel `field.wgsl`
//! (getrieben von `re_wgpu::FieldGpu`) rechnet denselben Takt wie der
//! CPU-Kern `re_fields::Field` — Zelle für Zelle über mehrere Takte.
//! Vier Tore: der Block (Umströmung: Düse, Nachlauf, Wirbel), der
//! ungerade Jacobi-PingPong (Endregion in Druck-B), die Turbulenz
//! (der Brunnen zieht die Rauschmatten auf der CPU, beide Seiten
//! verzehren dieselben Frames) und der Clipmap-Stapel (jede Ebene
//! des Welt-Stapels, Takt-Budget 2^k aus `stepped`). Läuft headless
//! auf devki und in der CI (Software-Adapter llvmpipe).

use re_fields::{Field, FieldCfg, FieldStack, Rect, StackCfg};
use re_wgpu::{FieldGpu, FieldInit};

/// Toleranz: FMA-Kontraktion und Sqrt-Ulps auf der GPU kosten
/// Rechenpfad-Ulps, die die Advektion über die Takte leicht
/// aufzieht; relativ plus fester Sockel — ehrliche Spiegel-Duldung,
/// keine Verdeckung: die gemessene Maximalabweichung wird ausgegeben.
fn within(a: f32, b: f32) -> bool {
    (a - b).abs() <= 2e-3 + 2e-3 * a.abs().max(b.abs())
}

fn feld_cfg_turb(w: usize, h: usize, iters: u32, turb: f32) -> FieldCfg {
    FieldCfg {
        w,
        h,
        cell: 0.5,
        dt: 1.0 / 30.0,
        wind: [2.0, 0.0],
        turbulence: turb,
        vorticity: 2.0,
        iters,
        origin: [0.0, 0.0],
        seed: 3,
    }
}

fn feld_cfg(w: usize, h: usize, iters: u32) -> FieldCfg {
    feld_cfg_turb(w, h, iters, 0.0)
}

fn init_von(f: &Field, cfg: &FieldCfg) -> FieldInit {
    FieldInit {
        w: cfg.w,
        h: cfg.h,
        cell: cfg.cell,
        dt: cfg.dt,
        wind: cfg.wind,
        vorticity: cfg.vorticity,
        turbulence: cfg.turbulence,
        iters: cfg.iters,
        solid: f.solid_mask().to_vec(),
    }
}

/// Zelle-für-Zelle-Vergleich; gibt die größte Abweichung zurück.
fn vergleiche(name: &str, cpu: &Field, gpu: &[[f32; 2]]) -> f32 {
    let (w, h) = cpu.dims();
    assert_eq!(w * h, gpu.len(), "{name}: Feldgröße");
    let mut max_d = 0.0f32;
    for y in 0..h {
        for x in 0..w {
            let c = cpu.cell_vel(x, y);
            let g = gpu[y * w + x];
            for k in 0..2 {
                max_d = max_d.max((c[k] - g[k]).abs());
                assert!(
                    within(c[k], g[k]),
                    "{name}: Zelle ({x},{y}) Achse {k}: cpu {c:?} gpu {g:?}"
                );
            }
        }
    }
    max_d
}

#[test]
fn gpu_spiegelt_den_block_takt_fuer_takt() {
    let gpu = match FieldGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("kein Adapter ({e}) — Test übersprungen");
            return;
        }
    };
    let cfg = feld_cfg(96, 48, 16);
    let mut cpu = Field::new(cfg);
    cpu.add_rect(44, 12, 52, 34);
    for _ in 0..60 {
        cpu.step();
    }
    let out = gpu.run(&init_von(&cpu, &cfg), 60).expect("feld-block");
    let d = vergleiche("block", &cpu, &out);
    eprintln!("block: Maximalabweichung {d:.3e} m/s");

    // Rand und Feststoff stehen auf der GPU bitgenau — pin ist exakt.
    let (w, h) = cpu.dims();
    for y in 0..h {
        for x in 0..w {
            if cpu.is_solid(x, y) {
                assert_eq!(out[y * w + x], [0.0, 0.0], "Feststoff lebt: ({x},{y})");
            } else if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                assert_eq!(out[y * w + x], [2.0, 0.0], "Rand lose: ({x},{y})");
            }
        }
    }
    // Nicht trivial: Die Strömung muss entwickelt sein — die Umströmung
    // des Blocks hebt die Vertikalkomponente weit über Null.
    let max_w = out.iter().map(|v| v[1].abs()).fold(0.0f32, f32::max);
    assert!(max_w > 0.3, "kein Fluss entwickelt: max |w| {max_w}");
}

#[test]
fn gpu_pingpongungerade_endregion() {
    let gpu = match FieldGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("kein Adapter ({e}) — Test übersprungen");
            return;
        }
    };
    // Ungerade Jacobi-Zahl: Die Druck-Endregion liegt in Druck-B —
    // der Gradientenabzug muss sie lesen, nicht A.
    let cfg = feld_cfg(64, 32, 15);
    let mut probe = Field::new(cfg);
    probe.add_rect(28, 6, 34, 20);
    let init = init_von(&probe, &cfg);
    // Taktweiser Vergleich: CPU schreitet fort, der GPU-Spiegel
    // startet je Takt frisch ab Takt 0 — erster Bruch wird benannt.
    for k in 1..=12usize {
        probe.step();
        let out = gpu.run(&init, k).expect("feld-ungerade");
        let (w, h) = probe.dims();
        for y in 0..h {
            for x in 0..w {
                let c = probe.cell_vel(x, y);
                let g = out[y * w + x];
                assert!(
                    c == g,
                    "ungerade: erster Bruch bei Takt {k} Zelle ({x},{y}): cpu {c:?} gpu {g:?}"
                );
            }
        }
    }
}

/// Der Turbulenz-Spiegel: ein Schattenfeld zieht die Rauschmatten
/// aus dem Brunnen — genau die Folge, die der Kern in step() zöge —
/// und beide Seiten verzehren Frame für Frame dieselben Werte. Das
/// Tor verlangt Bitgenauigkeit: der Brunnen wohnt auf der CPU, die
/// GPU rechnet nur nach.
#[test]
fn gpu_spiegelt_die_turbulenz() {
    let gpu = match FieldGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("kein Adapter ({e}) — Test übersprungen");
            return;
        }
    };
    let c = feld_cfg_turb(64, 32, 12, 0.15);
    let mut cpu = Field::new(c);
    cpu.add_rect(24, 6, 30, 24);
    let mut schatten = Field::new(c);
    schatten.add_rect(24, 6, 30, 24);
    let init = init_von(&cpu, &c);
    let mut frames = Vec::new();
    for _ in 0..40 {
        let n = schatten.next_noise();
        cpu.step_with_noise(&n);
        frames.push(n);
    }
    let out = gpu.run_with_noise(&init, &frames).expect("feld-turbulenz");
    let d = vergleiche("turbulenz", &cpu, &out);
    eprintln!("turbulenz: Maximalabweichung {d:.3e} m/s");
    assert_eq!(d, 0.0, "Turbulenz-Spiegel nicht bitgenau");
}

/// Der Stapel-Spiegel (Box C an Box B): ein Clipmap-Stapel aus drei
/// Ebenen mit Hindernis läuft 32 Stapel-Takte — Ebene k taktet dabei
/// nur in jeder 2^k-ten Runde. Der Spiegel bekommt je Ebene das
/// Anfangspaket von Takt 0 und genau die Zahl Taktschritte, die der
/// Stapel selbst meldet (`stepped`, beglichen auf Zellen); Vergleich
/// bitgenau Zelle für Zelle. Damit ist die Parität nicht nur für den
/// Einzelblock bewiesen, sondern für jede Ebene des Welt-Stapels.
#[test]
fn gpu_spiegelt_den_stapel_ebene_fuer_ebene() {
    let gpu = match FieldGpu::new() {
        Ok(g) => g,
        Err(e) => {
            eprintln!("kein Adapter ({e}) — Test übersprungen");
            return;
        }
    };
    let sc = StackCfg {
        levels: 3,
        w: 64,
        h: 32,
        base_cell: 0.5,
        dt: 1.0 / 30.0,
        wind: [2.0, 0.0],
        turbulence: 0.0,
        vorticity: 2.0,
        iters: 12,
        seed: 5,
    };
    let cam = [12.0, 8.0];
    let mut stapel = FieldStack::new(sc, cam);
    stapel.add_rect(Rect {
        x0: 9.0,
        z0: 6.0,
        x1: 12.0,
        z1: 11.0,
    });
    // Anfangspakete von Takt 0 — bevor der Stapel den ersten Schritt tut.
    let inits: Vec<FieldInit> = (0..sc.levels)
        .map(|k| FieldInit {
            w: sc.w,
            h: sc.h,
            cell: stapel.cell(k),
            dt: stapel.dt(k),
            wind: sc.wind,
            vorticity: sc.vorticity,
            turbulence: sc.turbulence,
            iters: sc.iters,
            solid: stapel.level(k).solid_mask().to_vec(),
        })
        .collect();
    for _ in 0..32 {
        stapel.step();
    }
    let zellen = (sc.w * sc.h) as u64;
    for (k, init) in inits.iter().enumerate() {
        let tret = (stapel.stepped()[k] / zellen) as usize;
        assert!(tret > 0, "Ebene {k} taktete nie");
        let out = gpu.run(init, tret).expect("feld-stapel");
        let d = vergleiche(&format!("stapel/{k}"), stapel.level(k), &out);
        eprintln!("stapel ebene {k}: {tret} Takte, Maximalabweichung {d:.3e} m/s");
        assert_eq!(d, 0.0, "Stapel-Ebene {k} nicht bitgenau gespiegelt");
    }
}
