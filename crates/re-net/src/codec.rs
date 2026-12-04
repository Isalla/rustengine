//! Schnappschuss- (`WBN1`) und Delta-Rahmen (`WBD1`) — der sprachgetreue
//! Spiegel des Go-Pakets `services/netd/internal/wire`. Die Spezifikation
//! hält docs/netcode.md §1–§3 fest; eingecheckte Golden-Fixtures
//! (`services/netd/testdata/*.hex`) beweiden beide Seiten Zug um Zug
//! (ADR-0006): Go schreibt die Bytes, Rust liest und schreibt sie
//! identisch zurück.
//!
//! Kodierung durchweg: vorzeichenlose LEB128-Varints, IEEE-754 double
//! little-endian, Listen aufsteigend nach ID. Gleiche Werte ⇒ gleiche
//! Bytes — in beiden Sprachen.

use crate::varint;

/// Magier der beiden Rahmen-Typen.
pub const MAGIC_SNAPSHOT: &[u8; 4] = b"WBN1";
pub const MAGIC_DELTA: &[u8; 4] = b"WBD1";

/// Bit 0 des alive-Flags eines Eintrags.
const FLAG_ALIVE: u8 = 1 << 0;

/// Vorreservierungs-Klemme gegen präparierte Rahmen (wie Go's `capOf`):
/// ein Rahmen kündigt höchstens 65 536 Einträge an, mehr darf vor den
/// Bytes nicht allokiert werden.
const CAP_LIMIT: usize = 1 << 16;

/// Fehler der Leitung — bewusst grob: ein Kunden-Parser verwirft den
/// Rahmen und wartet auf den nächsten Schnappschuss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Datenstrom endete mitten im Feld.
    Truncated,
    /// Fremde oder fehlende Magier.
    Magic,
    /// Bytes nach dem letzten Feld.
    Trailing,
    /// Zwei Einträge teilen sich eine ID (nur im Schnappschuss getrennt).
    DuplicateId,
    /// IDs nicht streng aufsteigend.
    Unsorted,
    /// Reservierte Flag-Bits gesetzt.
    ReservedFlags,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Truncated => f.write_str("wire: datensatz abgeschnitten"),
            Error::Magic => f.write_str("wire: fremde magier"),
            Error::Trailing => f.write_str("wire: restbytes nach dem letzten feld"),
            Error::DuplicateId => f.write_str("wire: doppelte entity-id"),
            Error::Unsorted => f.write_str("wire: ids nicht aufsteigend"),
            Error::ReservedFlags => f.write_str("wire: reservierte flags gesetzt"),
        }
    }
}

impl std::error::Error for Error {}

/// Eine simulierte Einheit — Feldordnung und JSON-Namen sind Vertrag
/// (docs/netcode.md §3/§5), identisch zur Go-Struktur.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Entity {
    pub id: u64,
    pub kind: u16,
    pub team: u8,
    pub alive: bool,
    pub pos: [f64; 3],
    pub radius: f64,
    pub layer: u32,
}

/// Differenz zweier Schnappschüsse: neu sichtbar, geändert, nicht mehr da.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Delta {
    pub tick: u64,
    pub added: Vec<Entity>,
    pub updated: Vec<Entity>,
    pub removed: Vec<u64>,
}

// ── Schnappschuss ─────────────────────────────────────────────────────

/// Kodiert einen Voll-Schnappschuss (docs/netcode.md §2).
pub fn encode_snapshot(tick: u64, entities: &[Entity]) -> Vec<u8> {
    let mut sorted: Vec<Entity> = entities.to_vec();
    sorted.sort_unstable_by_key(|e| e.id);
    let mut out = Vec::with_capacity(16 + sorted.len() * 42);
    out.extend_from_slice(MAGIC_SNAPSHOT);
    out.push(0); // flags: reserviert, muss 0 sein
    varint::append(&mut out, tick);
    varint::append(&mut out, sorted.len() as u64);
    for e in &sorted {
        append_entity(&mut out, e);
    }
    out
}

/// Liest einen Voll-Schnappschuss und prüft Ordnung (Duplikate separat).
pub fn decode_snapshot(b: &[u8]) -> Result<(u64, Vec<Entity>), Error> {
    let mut r = Reader::new(b);
    r.magic(MAGIC_SNAPSHOT)?;
    r.reserved_flags()?;
    let tick = r.uvarint()?;
    let n = r.uvarint()?;
    let mut ents: Vec<Entity> = Vec::with_capacity(cap_of(n));
    let mut last_id = 0u64;
    for i in 0..n {
        let e = r.entity()?;
        if i > 0 {
            if e.id == last_id {
                return Err(Error::DuplicateId);
            }
            if e.id < last_id {
                return Err(Error::Unsorted);
            }
        }
        last_id = e.id;
        ents.push(e);
    }
    r.end()?;
    Ok((tick, ents))
}

// ── Delta ─────────────────────────────────────────────────────────────

