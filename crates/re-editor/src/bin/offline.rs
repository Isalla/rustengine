//! re-offline — Standbilder und Bakes aus dem Offline-Modus (M7 Box 3).
//!
//! Drei Befehle, ein Kopf:
//!
//! * `re-offline still [out.png] [--passes N] [--width N] [--height N]
//!   [--denoise] [--ev100 X]` — fährt den progressiven Path-Tracer
//!   über der Bodenhalle, optional mit Ray-Reconstruction, und
//!   schreibt die HDR-Pipeline-Ausgabe als PNG. Bevorzugt der
//!   GPU-Pfad (`OfflineGpu`), ohne GPU fällt der Lauf auf den
//!   CPU-Referenzkern zurück.
//! * `re-offline bake [out.bin] [--png vorschau.png] [--res N]
//!   [--samples N] [--seed N]` — backt die einfallende
//!   Bestrahlungsstärke des Bodenfelds (CPU-Referenzkern, damit die
//!   Ausgabe plattformneutral bitstabil ist) als little-endian
//!   f32-Tripel; `--png` legt eine tonemapped Vorschau daneben.
//! * `re-offline frames [out-ordner] --dok folge.seq.json
//!   [--fps N] [--breite N] [--hoehe N] [--passes N] [--kerne N]
//!   [--video]` — backt eine Sequenz Bild für Bild (M15-7): die
//!   camera-Spur treibt den Pfadtracer über derselben Halle, der
//!   Kernel ist `re_editor::bake::frames` — dieselbe Tür wie
//!   `seq.bake` im Editor. `--kerne` (M20) verteilt die Bilder auf
//!   die Backfarm — bytegleich zum Einzelpfad. `--video` (M28,
//!   Kiste 6) schneidet außer den Einzelbildern `film.avi` — ein
//!   unkomprimierter RGB24-Streifen aus denselben Rohbildern,
//!   bitgleich bei jedem Lauf.
//!
//! Alle Ausgaben sind deterministisch: gleicher Aufruf, gleiche
//! Bytes. Das ist das Pi-/CI-Gate der Box 3 jenseits der
//! Spiegel-Parity-Tore — und die Grundlage des Frame-Backens.

use std::path::PathBuf;

use anyhow::{bail, Result};
use image::RgbaImage;
use re_editor::bake::{self, BakeCfg};
use re_render::bake::{bake, BakePatch};
use re_render::offline::{encode, still_linear};
use re_render::pt::{PtCam, PtScene};
use re_render::rr::RrCfg;

