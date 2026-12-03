//! Bau Only-Diener des optionalen `flac`-Features: verlinkt libFLAC
//! und stellt den winzigen C-Helfer bereit (`src/flac_shim.c`), der
//! die Stream-Encoder-API kapselt. Ohne Feature passiert nichts —
//! der Kern bleibt dann völlig systembibliothek-frei.
//!
//! Warum so, wie es hier steht: Cargo reicht für *optionale*
//! Build-Dependencies weder `cfg`-Features noch `CARGO_FEATURE_*`
//! ans Build-Skript weiter (nur gewöhnliche Dependencies zählen
//! für die Feature-Umgebung). Darum ist `cc` hier eine einfache
//! Build-Dependency — ein harmloser, reiner Rust-Bau-Diener, der
//! nirgends hin linkt — und die Entscheidung fällt allein über
//! `CARGO_FEATURE_FLAC` zur Laufzeit des Skripts.

extern crate cc;

fn main() {
    println!("cargo:rerun-if-changed=src/flac_shim.c");
    println!("cargo:rerun-if-changed=src/flac_probe.c");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_FEATURE_FLAC").is_none() {
        return; // Standardpfad: nichts zu tun, nichts zu verlinken.
    }
    // libFLAC fehlt? Dann klare Absage mit Handlung — statt einer
    // kryptischen Linkerzeile. Der Prüfling übersetzt nur, was
    // libFLAC voraussetzt; Scheitern heißt "Bibliothek nicht da".
    let probe = cc::Build::new()
        .file("src/flac_probe.c")
        .try_compile("re_flac_probe");
    if probe.is_err() {
        panic!(
            "feature `flac`: libFLAC wurde nicht gefunden. Auf Debian/Ubuntu hilft \
             `apt install libflac-dev` (liefert Header und Link-Symlink); auf anderen \
             Systemen die gleichwertige Entwicklungspaket-Variante. Ohne Feature gebaut \
             werden Kernel und Tore dagegen ganz ohne libFLAC."
        );
    }
    cc::Build::new()
        .file("src/flac_shim.c")
        .compile("re_flac_shim");
    println!("cargo:rustc-link-lib=dylib=FLAC");
    // Apple-Heimat: Framework-Pfad, falls die Werkzeuge es so legen.
    if std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("apple") {
        println!("cargo:rustc-link-arg=-framework");
        println!("cargo:rustc-link-arg=CoreAudio");
    }
}
