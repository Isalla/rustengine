//! M15-7: Frame-Backen — eine Folge wird Bild für Bild deterministisch.
//!
//! Ein Kernel, zwei Wege ans Ziel (Paritäts-Doktrin): die Registry-Tür
//! `seq.bake` und der Befehl `re-offline frames` rufen beide [`frames`]
//! auf. Gerendert wird auf dem CPU-Referenzkern
//! (`re_render::offline::still_linear`) — ohne GPU-Treiber-Rauschen,
//! mit fester Bildordnung: gleicher Dokument, gleiche Frames, auf
//! jeder Maschine. Die Kamera-Spur treibt den Pfadtracer über der
//! Bodenhalle (dieselbe Szene wie `re-offline still` und die
//! Spiegel-Tore); Spuren ohne Bildanteil (Anim, Effekt, Audio,
//! Signal, Eigenschaft) meldet der Bericht ehrlich als `ohne_bild`.

use std::path::Path;

use glam::Vec3;
use serde_json::{json, Value};

use re_render::offline::{encode, still_linear};
use re_render::pt::{PtCam, PtCfg, PtScene};
use re_render::sdf::{SdfPrim, SdfScene, V3};

use crate::seq::{SeqDoc, TrackKind};

/// Obergrenzen des Backofens — der Kernel wehrt VOR dem ersten
/// Pixel ab, damit kein halbes Verzeichnis zurückbleibt.
const MAX_KANTE: u32 = 512;
const MAX_FPS: u32 = 60;
const MAX_PASSES: u32 = 64;
const MAX_FRAMES: u32 = 600;

/// Die Bodenhalle — dieselbe Szene wie in `re-offline still` und den
/// Spiegel-Toren. Ein Code, nie ein zweiter Weg.
pub fn halle() -> (SdfScene, Vec<V3>) {
    let black = [0.0; 3];
    let sdf = SdfScene::from_prims(vec![
        SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], black),
        SdfPrim::sphere([0.0, 6.0, 0.0], 2.0, [6.0, 4.5, 3.0]),
        SdfPrim::sphere([1.4, 0.8, 0.0], 0.8, black),
        SdfPrim::sphere([-1.6, 0.6, -0.8], 0.6, black),
    ]);
    let albedo = vec![[0.6, 0.6, 0.62], black, [0.8, 0.25, 0.15], [0.2, 0.4, 0.8]];
    (sdf, albedo)
}

/// Die Tracer-Einstellung der Halle — identisch zu `re-offline still`.
pub fn tracer_cfg() -> PtCfg {
    PtCfg {
        max_depth: 3,
        tmax: 40.0,
        max_steps: 64,
        ..Default::default()
    }
}

/// Eine Einstellung des Backofens.
#[derive(Clone, Copy, Debug)]
pub struct BakeCfg {
    /// Bilder pro Sekunde der Folge.
    pub fps: u32,
    /// Bildbreite in Pixeln.
    pub breite: u32,
    /// Bildhöhe in Pixeln.
    pub hoehe: u32,
    /// Pässe des progressiven Tracers je Bild.
    pub passes: u32,
}

impl Default for BakeCfg {
    fn default() -> Self {
        Self {
            fps: 12,
            breite: 96,
            hoehe: 54,
            passes: 4,
        }
    }
}

impl BakeCfg {
    /// Aus den Tür-Argumenten lesen (alles optional) und die Kappen
    /// prüfen — ein Fehler nennt die Grenze, bevor ein Pixel läuft.
    pub fn aus_args(args: &Value) -> Result<Self, String> {
        let zahl = |name: &str, default: u32, kappe: u32| -> Result<u32, String> {
            match args.get(name) {
                None | Some(Value::Null) => Ok(default),
                Some(v) => {
                    let z = v
                        .as_f64()
                        .filter(|v| v.is_finite() && *v >= 1.0)
                        .ok_or(format!("'{name}' muss eine Zahl >= 1 sein"))?
                        as u32;
                    if z > kappe {
                        return Err(format!("'{name}' {z} ueber der Kappe {kappe}"));
                    }
                    Ok(z)
                }
            }
        };
        Ok(Self {
            fps: zahl("fps", 12, MAX_FPS)?,
            breite: zahl("breite", 96, MAX_KANTE)?,
            hoehe: zahl("hoehe", 54, MAX_KANTE)?,
            passes: zahl("passes", 4, MAX_PASSES)?,
        })
    }
}

