//! # re-fields — deterministische Simulationsfelder (M17)
//!
//! Der Kern von M17-Kasten 1: ein Euler-artiges Windfeld mit
//! Wirbelstärke-Einschnürung, in dem Vegetation, VFX-Partikel,
//! Wasserwirbel und Audio-Signale **dasselbe** Feld anzapfen. Die
//! Paritäts-Doktrin macht die Felder beweiskräftig, nicht nur hübsch:
//! feste Schrittfolge, reine IEEE-Grundrechenarten, ein benannter
//! Zufallsbrunnen — zwei Läufe inselgleich. Über Clipmap-Ebenen
//! ([`FieldStack`]) wächst das Feld mit der Kamera, Synoptik-Wind aus
//! M14-Wetter tritt durch [`FieldStack::follow`] ein, Relief presst
//! [`Field::mask_by_height`] in die Maske, und die erste angezapfte
//! Lese-Tür ist der Tracer-Schwarm ([`Tracers`]).
//!
//! ## Paritäts-Doktrin
//!
//! Wie bei `re-physics` gilt: der CPU-Kern ist die Referenz. Sein
//! Takt nutzt ausschließlich Addition, Multiplikation, Subtraktion,
//! Division und `sqrt` — kein FMA, kein transzendentes `sin`/`exp`,
//! feste Schleifenreihenfolge, fester Zeitschritt. Das
//! Determinismus-Tor ist der bitgenaue Zwillingslauf
//! ([`Field::velocity_bytes`]); der GPU-Spiegel (Box C) spiegelt ihn
//! bereits Zelle für Zelle bitgenau (Parity-Tore in `re-wgpu`).
//!
//! ## Geplante Boxen (roadmap M17)
//!
//! * **Box A**: Euler-Kern auf einem Gitter — geliefert: Kraft, Drall,
//!   Projektion, Advektion, Lese-Tür ([`Field`]).
//! * **Box B**: Clipmap-Ebenen mit Streamer-Budget pro Ebene —
//!   geliefert als [`FieldStack`]: Einrast-Gitter um die Kamera,
//!   Takt-Budget 2^k, Stempelsamen je Inkarnation, Weltrechtecke als
//!   Feststoffmaske. Relief presst [`Field::mask_by_height`] in die
//!   Maske; der Stapel merkt sich Höhenfunktion und Luftlinie und
//!   presst sie bei jedem Einrast-Neuaufbau neu ([`FieldStack::set_relief`]).
//!   Die erste Hälfte ist geliefert: `re-editor`'s `windfeld` führt
//!   den Stapel pro Takt über die Wetter-Tür (Synoptik aus der
//!   M14-Wetterkarte, Kameraspur vom Rufer, Tore in
//!   `re-editor/tests/windfeld.rs`). Die Anbindung an `re-world`s
//!   echten Streamer (Kameraspur aus der Welt, Geometrie-Höhen statt
//!   Funktionen) wandert mit dem Kopplungskasten mit.
//! * **Box C**: WebGPU-Spiegel in `re-wgpu` — geliefert: `field.wgsl`
//!   mit `FieldGpu` rechnet den ganzen Takt Zelle für Zelle bitgenau
//!   nach (Tore in `re-wgpu/tests/field.rs`). Der Brunnen bleibt auf
//!   der CPU: [`Field::next_noise`] zieht die Rauschmatten, die der
//!   Spiegel pro Takt hochgeladen bekommt. Auch der Stapel ist
//!   gespiegelt: [`FieldStack::level`] liefert je Ebene das
//!   Anfangspaket, [`FieldStack::stepped`] die Zahl ihrer Takte —
//!   die Paritäts-Tore fahren den Clipmap-Stapel ebene für Ebene.
//! * **Box D**: Radiance Cascades — compute-basierte Global
//!   Illumination ohne Hardware-Raytracing (Kasten 2 der Meilensteinliste).
//! * **Box E**: die Kopplung: Strömung treibt Gischt/Sprüher auf
//!   M14-Wasser, Pollen- und Regen-Advektion im M14-Wetter
//!   (Kasten 3 — „verdient seinen Unterhalt im bestehenden Land").
//!   Zwei Türen sind als Ziel gemerkt (Benutzergespräch 2026-12-16):
//!   **Nasser Fels** — Regen aus der M12-Wetterkarte schreibt eine
//!   Feuchte-Matte, die der Materialknoten `schicht` (M16) als
//!   Wasser-Ebene über die Basis legt; Wind aus dem Feld trocknet
//!   schneller, Hang-Entwässerung folgt dem Relief. **Wirbel im
//!   Blumenfeld** — der Spieler als wandernder Feststoff-Kreis wirft
//!   Nachlauf und Drall auf; Pollen und Pusteblumen-Samen sitzen als
//!   Tracer am Grund und lösen sich bei Strömungsschub oder
//!   Spielernähe, schweben dann feldwärts (Setzgeschwindigkeit
//!   plus Advektion — leichte Samen folgen dem Feld fast
//!   reibungsfrei).

mod field;
mod rng;
mod stack;
mod tracers;

pub use field::{Field, FieldCfg, DRALL_EPS, RELAX};
pub use stack::{FieldStack, Rect, Relief, StackCfg};
pub use tracers::{Flow, TracerCfg, Tracers};
