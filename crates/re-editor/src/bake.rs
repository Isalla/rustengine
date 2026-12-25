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
//!
//! M20, Kiste 2, macht den Ofen zur Farm: [`frames_mit`] verteilt die
//! Bilder über Leihefäden von `re-tasks` (Abnehmer-Pfad). Die
//! Aufteilung geht über die Bilder, nie über Pixel — jedes Bild
//! rechnet denselben Tracer-Trott, der Join folgt der Bildordnung,
//! Fehler würfeln nach ihr. Bytegleich zum sequentiellen Kernel
//! (Tore: `farm_backt_bytegleich_wie_der_kernel`,
//! `farm_wehrt_fehler_in_bildordnung`; die Tür `seq.bake` backt von
//! Haus aus auf der Farm und muss dem Kernel zeichengleich bleiben).

use std::path::Path;

use glam::Vec3;
use image::ImageEncoder;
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

/// Obergrenze der Farm-Kerne — die Tür kappt, bevor Fäden ins Kraut
/// schießen.
pub const MAX_KERN: usize = 64;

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

/// Ein Backauftrag über die Kernzahl der Maschine? Die Tür liest
/// `kerne` (1 bis [`MAX_KERN`]); ohne Angabe zählt die Maschine,
/// gekappt auf die Obergrenze.
pub fn farm_kerne(args: &Value) -> Result<usize, String> {
    let maschine = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, MAX_KERN);
    match args.get("kerne") {
        None | Some(Value::Null) => Ok(maschine),
        Some(v) => {
            let z = v
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 1.0)
                .ok_or("'kerne' muss eine Zahl >= 1 sein")?
                .min(MAX_KERN as f64) as usize;
            Ok(z.max(1))
        }
    }
}

/// Ein Bild backen: Kamera ablesen, Tracer laufen lassen, PNG-Bytes
/// liefern. Der Trott pro Bild ist unteilbar — die Farm teilt nur
/// zwischen Bildern, nie in einem Bild.
fn backe_bild(
    doc: &SeqDoc,
    kam: &str,
    cfg: &BakeCfg,
    sc: &PtScene<'_>,
    i: u32,
) -> Result<(Vec<u8>, Vec<u8>), String> {
    let t = i as f64 / cfg.fps as f64;
    let wert = doc.sample(kam, t)?;
    let pos = arr3(&wert, "position").ok_or("camera-Key ohne 'position' [x,y,z]")?;
    let zahl = |f: &str| -> Result<f64, String> {
        wert.get(f)
            .and_then(|v| v.as_f64())
            .filter(|v| v.is_finite())
            .ok_or_else(|| format!("camera-Key ohne '{f}'"))
    };
    let cam = kamera(pos, zahl("yaw")?, zahl("pitch")?, cfg.hoehe);
    let linear = still_linear(sc, &cam, cfg.breite, cfg.hoehe, cfg.passes, None);
    let rgba = encode(&linear, 1.0);
    let mut puffer = std::io::Cursor::new(Vec::new());
    image::codecs::png::PngEncoder::new(&mut puffer)
        .write_image(
            &rgba,
            cfg.breite,
            cfg.hoehe,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("PNG-Kodierung Bild {i}: {e}"))?;
    Ok((puffer.into_inner(), rgba))
}

/// Der Kernel: die Folge Bild für Bild in `aus` backen —
/// `frame_00000.png` aufwärts, dazu ein `manifest.json` mit allen
/// Einstellungen. Fehler vor dem ersten Pixel lassen das
/// Verzeichnis unberührt; gelungene Läufe sind byte-treu
/// wiederholbar.
pub fn frames(doc: &SeqDoc, cfg: &BakeCfg, aus: &Path) -> Result<Value, String> {
    frames_mit(doc, cfg, aus, None)
}