/// Blickrichtung aus Gier/Nick — exakt die Editor-Formel
/// (`CameraState::forward`), damit der Back genau so sieht wie die
/// laufende Wiedergabe.
fn blickrichtung(yaw: f64, pitch: f64) -> Vec3 {
    Vec3::new(
        (pitch.cos() * yaw.sin()) as f32,
        pitch.sin() as f32,
        (pitch.cos() * yaw.cos()) as f32,
    )
}

fn kamera(pos: [f64; 3], yaw: f64, pitch: f64, hoehe: u32) -> PtCam {
    let auge = Vec3::new(pos[0] as f32, pos[1] as f32, pos[2] as f32);
    let ziel = auge + blickrichtung(yaw, pitch);
    PtCam::look_at(
        [auge.x, auge.y, auge.z],
        [ziel.x, ziel.y, ziel.z],
        [0.0, 1.0, 0.0],
        hoehe as f32,
        1.4,
    )
}

fn arr3(wert: &Value, schluessel: &str) -> Option<[f64; 3]> {
    let f = wert.get(schluessel)?.as_array()?;
    if f.len() != 3 {
        return None;
    }
    let zahl = |v: &Value| v.as_f64().filter(|v| v.is_finite());
    Some([zahl(&f[0])?, zahl(&f[1])?, zahl(&f[2])?])
}

/// Die Länge der Folge: der späteste Key, oder null.
pub fn dauer(doc: &SeqDoc) -> f64 {
    doc.tracks
        .iter()
        .flat_map(|t| t.keys.iter())
        .map(|k| k.t)
        .fold(0.0_f64, f64::max)
}

