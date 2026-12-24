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
//! ## Stoff und weiche Körper (roadmap M22, Kiste 4)
//!
//! `Stoff` ist ein Punktnetz mit Streck-, Scher- und Biegezwingen
//! (Tischtuch, Flagge), `DruckKoerper` ein acht Knoten großer
//! Quader mit Kanten-, Diagonal- und Volumen-Zwang (ein praller
//! Beutel, der sich knüllt und aufrichtet). Beide takten als
//! kinematische Insassen neben dem Löser — Verlet mit
//! Positions-Projektion, Grundrechenarten und `sqrt` in fester
//! Reihenfolge; Eigenkontakt ist bewusst nicht dabei. Der
//! Zwillingslauf-Beweis liegt in `tests/stoff.rs`.
//!
//! ## Weitere Boxen
//!
//! * Broadphase mit Sweep-and-Prune/Gitter und Anbindung an `re-ecs`.
//! * Soft-Body/Flüssigkeiten bleiben eigene spätere Kästen — M14 (Wasser)
//!   koppelt zweistufig über Kräfte, nicht über Teilchen-Zwänge.

mod baum;
mod contact;
mod duennfilm;
mod fahrzeug;
mod gebaeude;
mod joint;
mod rigid;
mod schaden;
mod solver;
mod sprengung;
mod stepper;
mod stoff;
mod substanz;
mod tropfen;
mod truemmer;
mod vehicle;
mod world;
mod zerbruch;

pub use baum::{explosion, faellen, faellig, wurzeln, Entwurf, Ergebnis, Schicksal};
pub use contact::Contact;
pub use duennfilm::{Film, HAUCH_GRENZE, KRIECH, NAHT_KAPPE};
pub use fahrzeug::{Fahrzeug, Teil};
pub use gebaeude::Gebaeude;
pub use joint::{Joint, JointKind};
pub use rigid::{Aabb, Body, Shape};
pub use schaden::{material_name, Antwort, Material, Schaden};
pub use solver::SolverCfg;
pub use sprengung::{
    detoniere, druck, panzer_zuenden, traeger_sprengen, wirk_radius, zundet, Detonation, Treffer,
    Welle, Ziel,
};
pub use stepper::{Stepper, StepperCfg, StepperReport};
pub use stoff::{DruckCfg, DruckKoerper, Ort, Stoff, StoffCfg};
pub use substanz::{namen, standard, Substanz, Tafel as SubstanzTafel, FELDER as SUBSTANZ_FELDER};
pub use tropfen::{Wand, ABFLUSS_KAPPE};
pub use truemmer::{rotzeit, Haufen, Haufenstueck, SETZFARKTOR, SETZZEIT};
pub use vehicle::Kart;
pub use world::{World, WorldCfg};
pub use zerbruch::{als_brocken, wurf, zerlege, Brokken, Ebne, Flug, Pkt, Stueck};
