//! # re-tasks — deterministische Fäden (M20)
//!
//! Die schwerste der Notizen ist keine Code-, sondern eine
//! Doktrin-Frage: Parallelität muss jede Maschine bytegleich halten.
//! Dieses Crate ist der Kasten dazu: ein Task-Modell mit **fester
//! Join-Reihenfolge**. Arbeit teilt sich über Kerne, Ergebnisse
//! verschmelzen auf jeder Maschine in derselben Reihenfolge, und die
//! Fließkomma-Gruppierung sitzt im Arbeitsauftrag, nicht in der
//! Kernzahl — Beweis: Zwillingsläufe mit Bytevergleich
//! (`tests/twin_runs.rs`).
//!
//! ## Die drei Türen
//!
//! * [`Pool`] — ein Satz Arbeiterfäden hinter fester Join-Reihenfolge.
//!   [`Pool::map`] verteilt Brocken, sammelt aber nach Index ein, nicht
//!   nach Ankunft; [`Pool::reduce`] faltet Teilergebnisse streng links
//!   über die Brocken-Folge. Wer Daten des Rufers ausleihen darf, tritt
//!   durch [`Pool::map_scoped`] ein; Laufzeit-Abnehmer teilen sich den
//!   Prozessbrunnen [`Pool::shared`].
//! * [`split_len`] und [`split_parts`] — die *definierte* Aufteilung.
//!   Brocken sind Teil des Auftrags; wer sie aus der Kernezahl liest,
//!   macht das Ergebnis maschinenabhängig.
//! * Panik ist ein Ergebnis: jeder Brocken läuft gekapselt, die erste
//!   Panik in Brocken-Reihenfolge verlässt den Auftrag — dieselbe
//!   Auswahl auf jeder Maschine.
//!
//! ## Paritäts-Doktrin
//!
//! Wie bei `re-physics`, `re-fields` und dem Kachelstrom gilt: der
//! Zwillingslauf ist das Tor. Ein Auftrag, der über diesen Pool läuft,
//! muss bytegleich herauskommen, wenn
//!
//! 1. die Brockenfolge feststeht (nicht aus `available_parallelism`
//!    entspringt) und
//! 2. jede Brockenarbeit für sich deterministisch ist (feste
//!    Schleifenordnung, reine IEEE-Grundrechenarten, benannte
//!    Zufallsbrunnen).
//!
//! Dann ist die Kernzahl — 1, 2 oder 60 — ein reiner Durchsatz-Regler:
//! sie verteilt Arbeit über die Zeit, nie über die Ergebnisse.
//!
//! ## Erstes Beispiel
//!
//! ```
//! use re_tasks::{split_len, Pool};
//!
//! let pool = Pool::with_threads(4);
//! let brocken = split_len((0..100u64).collect::<Vec<_>>(), 10);
//! let teilsummen: Vec<u64> =
//!     pool.map(brocken.clone(), |b: Vec<u64>| b.iter().sum::<u64>());
//! let gesamt = pool.reduce(
//!     brocken,
//!     0u64,
//!     |b: Vec<u64>| b.iter().sum::<u64>(),
//!     |a, b| a + b,
//! );
//! assert_eq!(gesamt, teilsummen.iter().sum::<u64>());
//! ```

mod pool;
mod split;

pub use pool::Pool;
pub use split::{split_len, split_parts};
