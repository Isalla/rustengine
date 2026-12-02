//! # re-vfx — Effekt-Ketten und Teilchen-Simulation (M8)
//!
//! Der Kern ist die Paritäts-Referenz: Was hier im Takt läuft, ist
//! später exakt das, was die GPU-Schiene (Box B) andockt — und was
//! der Effekt-Graph-Editor (Box C) bearbeitet.
//!
//! ## Paritäts-Doktrin (wie `re-audio` und `re-physics`)
//!
//! * Der CPU-Kern ist die Referenz; die GPU-Docking-Schiene muss
//!   sich an seinen Ergebnissen messen lassen, nicht umgekehrt.
//! * Determinismus-Tor: gleicher Build + gleiche Folge von
//!   `play`/`step`-Aufrufen ⇒ bitgleiche Teilchenpuffer. Kein
//!   Thread-Fächer, kein `HashMap`-Durchlauf, keine Zeitgeber-Abhängigkeit.
//! * Im Hot-Pfad nur IEEE-Grundoperationen und `sqrt` — kein FMA,
//!   kein `sin`/`exp`. Richtungsstreuung mischt eine gleichverteilte
//!   Raumrichtung in die Hauptachse (kein Trigonometer im Takt,
//!   die Mischungskante ist monoton in `spread`).
//! * Zufall ist ein SplitMix64-Zähler pro Effektplatz — derselbe
//!   Seed liefert dieselbe Folge über Prozessgrenzen hinweg
//!   (Muster: `re-audio` SFX).
//!
//! ## Boxen (roadmap M8)
//!
//! * **Box B** (fertig): Andocken an `re-wgpu` — der Raster-Kern
//!   [`raster`] ist die CPU-Wahrheit, `re_wgpu::fx::FxGpu` spiegelt
//!   die Billboard-Charge aus [`FxWorld::charge_bytes`] additiv auf
//!   einem Float-Ziel; das Tor `re-wgpu/tests/fx.rs` vergibt
//!   Pixel für Pixel nach. GPU-Simulation als Schnellstraße und
//!   Emitter-Formflächen bleiben spätere Kästen.
//! * **Box C**: Effekt-Graph als Editor-Dokument (Knoten, Pins,
//!   Vorschau-Loop), Material-Anbindung, Kurven-Editing statt
//!   Zweier-Gradienten.
//! * Kollision/Weichkörper-Effekte bleiben eigene spätere Kästen.

mod chain;
pub mod raster;
mod rng;
mod sim;

pub use chain::{Emitter, Module};
pub use sim::{FxCfg, FxInstance, FxWorld};