/// Kodiert eine Differenz (docs/netcode.md §3). Die Eingabelisten dürfen
/// ungeordnet ankommen — die Bytes sind trotzdem canonisch.
pub fn encode_delta(d: &Delta) -> Vec<u8> {
    let mut out = Vec::with_capacity(32);
    out.extend_from_slice(MAGIC_DELTA);
    out.push(0);
    varint::append(&mut out, d.tick);
    for list in [&d.added, &d.updated] {
        let mut sorted: Vec<Entity> = list.clone();
        sorted.sort_unstable_by_key(|e| e.id);
        varint::append(&mut out, sorted.len() as u64);
        for e in &sorted {
            append_entity(&mut out, e);
        }
    }
    let mut rem = d.removed.clone();
    rem.sort_unstable();
    varint::append(&mut out, rem.len() as u64);
    for id in rem {
        varint::append(&mut out, id);
    }
    out
}

/// Liest eine Differenz und prüft Ordnung. Wie Go gilt: doppelte IDs in
/// den Entity-Listen zählen als `Unsorted` (nur der Schnappschuss
/// unterscheidet `DuplicateId`), doppelte oder ungeordnete `removed`
/// verwerfen ebenfalls.
pub fn decode_delta(b: &[u8]) -> Result<Delta, Error> {
    let mut r = Reader::new(b);
    r.magic(MAGIC_DELTA)?;
    r.reserved_flags()?;
    let tick = r.uvarint()?;
    let added = r.entities()?;
    let updated = r.entities()?;
    let n = r.uvarint()?;
    let mut removed: Vec<u64> = Vec::with_capacity(cap_of(n));
    for _ in 0..n {
        removed.push(r.uvarint()?);
    }
    for w in removed.windows(2) {
        if w[0] >= w[1] {
            return Err(Error::Unsorted);
        }
    }
    r.end()?;
    Ok(Delta {
        tick,
        added,
        updated,
        removed,
    })
}

// ── primitives ────────────────────────────────────────────────────────

fn append_entity(out: &mut Vec<u8>, e: &Entity) {
    varint::append(out, e.id);
    varint::append(out, e.kind as u64);
    out.push(e.team);
    out.push(if e.alive { FLAG_ALIVE } else { 0 });
    for v in e.pos {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&e.radius.to_le_bytes());
    varint::append(out, e.layer as u64);
}

/// Vorreservierung klemmen (Parität zu Go's `capOf`).
fn cap_of(n: u64) -> usize {
    std::cmp::min(n, CAP_LIMIT as u64) as usize
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Reader { buf, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(Error::Truncated)?;
        if end > self.buf.len() {
            return Err(Error::Truncated);
        }
        let b = &self.buf[self.pos..end];
        self.pos = end;
        Ok(b)
    }

    fn magic(&mut self, m: &[u8; 4]) -> Result<(), Error> {
        if self.take(4)? == m {
            Ok(())
        } else {
            Err(Error::Magic)
        }
    }

    fn reserved_flags(&mut self) -> Result<(), Error> {
        match self.take(1)?[0] {
            0 => Ok(()),
            _ => Err(Error::ReservedFlags),
        }
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }

    fn uvarint(&mut self) -> Result<u64, Error> {
        match varint::read(&self.buf[self.pos..]) {
            varint::ReadVarint::Value { value, used } => {
                self.pos += used;
                Ok(value)
            }
            // Go biegt beide Varint-Pannen auf ErrTruncated.
            varint::ReadVarint::NeedMore | varint::ReadVarint::Overflow => Err(Error::Truncated),
        }
    }

    fn f64(&mut self) -> Result<f64, Error> {
        let b = self.take(8)?;
        let bits: [u8; 8] = b.try_into().expect("take(8) liefert 8 bytes");
        Ok(f64::from_le_bytes(bits))
    }

    fn entity(&mut self) -> Result<Entity, Error> {
        let id = self.uvarint()?;
        let kind = self.uvarint()? as u16;
        let team = self.u8()?;
        let alive = self.u8()? & FLAG_ALIVE != 0;
        let pos = [self.f64()?, self.f64()?, self.f64()?];
        let radius = self.f64()?;
        let layer = self.uvarint()? as u32;
        Ok(Entity {
            id,
            kind,
            team,
            alive,
            pos,
            radius,
            layer,
        })
    }

    fn entities(&mut self) -> Result<Vec<Entity>, Error> {
        let n = self.uvarint()?;
        let mut list: Vec<Entity> = Vec::with_capacity(cap_of(n));
        let mut last_id = 0u64;
        for i in 0..n {
            let e = self.entity()?;
            if i > 0 && e.id <= last_id {
                return Err(Error::Unsorted);
            }
            last_id = e.id;
            list.push(e);
        }
        Ok(list)
    }

    fn end(&self) -> Result<(), Error> {
        if self.pos == self.buf.len() {
            Ok(())
        } else {
            Err(Error::Trailing)
        }
    }
}
