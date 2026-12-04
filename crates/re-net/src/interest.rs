//! Das Interest-Gesetz — Spiegel von `services/netd/internal/interest`
//! (docs/netcode.md §4). Vier Regeln, gleiche Reihenfolge, gleiche
//! Ordnung:
//!
//! 1. **Ebenenmaske:** `entity.layer & observer.layers != 0`
//! 2. **Leben:** tote Einheiten verborgen — außer Geistersicht für die
//!    eigene Teamfarbe, wenn `team_vision` setzt ist
//! 3. **Distanz:** `Zentrumsdistanz − entity.radius ≤ observer.range`
//! 4. **Klemme:** bleiben mehr als `max` übrig, gewinnen die nächsten
//!    nach (Oberflächendistanz, ID); `max = 0` heißt unbegrenzt
//!
//! Die Rückgabe ist stets aufsteigend nach ID. Rust arbeitet bewusst
//! brute-force: das ist das Referenzgesetz; das Go-Gitter ist nur die
//! Optimierungs-Schiene und muss Zug um Zug dasselbe liefern. Das
//! sprachübergreifende Tor hält `services/netd/testdata/interest.txt`
//! fest — beide Sprachen prüfen gegen dieselben erwarteten Mengen.

use crate::codec::Entity;

/// Standard-Kantenlänge des Gitters (nur für Go relevant, hier der
/// Vollständigkeit halber): passt zur untersten Clipmap-Stufe.
pub const DEFAULT_CELL: f64 = 64.0;

/// Ein Sichtkanal (ein Kunde) mit eigenem Interest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observer {
    pub id: u64,
    pub pos: [f64; 3],
    pub range: f64,
    pub layers: u32,
    pub team: u8,
    /// Geistersicht für verbündete Tote.
    pub team_vision: bool,
    /// Bandbreiten-Korsett: höchstens N Einheiten (0 = unbegrenzt).
    pub max: usize,
}

impl Observer {
    /// Regeln 1–3 gegen eine einzelne Einheit.
    fn sees(&self, e: &Entity) -> bool {
        if e.layer & self.layers == 0 {
            return false;
        }
        if !e.alive && !(self.team_vision && e.team == self.team) {
            return false;
        }
        dist(&e.pos, &self.pos) - e.radius <= self.range
    }
}

/// Sichtmenge: IDs aufsteigend, nach Regel 4 geklemmt.
pub fn visible(o: &Observer, ents: &[Entity]) -> Vec<u64> {
    let mut hits: Vec<(f64, u64)> = Vec::new();
    for e in ents {
        if o.sees(e) {
            hits.push((dist(&e.pos, &o.pos) - e.radius, e.id));
        }
    }
    hits.sort_unstable_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.cmp(&b.1))
    });
    if o.max > 0 && hits.len() > o.max {
        hits.truncate(o.max);
    }
    let mut ids: Vec<u64> = hits.into_iter().map(|h| h.1).collect();
    ids.sort_unstable();
    ids
}

fn dist(a: &[f64; 3], b: &[f64; 3]) -> f64 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (dx * dx + dy * dy + dz * dz).sqrt()
}
