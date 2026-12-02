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
//! * **Box C** (fertig, Engine-Teil): [`graph`] — Effekt-Graph als
//!   Serde-Dokument (Knoten, Pins, Compiler zur linearen Kette) und
//!   [`curve`] — Kurven-Gradienten als Mehrpunkt-Ersatz für den
//!   Zweipunkt-Verlauf (bitgleich zwischen zwei Stützstellen bei
//!   0 und 1). Die Editor-Hälfte (Graph-Panel, Knoten malen,
//!   Vorschau-Loop) ist die eigene Roadmap-Zeile „VFX-Editor“.
//! * Kollision/Weichkörper-Effekte bleiben eigene spätere Kästen.
//!
//! ## Abhängigkeiten
//!
//! Bewusst nur `serde` (Dokument-Form des Graphen, Muster
//! `re-render::Theme`) — kein `glam`, kein Rendering. Die Mathematik
//! des Hot-Pfads bleibt handfest in IEEE-Grundoperationen.

mod chain;
pub mod curve;
pub mod graph;
pub mod raster;
mod rng;
mod sim;

pub use chain::{Emitter, Module};
pub use curve::{ColorKey, ColorRamp, Curve, Key};
pub use graph::{FxGraph, GraphError, Link, Node};
pub use sim::{FxCfg, FxInstance, FxWorld};