/// Der Streifenschneider (M28 Kiste 6): rohe RGBA-Bilder werden zu
/// einem unkomprimierten AVI (RIFF, RGB24-`00db`-Brocken, bottom-up,
/// Zeilen auf 4 Byte gehobelt) gefasst — reine Byte-Arithmetik ohne
/// Fremdcode, darum auf jeder Maschine bitgleich. Der Schnitt ist
/// Content-addressable: derselbe Satz Bilder, derselbe Byte-Strom.
pub fn schneiden(bilder: &[Vec<u8>], cfg: &BakeCfg) -> Vec<u8> {
    debug_assert!(bilder
        .iter()
        .all(|b| b.len() == (cfg.breite * cfg.hoehe * 4) as usize));
    let zeile = (cfg.breite * 3).div_ceil(4) * 4; // BMP-Zeile, auf 4 gehobelt
    let groesse = (zeile * cfg.hoehe) as usize;
    let fps = cfg.fps.max(1);
    // movi-Daten und das idx1-Verzeichnis wachsen zusammen.
    let mut movi: Vec<u8> = Vec::with_capacity(groesse * bilder.len() + 8 * bilder.len());
    let mut index: Vec<u8> = Vec::with_capacity(16 * bilder.len());
    let mut abstand = 0u32;
    for bild in bilder {
        movi.extend_from_slice(b"00db");
        movi.extend_from_slice(&(groesse as u32).to_le_bytes());
        for y in (0..cfg.hoehe as usize).rev() {
            for x in 0..cfg.breite as usize {
                let p = (y * cfg.breite as usize + x) * 4;
                movi.extend_from_slice(&[bild[p + 2], bild[p + 1], bild[p]]);
            }
            movi.resize(movi.len() + (zeile - cfg.breite * 3) as usize, 0);
        }
        index.extend_from_slice(b"00db");
        index.extend_from_slice(&0x10u32.to_le_bytes()); // AVI_INDEX_OF_CHUNK
        index.extend_from_slice(&abstand.to_le_bytes());
        index.extend_from_slice(&(groesse as u32).to_le_bytes());
        abstand += (8 + groesse) as u32;
        if groesse % 2 == 1 {
            movi.push(0);
            abstand += 1;
        }
    }
    let n = bilder.len() as u32;
    // Kleiner Helfer: ein Brockel mit Kopf aus Namen und Leib.
    fn broeckel(namen: &[u8; 4], leib: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(8 + leib.len());
        v.extend_from_slice(namen);
        v.extend_from_slice(&(leib.len() as u32).to_le_bytes());
        v.extend_from_slice(leib);
        v
    }
    fn liste(namen: &[u8; 4], inhalt: &[&[u8]]) -> Vec<u8> {
        let laenge = 4 + inhalt.iter().map(|s| s.len()).sum::<usize>();
        let mut v = Vec::with_capacity(8 + laenge);
        v.extend_from_slice(b"LIST");
        v.extend_from_slice(&(laenge as u32).to_le_bytes());
        v.extend_from_slice(namen);
        for stueck in inhalt {
            v.extend_from_slice(stueck);
        }
        v
    }
    let mut datei: Vec<u8> = Vec::with_capacity(movi.len() + 512);
    datei.extend_from_slice(b"RIFF");
    datei.extend_from_slice(&[0; 4]); // spaeter: die Gesamtlaenge
    datei.extend_from_slice(b"AVI ");
    // hdrl: avih (14 Zahlen) + strl (strh mit 15 Feldern, strf-Bitmapkopf)
    let mut leib: Vec<u8> = Vec::new();
    for w in [
        1_000_000 / fps,                 // Mikrosekunden je Frame
        (groesse * fps as usize) as u32, // groesste Datenlast je Sekunde
        0u32,                            // Polster-Koernung
        0x10,                            // hat ein Verzeichnis
        n,
        0u32,           // Anfangsframes
        1,              // Stroeme
        groesse as u32, // empfohlene Puffergroesse
        cfg.breite,
        cfg.hoehe,
        0u32, // vier reservierte Worte
        0,
        0,
        0,
    ] {
        leib.extend_from_slice(&w.to_le_bytes());
    }
    let avih = broeckel(b"avih", &leib);
    let mut feld: Vec<u8> = Vec::new();
    feld.extend_from_slice(b"vids"); // Stroemart: Video
    feld.extend_from_slice(b"DIB "); // Handler: unkomprimiert
    feld.extend_from_slice(&0u32.to_le_bytes()); // Zeichen
    feld.extend_from_slice(&0u16.to_le_bytes()); // Vorrang
    feld.extend_from_slice(&0u16.to_le_bytes()); // Anfangsframes
    feld.extend_from_slice(&1i32.to_le_bytes()); // lScale
    feld.extend_from_slice(&(fps as i32).to_le_bytes()); // lRate
    feld.extend_from_slice(&0i32.to_le_bytes()); // lStart
    feld.extend_from_slice(&(n as i32).to_le_bytes()); // lLength
    feld.extend_from_slice(&(groesse as u32).to_le_bytes()); // Puffer
    feld.extend_from_slice(&u32::MAX.to_le_bytes()); // Qualitaet: automatisch
    feld.extend_from_slice(&0u32.to_le_bytes()); // sampleSize
    for kante in [0i32, 0, cfg.breite as i32, cfg.hoehe as i32] {
        feld.extend_from_slice(&kante.to_le_bytes()); // rcFrame
    }
    let strh = broeckel(b"strh", &feld);
    let mut kopf: Vec<u8> = Vec::new();
    kopf.extend_from_slice(&40u32.to_le_bytes()); // Bitmapkopf-Groesse
    kopf.extend_from_slice(&(cfg.breite as i32).to_le_bytes());
    kopf.extend_from_slice(&(cfg.hoehe as i32).to_le_bytes()); // positiv: bottom-up
    kopf.extend_from_slice(&1u16.to_le_bytes()); // Ebenen
    kopf.extend_from_slice(&24u16.to_le_bytes()); // Bits je Pixel
    kopf.extend_from_slice(&0u32.to_le_bytes()); // unkomprimiert
    kopf.extend_from_slice(&(groesse as u32).to_le_bytes()); // Bildgroesse
    for null in [0u32; 4] {
        kopf.extend_from_slice(&null.to_le_bytes()); // Meter-Pixel, Farbzaehlung
    }
    let strf = broeckel(b"strf", &kopf);
    let strl = liste(b"strl", &[&strh, &strf]);
    let hdrl = liste(b"hdrl", &[&avih, &strl]);
    let movi_list = liste(b"movi", &[&movi]);
    let idx = broeckel(b"idx1", &index);
    datei.extend_from_slice(&hdrl);
    datei.extend_from_slice(&movi_list);
    datei.extend_from_slice(&idx);
    let laenge = (datei.len() - 8) as u32;
    datei[4..8].copy_from_slice(&laenge.to_le_bytes());
    datei
}

