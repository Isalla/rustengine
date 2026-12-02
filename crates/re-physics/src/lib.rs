//! # re-physics — deterministische Rigid-Body-Physik (M8)
//!
//! Box A ist der Löser-Kern: Kugeln, Quader und statische Ebenen,
//! feste Zeitschritte, Sequential Impulse mit Reibungskegel und
//! Schlafverwaltung — reine `f32`-Grundrechenarten in fester
//! Reihenfolge, keine Systembibliothek, kein Zufall.
//!
//! ## Paritäts-Doktrin
//!
//! Wie beim Ton gilt: der CPU-Kern ist die Referenz. Weil die
//! Physik keinen GPU-Spiegel hat, ist das Äquivalent der
//! Determinismus-Gedanke — zwei frische Welten mit gleicher Szene
//! und gleicher Schrittfolge liefern bitgenaue Spuren (Tor in
//! `world`). Die Rechenfolge nutzt ausschließlich IEEE-Additionen,
//! -multiplikationen, -subtraktionen, -divisionen und `sqrt`;
//! kein FMA, kein transzendentes `sin`/`exp` im Schritt (Sinus
//! nur beim *Bauen* von Szenen, nie im Takt).
//!
//! ## Geplante Boxen (roadmap M8)
//!
//! * **Box B**: Broadphase mit Sweep-and-Prune/Gitter,
//!   Anbindung an `re-ecs` (Transform-Sync als System),
//!   kinematische Charakterkörper (Ragdoll) und
//!   Fahrzeug-Raycast-Räder.
//! * **Box C**: Gelenke (Streck-, Dreh-, Kugelgelenk), Dämpfer,
//!   Material-Tabellen, Profiling-Haken für den Editor.
//! * Soft-Body/Flüssigkeiten bleiben eigene spätere Kästen —
//!   M14 (Wasser) koppelt zweistufig über Kräfte, nicht über
//!   Teilchen-Zwänge.

mod contact;
mod rigid;
mod solver;
mod world;

pub use contact::Contact;
pub use rigid::{Aabb, Body, Shape};
pub use solver::SolverCfg;
pub use world::{World, WorldCfg};
