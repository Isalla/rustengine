//! M28 Kiste 6: der Film. Dieselbe Tour, die der Regiebaukasten
//! schreibt, wird über das `re-offline`-Binär Bild für Bild gebacken
//! und zu einem Streifen geschnitten — deterministisch: zwei Läufe
//! auf derselben Maschine legen bytegleiche Bilder, ein bytegleiches
//! Manifest und einen bytegleichen `film.avi` ins Verzeichnis.

use std::path::{Path, PathBuf};
use std::process::Command;

fn ofen(name: &str) -> PathBuf {
    let ordner =
        std::env::temp_dir().join(format!("re-offline-film-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&ordner);
    std::fs::create_dir_all(&ordner).unwrap();
    ordner
}

/// Die Tour als Dokument: eine Kamera über der Halle, eine bildlose
/// Signalspur daneben — derselbe Text, den `seq.from_text` kennt.
fn tour_dok() -> String {
    let doc = re_editor::SeqDoc::from_text(
        "spur blick camera\n\
         key blick 0.0 pos 0 2 6 yaw 0.0 pitch -0.05\n\
         key blick 0.5 pos -1 2 5 yaw 0.3 pitch -0.08\n\
         key blick 1.0 pos 1 2 6 yaw 0.1 pitch -0.05\n\
         spur aktion signal\n\
         key aktion 0.5 sende gruss\n",
    )
    .unwrap();
    serde_json::to_string_pretty(&doc).unwrap()
}

fn backen(dok: &Path, aus: &Path) {
    let bin = env!("CARGO_BIN_EXE_re-offline");
    let ausgabe = Command::new(bin)
        .args([
            "frames",
            aus.to_str().unwrap(),
            "--dok",
            dok.to_str().unwrap(),
            "--fps",
            "2",
            "--breite",
            "16",
            "--hoehe",
            "12",
            "--passes",
            "1",
            "--video",
        ])
        .output()
        .expect("re-offline laesst sich starten");
    assert!(
        ausgabe.status.success(),
        "re-offline scheitert: {}",
        String::from_utf8_lossy(&ausgabe.stderr)
    );
}

#[test]
fn re_offline_backt_die_tour_und_schneidet_bittreu_zum_film() {
    let ordner = ofen("tour");
    let dok = ordner.join("tour.seq.json");
    std::fs::write(&dok, tour_dok()).unwrap();
    let a = ordner.join("lauf-a");
    let b = ordner.join("lauf-b");
    backen(&dok, &a);
    backen(&dok, &b);

    // 0.0 bis 1.0 bei 2 fps: drei Bilder, Manifest, Streifen.
    for i in 0..3 {
        let name = format!("frame_{i:05}.png");
        assert!(a.join(&name).exists(), "{name} fehlt im Auswurf");
        assert_eq!(
            std::fs::read(a.join(&name)).unwrap(),
            std::fs::read(b.join(&name)).unwrap(),
            "{name}: zwei Läufe, nicht bytegleich"
        );
    }
    assert_eq!(
        std::fs::read(a.join("manifest.json")).unwrap(),
        std::fs::read(b.join("manifest.json")).unwrap(),
        "das Manifest zeichengleich"
    );
    let streifen_a = std::fs::read(a.join("film.avi")).unwrap();
    let streifen_b = std::fs::read(b.join("film.avi")).unwrap();
    assert_eq!(
        streifen_a, streifen_b,
        "zwei Schnitte, nicht bytegleiche Streifen"
    );
    assert_eq!(&streifen_a[0..4], b"RIFF");
    assert_eq!(&streifen_a[8..12], b"AVI ");
    // Der Bericht nennt den Streifen im Manifest — und die alte Bahn
    // ohne Auftrag bleibt unberührt: ohne --video kein film.avi.
    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(a.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["video"], serde_json::json!("film.avi"));
    let ohne = ordner.join("lauf-ohne");
    let bin = env!("CARGO_BIN_EXE_re-offline");
    let ausgabe = Command::new(bin)
        .args([
            "frames",
            ohne.to_str().unwrap(),
            "--dok",
            dok.to_str().unwrap(),
            "--fps",
            "2",
            "--breite",
            "16",
            "--hoehe",
            "12",
            "--passes",
            "1",
        ])
        .output()
        .expect("re-offline laesst sich starten");
    assert!(ausgabe.status.success());
    assert!(
        !ohne.join("film.avi").exists(),
        "ohne Auftrag kein Streifen"
    );
    let _ = std::fs::remove_dir_all(&ordner);
}
