//! Die Kunden-Seite: eine sortierte Lokal-Ansicht, die Schnappschüsse
//! und Deltas anwendet (docs/netcode.md §2–§3). Vollkommen rein — kein
//! Socket, kein Takt — damit die Gleichlauf-Tore sie direkt gegen den
//! [`crate::host`] laufen lassen können.
//!
//! Determinismus: Die Ansicht lebt in einer [`BTreeMap`], also ist die
//! Iterationsreihenfolge stets aufsteigend nach ID, nie von der
//! Ankunftsreihenfolge abhängig. Ein Delta auf einer fehlenden Basis
//! meldet das als Fehler statt still zu raten — der Kunde verlangt
//! dann einen frischen Schnappschuss.

use std::collections::BTreeMap;

use crate::codec::{Delta, Entity};

/// Die vom Kunden gehaltene Welt-Ausschnitt-Kopie.
#[derive(Debug, Default, Clone)]
pub struct View {
    entities: BTreeMap<u64, Entity>,
    tick: u64,
    seeded: bool,
}

impl View {
    /// Leere Ansicht ohne Boden.
    pub fn new() -> Self {
        Self::default()
    }

    /// Jüngster Tick, den die Ansicht spiegelt.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Ob schon ein Schnappschuss die Basis legte.
    pub fn is_seeded(&self) -> bool {
        self.seeded
    }

    /// Einheiten aufsteigend nach ID.
    pub fn entities(&self) -> impl Iterator<Item = &Entity> {
        self.entities.values()
    }

    /// Zahl der gehaltenen Einheiten.
    pub fn len(&self) -> usize {
        self.entities.len()
    }

    /// Ob die Ansicht noch leer ist (für Klippy-Paar mit [`View::len`]).
    pub fn is_empty(&self) -> bool {
        self.entities.is_empty()
    }

    /// Blick auf eine einzelne Einheit.
    pub fn get(&self, id: u64) -> Option<&Entity> {
        self.entities.get(&id)
    }

    /// Setzt die Ansicht auf einen Voll-Schnappschuss zurück.
    pub fn apply_snapshot(&mut self, tick: u64, entities: &[Entity]) {
        self.entities.clear();
        for e in entities {
            self.entities.insert(e.id, *e);
        }
        self.tick = tick;
        self.seeded = true;
    }

    /// Wendet ein Delta an. Fehler, wenn die Basis fehlt oder ein
    /// `updated`/`removed` eine uns bekannte ID trifft — der Aufrufer
    /// soll dann einen Voll-Schnappschuss anfordern.
    pub fn apply_delta(&mut self, delta: &Delta) -> Result<(), DeltaError> {
        if !self.seeded {
            return Err(DeltaError::NoBase);
        }
        for e in &delta.added {
            self.entities.insert(e.id, *e);
        }
        for e in &delta.updated {
            if !self.entities.contains_key(&e.id) {
                return Err(DeltaError::UpdateUnknown(e.id));
            }
            self.entities.insert(e.id, *e);
        }
        for id in &delta.removed {
            if self.entities.remove(id).is_none() {
                return Err(DeltaError::RemoveUnknown(*id));
            }
        }
        if delta.tick < self.tick {
            return Err(DeltaError::Stale {
                got: delta.tick,
                have: self.tick,
            });
        }
        self.tick = delta.tick;
        Ok(())
    }
}

/// Warum ein Delta nicht passte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeltaError {
    /// Noch kein Schnappschuss — es fehlt die Basis.
    NoBase,
    /// Ein Update traf eine uns unbekannte ID.
    UpdateUnknown(u64),
    /// Ein Entfernen traf eine uns unbekannte ID.
    RemoveUnknown(u64),
    /// Delta ist älter als die Ansicht (verfrühte Überholung).
    Stale { got: u64, have: u64 },
}

impl std::fmt::Display for DeltaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeltaError::NoBase => f.write_str("ansicht: kein boden (schnappschuss fehlt)"),
            DeltaError::UpdateUnknown(id) => write!(f, "ansicht: update für unbekannte id {id}"),
            DeltaError::RemoveUnknown(id) => write!(f, "ansicht: entferne unbekannte id {id}"),
            DeltaError::Stale { got, have } => {
                write!(f, "ansicht: delta tick {got} hinter halt {have}")
            }
        }
    }
}

impl std::error::Error for DeltaError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn ent(id: u64, x: f64) -> Entity {
        Entity {
            id,
            kind: 0,
            team: 0,
            alive: true,
            pos: [x, 0.0, 0.0],
            radius: 0.0,
            layer: 1,
        }
    }

    #[test]
    fn schnappschuss_setzt_boden_und_sortiert() {
        let mut v = View::new();
        assert!(!v.is_seeded());
        v.apply_snapshot(5, &[ent(9, 1.0), ent(3, 2.0), ent(7, 3.0)]);
        assert!(v.is_seeded());
        assert_eq!(v.tick(), 5);
        let ids: Vec<u64> = v.entities().map(|e| e.id).collect();
        assert_eq!(ids, [3, 7, 9], "Ankunft 9,3,7 muss als 3,7,9 liegen");
    }

    #[test]
    fn delta_ändert_hinein_und_hinaus() {
        let mut v = View::new();
        v.apply_snapshot(1, &[ent(1, 0.0), ent(2, 0.0)]);
        let d = Delta {
            tick: 2,
            added: vec![ent(3, 9.0)],
            updated: vec![ent(1, 42.0)],
            removed: vec![2],
        };
        v.apply_delta(&d).expect("gültiges delta");
        assert_eq!(v.tick(), 2);
        assert_eq!(v.get(1).unwrap().pos[0], 42.0);
        assert!(v.get(2).is_none());
        assert!(v.get(3).is_some());
    }

    #[test]
    fn delta_ohne_boden_und_fremde_ids_sind_fehler() {
        let mut v = View::new();
        let d = Delta {
            tick: 1,
            added: vec![],
            updated: vec![ent(4, 0.0)],
            removed: vec![],
        };
        assert_eq!(v.apply_delta(&d), Err(DeltaError::NoBase));

        v.apply_snapshot(1, &[ent(1, 0.0)]);
        let bad_update = Delta {
            tick: 2,
            added: vec![],
            updated: vec![ent(9, 0.0)],
            removed: vec![],
        };
        assert_eq!(
            v.apply_delta(&bad_update),
            Err(DeltaError::UpdateUnknown(9))
        );
        let bad_remove = Delta {
            tick: 2,
            added: vec![],
            updated: vec![],
            removed: vec![9],
        };
        assert_eq!(
            v.apply_delta(&bad_remove),
            Err(DeltaError::RemoveUnknown(9))
        );
    }

    #[test]
    fn verfrühtes_delta_ist_alt() {
        let mut v = View::new();
        v.apply_snapshot(10, &[ent(1, 0.0)]);
        let old = Delta {
            tick: 3,
            added: vec![ent(2, 0.0)],
            updated: vec![],
            removed: vec![],
        };
        assert_eq!(
            v.apply_delta(&old),
            Err(DeltaError::Stale { got: 3, have: 10 })
        );
    }
}