/// Der Kernel: die Folge Bild für Bild in `aus` backen —
/// `frame_00000.png` aufwärts, dazu ein `manifest.json` mit allen
/// Einstellungen. Fehler vor dem ersten Pixel lassen das
/// Verzeichnis unberührt; gelungene Läufe sind byte-treu
/// wiederholbar.
pub fn frames(doc: &SeqDoc, cfg: &BakeCfg, aus: &Path) -> Result<Value, String> {
    // Der Kernel verteidigt seine Kappen selbst — egal, welcher Weg
    // ihn ruft (Tür oder CLI).
    if cfg.breite > MAX_KANTE || cfg.hoehe > MAX_KANTE {
        return Err(format!(
            "Bildkante ueber der Kappe {MAX_KANTE} (breite/hoehe)"
        ));
    }
    if cfg.fps > MAX_FPS {
        return Err(format!("fps ueber der Kappe {MAX_FPS}"));
    }
    if cfg.passes > MAX_PASSES || cfg.passes == 0 {
        return Err(format!("passes ausserhalb 1..{MAX_PASSES}"));
    }
    let kam = doc
        .tracks
        .iter()
        .find(|t| t.kind == TrackKind::Camera)
        .ok_or("Frame-Backen braucht eine camera-Spur — ohne Fahrt kein Bild")?;
    let laenge = dauer(doc);
    if laenge <= 0.0 {
        return Err("Frame-Backen braucht Keys — die Folge ist leer".to_string());
    }
    let anzahl = (laenge * cfg.fps as f64).floor() as u32 + 1;
    if anzahl > MAX_FRAMES {
        return Err(format!(
            "{anzahl} Frames uebersteigen die Kappe {MAX_FRAMES} (Folge kuerzen oder 'fps' senken)"
        ));
    }
    std::fs::create_dir_all(aus).map_err(|e| format!("Ordner {aus:?}: {e}"))?;
    let (sdf, albedo) = halle();
    let sc = PtScene {
        sdf: &sdf,
        albedo: &albedo,
        cfg: tracer_cfg(),
    };
    let mut dateien = Vec::with_capacity(anzahl as usize);
    for i in 0..anzahl {
        let t = i as f64 / cfg.fps as f64;
        let wert = doc.sample(&kam.name, t)?;
        let pos = arr3(&wert, "position").ok_or("camera-Key ohne 'position' [x,y,z]")?;
        let zahl = |f: &str| -> Result<f64, String> {
            wert.get(f)
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .ok_or_else(|| format!("camera-Key ohne '{f}'"))
        };
        let cam = kamera(pos, zahl("yaw")?, zahl("pitch")?, cfg.hoehe);
        let linear = still_linear(&sc, &cam, cfg.breite, cfg.hoehe, cfg.passes, None);
        let rgba = encode(&linear, 1.0);
        let bild = image::RgbaImage::from_raw(cfg.breite, cfg.hoehe, rgba)
            .ok_or("RGBA-Puffer passt nicht zur Bildgroesse")?;
        let name = format!("frame_{i:05}.png");
        bild.save(aus.join(&name))
            .map_err(|e| format!("Frame {name}: {e}"))?;
        dateien.push(name);
    }
    let ohne_bild: Vec<&str> = doc
        .tracks
        .iter()
        .filter(|t| t.kind != TrackKind::Camera)
        .map(|t| t.name.as_str())
        .collect();
    // Das Manifest ist ortsneutral — es soll auf jeder Maschine die
    // selben Bytes haben. Der Zielordner lebt nur im Bericht.
    let manifest = json!({
        "frames": anzahl,
        "fps": cfg.fps,
        "breite": cfg.breite,
        "hoehe": cfg.hoehe,
        "passes": cfg.passes,
        "dauer": laenge,
        "kamera_spur": kam.name,
        "ohne_bild": ohne_bild,
        "dateien": dateien,
    });
    std::fs::write(
        aus.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| format!("Manifest: {e}"))?;
    let mut bericht = manifest;
    if let Some(obj) = bericht.as_object_mut() {
        obj.insert("ordner".to_string(), json!(aus.display().to_string()));
    }
    Ok(bericht)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EditorContext, SeqDoc};
    use serde_json::json;
    use std::sync::Arc;

    fn fahrt() -> SeqDoc {
        SeqDoc::from_text(
            "spur blick camera\n\
             key blick 0.0 pos 0 2 6 yaw 0.0 pitch -0.05\n\
             key blick 1.0 pos 1 2 6 yaw 0.1 pitch -0.05\n\
             spur aktion signal\n\
             key aktion 0.5 sende gruss\n",
        )
        .unwrap()
    }

    fn ofen(name: &str) -> std::path::PathBuf {
        let ordner = std::env::temp_dir().join(format!("re-bake-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        ordner
    }

    fn win() -> BakeCfg {
        BakeCfg {
            fps: 2,
            breite: 16,
            hoehe: 12,
            passes: 1,
        }
    }

    fn backen_und_pruefen(name: &str) -> std::path::PathBuf {
        let ziel = ofen(name);
        let bericht = frames(&fahrt(), &win(), &ziel).unwrap();
        assert_eq!(bericht["frames"], json!(3), "0.0 bis 1.0 bei 2 fps");
        assert_eq!(bericht["kamera_spur"], json!("blick"));
        assert_eq!(
            bericht["ohne_bild"],
            json!(["aktion"]),
            "Signalspur ohne Bild"
        );
        assert!(ziel.join("frame_00000.png").exists());
        assert!(ziel.join("frame_00002.png").exists());
        assert!(ziel.join("manifest.json").exists());
        assert!(!ziel.join("frame_00003.png").exists());
        ziel
    }

    #[test]
    fn backen_schreibt_frames_und_manifest() {
        let ziel = backen_und_pruefen("grund");
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(ziel.join("manifest.json")).unwrap())
                .unwrap();
        assert_eq!(manifest["dateien"].as_array().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(ziel);
    }

    #[test]
    fn zweiter_back_ist_zeichen_fuer_zeichen_gleich() {
        let a = backen_und_pruefen("det-a");
        let b = backen_und_pruefen("det-b");
        for i in 0..3 {
            let name = format!("frame_{i:05}.png");
            assert_eq!(
                std::fs::read(a.join(&name)).unwrap(),
                std::fs::read(b.join(&name)).unwrap(),
                "{name} muss über die Läufe zeichengleich sein"
            );
        }
        assert_eq!(
            std::fs::read(a.join("manifest.json")).unwrap(),
            std::fs::read(b.join("manifest.json")).unwrap()
        );
        let _ = std::fs::remove_dir_all(a);
        let _ = std::fs::remove_dir_all(b);
    }

    #[test]
    fn ohne_camera_spur_bleibt_kein_halbes_verzeichnis() {
        let ziel = ofen("ohne-kamera");
        let doc = SeqDoc::from_text("spur aktion signal\nkey aktion 0.5 sende gruss\n").unwrap();
        let fehler = frames(&doc, &win(), &ziel).unwrap_err();
        assert!(fehler.contains("camera-Spur"), "{fehler}");
        assert!(!ziel.exists(), "kein halbes Back-Verzeichnis");
    }

    #[test]
    fn leere_folge_wird_ehrlich_abgewehrt() {
        let ziel = ofen("leer");
        let fehler = frames(&SeqDoc::default(), &win(), &ziel).unwrap_err();
        assert!(fehler.contains("camera-Spur"), "{fehler}");
    }

    #[test]
    fn kappen_wehren_vor_dem_ersten_pixel() {
        // Tuerweg: zu hoher fps.
        let fehler = BakeCfg::aus_args(&json!({ "fps": 999 })).unwrap_err();
        assert!(fehler.contains("Kappe"), "{fehler}");
        // Kernelweg (CLI darf nicht schluepfen): zu breite Kante.
        let ziel = ofen("kappe");
        let breit = BakeCfg {
            breite: MAX_KANTE + 1,
            ..win()
        };
        assert!(frames(&fahrt(), &breit, &ziel).is_err());
        assert!(!ziel.exists());
        // Zu viele Bilder: Folge 100 s bei 30 fps.
        let lang = SeqDoc::from_text(
            "spur blick camera\nkey blick 0.0 pos 0 2 6\nkey blick 100.0 pos 1 2 6\n",
        )
        .unwrap();
        let fehler = frames(&lang, &BakeCfg { fps: 30, ..win() }, &ziel).unwrap_err();
        assert!(fehler.contains("Kappe"), "{fehler}");
        assert!(!ziel.exists());
    }

    #[test]
    fn tuer_backt_dieselben_frames_wie_der_kernel() {
        let ordner = std::env::temp_dir().join(format!("re-bake-tuer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        let ctx = EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            Arc::new(crate::workspace::Workspace::new(&ordner)),
        );
        ctx.call("seq.from_text", json!({ "text": "spur blick camera\nkey blick 0.0 pos 0 2 6 yaw 0.0 pitch -0.05\nkey blick 1.0 pos 1 2 6 yaw 0.1 pitch -0.05\nspur aktion signal\nkey aktion 0.5 sende gruss\n" }))
            .unwrap();
        let report = ctx
            .call(
                "seq.bake",
                json!({ "aus": "baken/test", "fps": 2, "breite": 16, "hoehe": 12, "passes": 1 }),
            )
            .unwrap();
        assert_eq!(report["frames"], json!(3));
        assert_eq!(report["ohne_bild"], json!(["aktion"]));
        // Paritaet: dieselbe Dokument, derselbe Kernel — identische Bytes.
        let kernel = ofen("parity");
        frames(&fahrt(), &win(), &kernel).unwrap();
        for i in 0..3 {
            let name = format!("frame_{i:05}.png");
            assert_eq!(
                std::fs::read(kernel.join(&name)).unwrap(),
                std::fs::read(ordner.join("baken/test").join(&name)).unwrap(),
                "{name}: Tuer und Kernel müssen dasselbe Bild liefern"
            );
        }
        let _ = std::fs::remove_dir_all(ordner);
        let _ = std::fs::remove_dir_all(kernel);
    }
}
