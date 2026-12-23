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
//! ## Gelenke (roadmap M22, Kiste 1)
//!
//! `Joint` ergänzt die Kontakt-Naht um Kugelgelenke, Scharniere und
//! gedämpfte Federn. Die Fügungen werden in fester Einfügereihenfolge
//! zusammen mit dem Sequential-Impuls-Löser behandelt; der Zwillingslauf-
//! Beweis liegt in `tests/joints.rs`.
//!
//! ## Figuren-Stepper (roadmap M22, Kiste 2)
//!
//! `Stepper` ist eine kinematische Kapsel neben der Welt: Relief und
//! Wasser kommen als Lesefunktionen herein, der Takt nutzt nur
//! Grundrechenarten und `sqrt`. Hänge, Stufen, Sprünge und Schwimmen
//! beweist `tests/stepper.rs` bis zum Zwillingslauf.
//!
//! ## Fahrzeuge (roadmap M22, Kiste 3)
//!
//! `add_kart` setzt ein vierrädriges Kart aus Fahrgestell, kugligen
//! Rädern und Scharnieren mit Motoren zusammen; der Motor schiebt das
//! Rad-Tempo, die Bodenreibung übersetzt es in Vortrieb — alles auf
//! derselben Löser-Naht. Boote koppeln wie M14 außerhalb des Takts.
//! `tests/vehicle.rs` beweist Fahrt, Lenkung und Zwillingslauf.
//!
//! ## Weitere Boxen
//!
//! * Broadphase mit Sweep-and-Prune/Gitter und Anbindung an `re-ecs`.
//! * Soft-Body/Flüssigkeiten bleiben eigene spätere Kästen — M14 (Wasser)
//!   koppelt zweistufig über Kräfte, nicht über Teilchen-Zwänge.

mod contact;
mod joint;
mod rigid;
mod solver;
mod stepper;
mod vehicle;
mod world;

pub use contact::Contact;
pub use joint::{Joint, JointKind};
pub use rigid::{Aabb, Body, Shape};
pub use solver::SolverCfg;
pub use stepper::{Stepper, StepperCfg, StepperReport};
pub use vehicle::Kart;
pub use world::{World, WorldCfg};
