//! # re-fields — deterministische Simulationsfelder (M17)
//!
//! Der Kern von M17-Kasten 1: ein Euler-artiges Windfeld mit
//! Wirbelstärke-Einschnürung, in dem Vegetation, VFX-Partikel,
//! Wasserwirbel und Audio-Signale **dasselbe** Feld anzapfen. Die
//! Paritäts-Doktrin macht die Felder beweiskräftig, nicht nur hübsch:
//! feste Schrittfolge, reine IEEE-Grundrechenarten, ein benannter
//! Zufallsbrunnen — zwei Läufe inselgleich.
//!
//! ## Paritäts-Doktrin
//!
//! Wie bei `re-physics` gilt: der CPU-Kern ist die Referenz. Sein
//! Takt nutzt ausschließlich Addition, Multiplikation, Subtraktion,
//! Division und `sqrt` — kein FMA, kein transzendentes `sin`/`exp`,
//! feste Schleifenreihenfolge, fester Zeitschritt. Das
//! Determinismus-Tor ist der bitgenaue Zwillingslauf
//! ([`Field::velocity_bytes`]); der GPU-Spiegel (Box C) muss ihn
//! später stempelgleich spiegeln.
//!
//! ## Geplante Boxen (roadmap M17)
//!
//! * **Box A**: Euler-Kern auf einem Gitter — hier: Kraft, Drall,
//!   Projektion, Advektion, Lese-Tür.
//! * **Box B**: Clipmap-Ebenen mit Streamer-Budget pro Ebene —
//!   das Feld wächst mit der Kamera, seed- und stempelgleich, und
//!   die Feststoffmaske folgt der Weltgeometrie.
//! * **Box C**: WebGPU-Spiegel in `re-wgpu` (Projektion und Drall
//!   als Compute-Pässe), Parität gegen den CPU-Kern.
//! * **Box D**: Radiance Cascades — compute-basierte Global
//!   Illumination ohne Hardware-Raytracing (Kasten 2 der Meilensteinliste).
//! * **Box E**: die Kopplung: Strömung treibt Gischt/Sprüher auf
//!   M14-Wasser, Pollen- und Regen-Advektion im M14-Wetter
//!   (Kasten 3 — „verdient seinen Unterhalt im bestehenden Land").

mod field;
mod rng;

pub use field::{Field, FieldCfg};