/// Wie [`frames`], aber mit Backfarm (M20): `kerne = Some(k)` wirft
/// die Bilder als Brocken in den `re-tasks`-Pool — der Join folgt der
/// Bildordnung, schreibt in ihr und würfelt Fehler nach ihr. Jedes
/// Bild rechnet denselben Tracer-Trott wie im Sequenzlauf, die
/// Aufteilung geht über die Zeit, nie über Pixel: die Ausbeute ist
/// bytegleich zu [`frames`]. `kerne = None` ist der sequentielle
/// Referenzpfad selbst.
pub fn frames_mit(
    doc: &SeqDoc,
    cfg: &BakeCfg,
    aus: &Path,
    kerne: Option<usize>,
) -> Result<Value, String> {
    frames_und_streifen(doc, cfg, aus, kerne, None)
}

/// Wie [`frames_mit`], schneidet aber mit `film = Some(Name)` außer
/// den Einzelbildern einen Streifen (M28 Kiste 6): [`schneiden`]
/// fasst dieselben Rohbilder zu einem unkomprimierten AVI unter
/// `aus/Name`; Manifest und Bericht melden ihn unter `video`.
pub fn frames_und_streifen(
    doc: &SeqDoc,
    cfg: &BakeCfg,
    aus: &Path,
    kerne: Option<usize>,
    film: Option<&str>,
) -> Result<Value, String> {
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
        ior: &[],
        cfg: tracer_cfg(),
    };
    let kam_name = kam.name.as_str();
    // Brocken = Bilder. Sequenziell: rechnen bis zum ersten Fehler,
    // wie jeher. Farm: alle Bilder über den Pool, der Join hält die
    // Ordnung — das Ergebnisfach kennt keine Ankunftszeit.
    /// Ein gebackenes Bild: (PNG-Bytes, rohe RGBA-Zeilen).
    type Bild = (Vec<u8>, Vec<u8>);
    let bilder: Vec<Result<Bild, String>> = match kerne {
        None => {
            let mut v = Vec::with_capacity(anzahl as usize);
            for i in 0..anzahl {
                let bild = backe_bild(doc, kam_name, cfg, &sc, i);
                let krank = bild.is_err();
                v.push(bild);
                if krank {
                    break;
                }
            }
            v
        }
        Some(k) => {
            let zeiger: Vec<u32> = (0..anzahl).collect();
            re_tasks::Pool::with_threads(k)
                .map_scoped(zeiger, |i| backe_bild(doc, kam_name, cfg, &sc, i))
        }
    };
    // Join in Bildordnung: schreiben, bis ein Bild fehlt — dasselbe
    // Bild, derselbe Fehler wie im Sequenzlauf. Die Rohbilder bleiben
    // für den Streifenschnitt gemerkt (M28 Kiste 6).
    let mut dateien = Vec::with_capacity(anzahl as usize);
    let mut streif: Vec<Vec<u8>> = Vec::with_capacity(anzahl as usize);
    for (i, bild) in bilder.into_iter().enumerate() {
        let (bytes, roh) = bild?;
        let name = format!("frame_{i:05}.png");
        std::fs::write(aus.join(&name), bytes).map_err(|e| format!("Frame {name}: {e}"))?;
        streif.push(roh);
        dateien.push(name);
    }
    if let Some(name) = film {
        if name.trim().is_empty() || name.contains('/') || name.contains('\\') {
            return Err(format!("Streifen-Name '{name}' ist kein reiner Dateiname"));
        }
        let band = schneiden(&streif, cfg);
        std::fs::write(aus.join(name), band).map_err(|e| format!("Streifen {name}: {e}"))?;
        dateien.push(name.to_string());
    }
    let ohne_bild: Vec<&str> = doc
        .tracks
        .iter()
        .filter(|t| t.kind != TrackKind::Camera)
        .map(|t| t.name.as_str())
        .collect();
    // Das Manifest ist ortsneutral — es soll auf jeder Maschine die
    // selben Bytes haben. Der Zielordner lebt nur im Bericht.
    let mut manifest = json!({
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
    if let Some(name) = film {
        if let Some(obj) = manifest.as_object_mut() {
            obj.insert("video".to_string(), json!(name));
        }
    }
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

    /// Paritäts-Tor des Abnehmer-Wegs (M20): dieselbe Folge auf der
    /// Farm — Ein- und Vielkern — liefert bytegleich dieselben Bilder
    /// und dasselbe Manifest wie der sequentielle Kernel.
    #[test]
    fn farm_backt_bytegleich_wie_der_kernel() {
        let einzeln = ofen("farm-ref");
        frames(&fahrt(), &win(), &einzeln).unwrap();
        for kerne in [1usize, 4] {
            let farm = ofen(&format!("farm-{kerne}"));
            let bericht = frames_mit(&fahrt(), &win(), &farm, Some(kerne)).unwrap();
            assert_eq!(bericht["frames"], json!(3));
            for name in [
                "frame_00000.png",
                "frame_00001.png",
                "frame_00002.png",
                "manifest.json",
            ] {
                assert_eq!(
                    std::fs::read(einzeln.join(name)).unwrap(),
                    std::fs::read(farm.join(name)).unwrap(),
                    "{name} wich auf der Farm mit {kerne} Kern(en) ab"
                );
            }
            let _ = std::fs::remove_dir_all(farm);
        }
        let _ = std::fs::remove_dir_all(einzeln);
    }

    /// Fehlerordnung auf der Farm: krankt ein mittleres Bild, meldet
    /// der Join denselben Fehler wie der Sequenzlauf — und es liegen
    /// dieselben fertigen Bilder im Ordner, kein späteres vorgreift.
    #[test]
    fn farm_wehrt_fehler_in_bildordnung() {
        let krank = || SeqDoc {
            tracks: vec![crate::seq::Track {
                name: "blick".into(),
                kind: TrackKind::Camera,
                entity: None,
                weicher: false,
                keys: vec![
                    crate::seq::Key {
                        t: 0.0,
                        wert: json!({ "position": [0.0, 2.0, 6.0], "yaw": 0.0, "pitch": -0.05 }),
                    },
                    crate::seq::Key {
                        t: 0.5,
                        // unvollständige Position — Bild 1 mischt sich nicht
                        wert: json!({ "position": [1.0, 2.0], "yaw": 0.05, "pitch": -0.05 }),
                    },
                    crate::seq::Key {
                        t: 1.0,
                        wert: json!({ "position": [1.0, 2.0, 6.0], "yaw": 0.1, "pitch": -0.05 }),
                    },
                ],
            }],
        };
        let einzeln = ofen("fehler-seq");
        let farm = ofen("fehler-farm");
        let meldung_seq = frames_mit(&krank(), &win(), &einzeln, None).unwrap_err();
        let meldung_farm = frames_mit(&krank(), &win(), &farm, Some(4)).unwrap_err();
        assert_eq!(meldung_farm, meldung_seq, "die Farm meldete anders");
        let dateien = |ordner: &Path| -> Vec<String> {
            let mut v = std::fs::read_dir(ordner)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_str().unwrap().to_owned())
                .collect::<Vec<_>>();
            v.sort();
            v
        };
        assert_eq!(
            dateien(&farm),
            dateien(&einzeln),
            "teilweise Backordner divergieren"
        );
        assert!(dateien(&einzeln).contains(&"frame_00000.png".to_string()));
        assert!(!dateien(&einzeln).contains(&"frame_00001.png".to_string()));
        let _ = std::fs::remove_dir_all(einzeln);
        let _ = std::fs::remove_dir_all(farm);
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

    // ── M28 Kiste 6: der Streifenschnitt ──────────────────────────────

    fn ofen_film(name: &str) -> std::path::PathBuf {
        let ordner = std::env::temp_dir().join(format!("re-film-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        ordner
    }

    fn backe_film(name: &str) -> std::path::PathBuf {
        let ziel = ofen_film(name);
        let bericht = frames_und_streifen(&fahrt(), &win(), &ziel, None, Some("film.avi")).unwrap();
        assert_eq!(bericht["video"], json!("film.avi"), "{bericht}");
        assert!(bericht["dateien"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d == "film.avi"));
        ziel
    }

    fn u32_les(band: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(band[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn der_streifen_traegt_alle_bilder_und_den_kopf() {
        let ziel = backe_film("kopf");
        let band = std::fs::read(ziel.join("film.avi")).unwrap();
        assert_eq!(&band[0..4], b"RIFF");
        assert_eq!(&band[8..12], b"AVI ");
        assert_eq!(
            u32_les(&band, 4) as usize + 8,
            band.len(),
            "die RIFF-Laenge deckt die ganze Datei"
        );
        // Der Kern-Kopf: ein Strom, 3 Frames, 16 x 12.
        let avih = band
            .windows(4)
            .position(|f| f == b"avih")
            .expect("avih-Kopf");
        assert_eq!(u32_les(&band, avih + 4), 56, "avih ist 14 Zahlen");
        assert_eq!(u32_les(&band, avih + 8 + 16), 3, "drei Frames");
        assert_eq!(u32_les(&band, avih + 8 + 24), 1, "ein Strom");
        assert_eq!(u32_les(&band, avih + 8 + 32), 16, "Breite");
        assert_eq!(u32_les(&band, avih + 8 + 36), 12, "Hoehe");
        // Der Bitmap-Kopf verspricht unkomprimiertes RGB mit 24 Bit.
        let strf = band
            .windows(4)
            .position(|f| f == b"strf")
            .expect("strf-Kopf");
        assert_eq!(u32_les(&band, strf + 4), 40, "BITMAPINFOHEADER");
        assert_eq!(u32_les(&band, strf + 8 + 16), 0, "keine Kompression");
        let bits = u16::from_le_bytes(band[strf + 8 + 14..strf + 8 + 16].try_into().unwrap());
        assert_eq!(bits, 24, "24 Bit");
        // Drei Bilder a (16*3 auf 4 gehobelt) * 12 = 576 Byte im Band;
        // drei Brocken im movi, drei Vermerke im idx1.
        let groesse = (48 * 12) as usize;
        assert_eq!(
            u32_les(&band, strf + 8 + 20) as usize,
            groesse,
            "Bildgroesse"
        );
        let idx = band
            .windows(4)
            .rposition(|f| f == b"idx1")
            .expect("Verzeichnis");
        let brocken = band
            .windows(4)
            .enumerate()
            .filter(|(_, f)| *f == b"00db")
            .map(|(p, _)| p)
            .collect::<Vec<_>>();
        assert_eq!(brocken.len(), 6, "drei Bild-Brocken, drei Vermerke");
        assert!(
            brocken[..3].iter().all(|p| *p < idx),
            "die Bilder wohnen im movi"
        );
        let _ = std::fs::remove_dir_all(ziel);
    }

    #[test]
    fn der_streifen_ist_bittreu_wiederholt_und_traegt_dieselben_pixel() {
        let a = backe_film("treu-a");
        let b = backe_film("treu-b");
        let band_a = std::fs::read(a.join("film.avi")).unwrap();
        let band_b = std::fs::read(b.join("film.avi")).unwrap();
        assert_eq!(band_a, band_b, "zwei Schnitte, bitgleich derselbe Streifen");
        assert_eq!(
            std::fs::read(a.join("manifest.json")).unwrap(),
            std::fs::read(b.join("manifest.json")).unwrap(),
            "auch das Manifest bleibt zeichengleich"
        );
        // Die Rohbilder des Streifens muessen dieselben Pixel tragen
        // wie die PNG-Frames daneben: Brocken vor dem Verzeichnis.
        let idx = band_a
            .windows(4)
            .rposition(|f| f == b"idx1")
            .expect("Verzeichnis");
        let brocken = band_a
            .windows(4)
            .enumerate()
            .filter(|(_, f)| *f == b"00db")
            .map(|(p, _)| p)
            .take_while(|p| *p < idx)
            .collect::<Vec<_>>();
        assert_eq!(brocken.len(), 3, "drei Bilder im movi-Verzeichnis");
        let groesse = (48 * 12) as usize;
        for (i, p) in brocken.iter().enumerate() {
            let roh = decode_png(&a.join(format!("frame_{i:05}.png")));
            let dib = &band_a[p + 8..p + 8 + groesse];
            for y in 0..12usize {
                for x in 0..16usize {
                    // BMP-Kanon: bottom-up, BGR, Zeile auf 4 Byte gehobelt.
                    let q = ((11 - y) * 16 + x) * 4;
                    let d = y * 48 + x * 3;
                    assert_eq!(
                        [dib[d + 2], dib[d + 1], dib[d]],
                        [roh[q], roh[q + 1], roh[q + 2]],
                        "Bild {i} Pixel ({x},{y})"
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(a);
        let _ = std::fs::remove_dir_all(b);
    }

    fn decode_png(pfad: &std::path::Path) -> Vec<u8> {
        image::open(pfad).unwrap().to_rgba8().into_raw()
    }

    #[test]
    fn tuer_schneidet_denselben_streifen_wie_der_kernel() {
        // Paritaet bis in den Streifen: die Tuer (die auf der Farm
        // backt) liefert bitgleich dasselbe AVI wie der Kernel.
        let ordner = std::env::temp_dir().join(format!("re-film-tuer-{}", std::process::id()));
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
                json!({
                    "aus": "baken/film", "fps": 2, "breite": 16, "hoehe": 12,
                    "passes": 1, "film": true
                }),
            )
            .unwrap();
        assert_eq!(report["video"], json!("film.avi"), "{report}");
        // Ein Pfad im Namen ist der Tuer recht — der Kernel wehrt ab.
        assert!(ctx
            .call(
                "seq.bake",
                json!({ "aus": "baken/film2", "fps": 2, "breite": 16, "hoehe": 12,
                        "passes": 1, "film": "klappe/film.avi" }),
            )
            .unwrap_err()
            .contains("Dateiname"));
        let kernel = ofen_film("tuer-par");
        frames_und_streifen(&fahrt(), &win(), &kernel, None, Some("film.avi")).unwrap();
        assert_eq!(
            std::fs::read(kernel.join("film.avi")).unwrap(),
            std::fs::read(ordner.join("baken/film").join("film.avi")).unwrap(),
            "Tuer und Kernel schneiden denselben Streifen"
        );
        let _ = std::fs::remove_dir_all(ordner);
        let _ = std::fs::remove_dir_all(kernel);
    }

    #[test]
    fn ohne_film_auftrag_bleibt_der_schnitt_aus() {
        // Ohne Auftrag bleibt der Schnitt aus: derselbe Kernel-Lauf wie
        // jeher, kein film.avi, kein video-Feld — die alten Tore ruhen.
        let ziel = ofen_film("ohne");
        let bericht = frames(&fahrt(), &win(), &ziel).unwrap();
        assert!(bericht.get("video").is_none(), "{bericht}");
        assert!(!ziel.join("film.avi").exists());
        let manifest: Value =
            serde_json::from_str(&std::fs::read_to_string(ziel.join("manifest.json")).unwrap())
                .unwrap();
        assert!(manifest.get("video").is_none());
        let _ = std::fs::remove_dir_all(ziel);
    }
}