fn kamera(breite: u32) -> PtCam {
    PtCam::look_at(
        [0.0, 1.6, 4.0],
        [0.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        breite as f32,
        1.4,
    )
}

/// Bodenfeld in Hallenmitte, 1 cm über der Platte.
fn feld() -> BakePatch {
    BakePatch {
        origin: [-2.0, 0.01, -2.0],
        u: [4.0, 0.0, 0.0],
        v: [0.0, 0.0, 4.0],
        n: [0.0, 1.0, 0.0],
    }
}

fn schreibe_png(pfad: &PathBuf, w: u32, h: u32, rgba: &[u8]) -> Result<()> {
    let bild = RgbaImage::from_raw(w, h, rgba.to_vec())
        .ok_or_else(|| anyhow::anyhow!("RGBA-Puffer passt nicht zu {w}x{h}"))?;
    bild.save(pfad)?;
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let befehl = args.first().map(String::as_str).unwrap_or("still");
    match befehl {
        "still" => still(&args[1..]),
        "bake" => bake_cmd(&args[1..]),
        "frames" => frames_cmd(&args[1..]),
        other => bail!("unbekannter Befehl {other} — erwartet: still | bake | frames"),
    }
}

/// Wert eines `--key wert`-Paares.
fn opt(args: &[String], key: &str) -> Option<String> {
    let pos = args.iter().position(|a| a == key)?;
    args.get(pos + 1).filter(|v| !v.starts_with("--")).cloned()
}

fn flag(args: &[String], key: &str) -> bool {
    args.iter().any(|a| a == key)
}

/// Erster freier Pfad: ein Argument ohne `--` und kein Optionswert.
/// Optionswerte erkennt man daran, dass das Wort davor ein bekanntes
/// `--key` ist.
fn erster_freier_pfad(args: &[String]) -> Option<PathBuf> {
    const OPTIONEN: &[&str] = &[
        "--passes",
        "--width",
        "--height",
        "--ev100",
        "--res",
        "--samples",
        "--seed",
        "--png",
        "--fps",
        "--breite",
        "--hoehe",
        "--passes",
        "--dok",
    ];
    args.iter()
        .enumerate()
        .find(|(i, a)| {
            !a.starts_with("--") && !(*i > 0 && OPTIONEN.contains(&args[i - 1].as_str()))
        })
        .map(|(_, a)| PathBuf::from(a))
}

fn still(args: &[String]) -> Result<()> {
    let ausweg = erster_freier_pfad(args).unwrap_or_else(|| PathBuf::from("still.png"));
    let passes: u32 = opt(args, "--passes")
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(32);
    let w: u32 = opt(args, "--width")
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(64);
    let h: u32 = opt(args, "--height")
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(64);
    let ev100: f32 = opt(args, "--ev100")
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(1.0);
    let denoise = flag(args, "--denoise");
    let (sdf, albedo) = bake::halle();
    let sc = PtScene {
        sdf: &sdf,
        albedo: &albedo,
        ior: &[],
        cfg: bake::tracer_cfg(),
    };
    let cam = kamera(w);
    let rr = RrCfg::default();
    let auftrag = if denoise { Some(&rr) } else { None };
    // Der GPU-Pfad hängt am Fenster-Feature (dasselbe Tor wie
    // re-wgpu im Editor): ohne es fährt der CPU-Referenzkern.
    #[cfg(feature = "window")]
    let linear = match re_wgpu::OfflineGpu::new() {
        Ok(geraet) => geraet.still(&sc, &cam, w, h, passes, auftrag)?,
        Err(e) => {
            eprintln!("keine GPU ({e}) — CPU-Referenzkern");
            still_linear(&sc, &cam, w, h, passes, auftrag)
        }
    };
    #[cfg(not(feature = "window"))]
    let linear = {
        let _ = &sc;
        still_linear(&sc, &cam, w, h, passes, auftrag)
    };
    let rgba = encode(&linear, ev100);
    schreibe_png(&ausweg, w, h, &rgba)?;
    println!(
        "still {}: {w} x {h}, {passes} Pässe{}",
        ausweg.display(),
        if denoise { ", entrauscht" } else { "" }
    );
    Ok(())
}

fn bake_cmd(args: &[String]) -> Result<()> {
    let ausweg = erster_freier_pfad(args).unwrap_or_else(|| PathBuf::from("bake.bin"));
    let res: u32 = opt(args, "--res")
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(16);
    let samples: u32 = opt(args, "--samples")
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(64);
    let seed: u32 = opt(args, "--seed")
        .map(|v| v.parse())
        .transpose()?
        .unwrap_or(9);
    let (sdf, albedo) = bake::halle();
    let sc = PtScene {
        sdf: &sdf,
        albedo: &albedo,
        ior: &[],
        cfg: bake::tracer_cfg(),
    };
    // Der Backofen läuft auf dem Referenzkern — die Ausgabe soll auf
    // jeder Plattform bitgleich werden (Buildfarm-Grundlage).
    let feld_werte = bake(&sc, &feld(), res, samples, seed);
    let mut bytes = Vec::with_capacity(feld_werte.len() * 12);
    for p in &feld_werte {
        for v in p {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    std::fs::write(&ausweg, &bytes)?;
    println!(
        "bake: {} ({res} x {res}, {samples} Muster)",
        ausweg.display()
    );
    if let Some(vorschau) = opt(args, "--png").map(PathBuf::from) {
        let rgb: Vec<f32> = feld_werte.iter().flatten().copied().collect();
        let rgba = encode(&rgb, 1.0);
        schreibe_png(&vorschau, res, res, &rgba)?;
        println!("vorschau: {}", vorschau.display());
    }
    Ok(())
}

/// M15-7: die Folge Bild für Bild — derselbe Kernel wie die Tür `seq.bake`.
fn frames_cmd(args: &[String]) -> Result<()> {
    let ausweg = erster_freier_pfad(args).unwrap_or_else(|| PathBuf::from("frames"));
    let dok_pfad = opt(args, "--dok")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("--dok <folge.seq.json> fehlt — ohne Dokument kein Back"))?;
    let text = std::fs::read_to_string(&dok_pfad)?;
    let doc: re_editor::SeqDoc = serde_json::from_str(&text)?;
    let zahl = |key: &str, default: u32| -> Result<u32> {
        Ok(opt(args, key)
            .map(|v| v.parse())
            .transpose()?
            .unwrap_or(default))
    };
    let cfg = BakeCfg {
        fps: zahl("--fps", 12)?,
        breite: zahl("--breite", 96)?,
        hoehe: zahl("--hoehe", 54)?,
        passes: zahl("--passes", 4)?,
    };
    // M20: `--kerne n` wirft die Bilder auf die Backfarm (1..64) —
    // bytegleich zum Einzelpfad; ohne Angabe backt der sequentielle
    // Referenzkern.
    let kerne = match opt(args, "--kerne") {
        None => None,
        Some(v) => Some({
            let z = v
                .parse::<usize>()
                .map_err(|_| anyhow::anyhow!("--kerne braucht eine Zahl >= 1"))?;
            if z == 0 || z > bake::MAX_KERN {
                bail!("--kerne außer halb 1..{} (Backfarm-Kappe)", bake::MAX_KERN);
            }
            z
        }),
    };
    let bericht = bake::frames_und_streifen(
        &doc,
        &cfg,
        &ausweg,
        kerne,
        if flag(args, "--video") {
            Some("film.avi")
        } else {
            None
        },
    )
    .map_err(anyhow::Error::msg)?;
    println!(
        "frames {}: {} Bilder à {} x {}, {} Pässe — Manifest daneben{}",
        ausweg.display(),
        bericht["frames"],
        bericht["breite"],
        bericht["hoehe"],
        bericht["passes"],
        if bericht.get("video").is_some() {
            ", Streifen film.avi"
        } else {
            ""
        }
    );
    Ok(())
}
