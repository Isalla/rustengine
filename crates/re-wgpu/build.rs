//! Bindet das Programm-Icon in Windows-Targets ein und naeht den
//! wandernden SDF-Kern in beide Shader.
//!
//! `media/icons/icon.res` enthaelt RT_ICON (PNG-codiert, Vista+) und die
//! RT_GROUP_ICON-Verzeichnisstruktur. link.exe und rust-lld (COFF) nehmen
//! .res-Dateien als direkte Linker-Inputs an, daher brauchen wir dafuer
//! kein zusaetztes Crate. GNU-Targets (wuerden windres benoetigen) und
//! Nicht-Windows-Plattformen ueberspringen den Schritt — das
//! Fenster-Icon zur Laufzeit liefert unabhaengig davon re-platform aus
//! dem eingebetteten `icon-128.rgba`.
//!
//! Der SDF-Teil (M6, Box 2): `sdf_common.wgsl` ist der einzige Ort der
//! Such- und Sammelmathematik. Er wird geteilt (Typen vor dem internen
//! Trenner, Code danach) an den Markerzeilen `//@sdf_types` und
//! `//@sdf_common` in `sdf.wgsl` (Parity-Kernel) und in
//! `deferred.wgsl` (Live-GI-Stufe der Deferred-Kette) eingesetzt; die
//! fertigen Texte landen als `*_stitched.wgsl` im OUT_DIR, den die
//! Treiber per `include_str!(concat!(env!("OUT_DIR"), ...))` einbinden.
//! Fehlt ein Marker, bricht der Build — ein stummer Wegfall des Kerns
//! waere ein Parity-Verlust, kein Detail.
//!
//! Die Mesh-DF-Naht (M6, Box 3) teilt ebenso die konservative Suche aus
//! `meshdf_common.wgsl` zwischen `meshdf.wgsl` (Parity-Pfad) und
//! `clipmap.wgsl` (Weltfeld-Komposition der Clipmap).

use std::path::Path;

/// Marker der SDF-Naht.
const SDF_SEAM: Seam = Seam {
    types: "//@sdf_types",
    body: "//@sdf_common",
    split: "//@sdf_body",
};
/// Marker der Mesh-DF-Naht (M6, Box 3: Clipmap wiederverwendet die
/// konservative Suche).
const MDF_SEAM: Seam = Seam {
    types: "//@mdf_types",
    body: "//@mdf_common",
    split: "//@mdf_body",
};

/// Markerzeilen eines geteilten Kerns: Typ- und Code-Naht im Wirt,
/// Trennzeile im gemeinsamen Kern.
struct Seam {
    types: &'static str,
    body: &'static str,
    split: &'static str,
}

/// Naht den geteilten Kern in `host` ein und schreibt das Ergebnis in
/// den OUT_DIR. Panikt bei fehlendem oder mehrfachem Marker, bei
/// fehlender Trennzeile oder bei Lesefehler.
fn stitch(manifest: &Path, out_dir: &Path, host: &str, stitched: &str, common: &str, seam: &Seam) {
    let src = std::fs::read_to_string(manifest.join(host))
        .unwrap_or_else(|e| panic!("{host} lesbar? {e}"));
    for marker in [seam.types, seam.body] {
        let n = src.matches(marker).count();
        assert_eq!(
            n, 1,
            "{host}: Marker {marker} steht {n}-mal, erwartet genau einmal"
        );
    }
    let parts: Vec<&str> = common.split(seam.split).collect();
    assert_eq!(
        parts.len(),
        2,
        "Kern: Trennzeile {} genau einmal erwartet",
        seam.split
    );
    let text = src
        .replace(seam.types, parts[0])
        .replace(seam.body, parts[1]);
    std::fs::write(out_dir.join(stitched), text)
        .unwrap_or_else(|e| panic!("OUT_DIR-Schreib({stitched}): {e}"));
    println!("cargo:rerun-if-changed={host}");
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    // ── SDF-Kern-Naht (M6, Box 2) ──
    let manifest =
        std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let common = std::fs::read_to_string(manifest.join("sdf_common.wgsl"))
        .unwrap_or_else(|e| panic!("sdf_common.wgsl lesbar? {e}"));
    println!("cargo:rerun-if-changed=sdf_common.wgsl");
    stitch(
        &manifest,
        &out_dir,
        "sdf.wgsl",
        "sdf_stitched.wgsl",
        &common,
        &SDF_SEAM,
    );
    stitch(
        &manifest,
        &out_dir,
        "deferred.wgsl",
        "deferred_stitched.wgsl",
        &common,
        &SDF_SEAM,
    );
    // M7 Box 1: der Path-Tracer-Spiegel näht denselben SDF-Kern an
    // (Suche und Normale aus einer Quelle).
    stitch(
        &manifest,
        &out_dir,
        "pt.wgsl",
        "pt_stitched.wgsl",
        &common,
        &SDF_SEAM,
    );
    // M7 Box 2: der Rekonstruktor näht denselben SDF-Kern an — seine
    // Führung fällt auf demselben Ersttreffer wie der GI- und der
    // Tracer-Pfad.
    stitch(
        &manifest,
        &out_dir,
        "rr.wgsl",
        "rr_stitched.wgsl",
        &common,
        &SDF_SEAM,
    );
    // M7 Box 3: der Bake-Kern näht denselben SDF-Kern an — der
    // Backofen sieht dieselben Ersttreffer und Emittenten wie der
    // Tracer.
    stitch(
        &manifest,
        &out_dir,
        "bake.wgsl",
        "bake_stitched.wgsl",
        &common,
        &SDF_SEAM,
    );

    // ── Mesh-DF-Suchnaht (M6, Box 2/3) ──
    let mdf = std::fs::read_to_string(manifest.join("meshdf_common.wgsl"))
        .unwrap_or_else(|e| panic!("meshdf_common.wgsl lesbar? {e}"));
    println!("cargo:rerun-if-changed=meshdf_common.wgsl");
    stitch(
        &manifest,
        &out_dir,
        "meshdf.wgsl",
        "meshdf_stitched.wgsl",
        &mdf,
        &MDF_SEAM,
    );
    stitch(
        &manifest,
        &out_dir,
        "clipmap.wgsl",
        "clipmap_stitched.wgsl",
        &mdf,
        &MDF_SEAM,
    );

    // ── Windows-Icon ──
    let res = manifest.join("../../media/icons/icon.res");
    println!("cargo:rerun-if-changed={}", res.display());

    let windows_msvc = std::env::var("CARGO_CFG_WINDOWS").is_ok()
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows_msvc && res.exists() {
        println!("cargo:rustc-link-arg-bin=re-demo={}", res.display());
    }
}
