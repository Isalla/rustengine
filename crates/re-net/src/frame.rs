//! UDP-Rahmen-Ebene — Spiegel des Go-Pakets `services/netd/internal/frame`
//! (docs/netcode.md §6). Jeder Datagramm-Inhalt ist ein Rahmen:
//!
//! ```text
//! "W" "B" | typ u8 | flags u8 | seq varint | ack varint | körper
//! ```
//!
//! Seq durchnummeriert die eigene Sende-Richtung, ack bestätigt die
//! höchste lückenlos gehaltene Seq der Gegenrichtung. Große Körper
//! werden in Teilstücke von höchstens [`MTU_BYTES`] Bytes gesplittet;
//! das letzte Teilstück trägt [`FLAG_LAST`]. Sieht ein Empfänger eine
//! Lücke, kostet das genau einen zusätzlichen Voll-Schnappschuss —
//! verlorene Pakete führen nie zu Desynchronisation.

use crate::varint;

/// Rahmentypen (docs/netcode.md §6).
pub const TYPE_HELLO: u8 = 0x01; // kunde -> dienst: {observer, entity?}
pub const TYPE_WELCOME: u8 = 0x02; // dienst -> kunde: {session, tick_ms}
pub const TYPE_SNAPSHOT: u8 = 0x03; // WBN1 (evtl. geteilt)
pub const TYPE_DELTA: u8 = 0x04; // WBD1 (evtl. geteilt)
pub const TYPE_MOVE: u8 = 0x05; // kunde -> dienst: eigene position
pub const TYPE_PING: u8 = 0x06;
pub const TYPE_PONG: u8 = 0x07;
pub const TYPE_BYE: u8 = 0x08;
pub const TYPE_FULLREQ: u8 = 0x09; // kunde verlangt neuen schnappschuss
pub const TYPE_LOBBY: u8 = 0x0A; // kunde -> dienst: JSONL-Lobby-Befehl
                                 // (M29 Live-Steuerflaeche, Rust-Gastgeber;
                                 // der Go-Dienst ignoriert den Typ still)

/// Flags-Bits.
pub const FLAG_LAST: u8 = 1 << 0; // letztes teilstück
pub const FLAG_FULL: u8 = 1 << 1; // körper gehört zu einem schnappschuss

/// Harte Obergrenze für den Datagramm-Inhalt — unter der typischen
/// Fragmentierungsschwelle von 1500 B.
pub const MTU_BYTES: usize = 1200;

/// Fehler der Rahmen-Ebene.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Datagramm kürzer als der Kopf.
    Short,
    /// Fremde Magier.
    Magic,
    /// Kaputter oder überlaufender Varint im Kopf.
    BadVarint,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Short => f.write_str("frame: zu kurz"),
            Error::Magic => f.write_str("frame: fremde magier"),
            Error::BadVarint => f.write_str("frame: kaputter varint"),
        }
    }
}

impl std::error::Error for Error {}

/// Ein (ent-)schlüsselter Rahmen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: u8,
    pub flags: u8,
    pub seq: u64,
    pub ack: u64,
    pub body: Vec<u8>,
}

impl Frame {
    /// Schreibt den Rahmen als zusammenhängenden Puffer.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + self.body.len());
        out.extend_from_slice(b"WB");
        out.push(self.kind);
        out.push(self.flags);
        varint::append(&mut out, self.seq);
        varint::append(&mut out, self.ack);
        out.extend_from_slice(&self.body);
        out
    }

    /// Liest einen Rahmen; Bytes nach dem Kopf gehören zum Körper.
    pub fn decode(b: &[u8]) -> Result<Frame, Error> {
        if b.len() < 4 {
            return Err(Error::Short);
        }
        if &b[0..2] != b"WB" {
            return Err(Error::Magic);
        }
        let mut pos = 4;
        let (seq, used) = read_varint(&b[pos..])?;
        pos += used;
        let (ack, used) = read_varint(&b[pos..])?;
        pos += used;
        Ok(Frame {
            kind: b[2],
            flags: b[3],
            seq,
            ack,
            body: b[pos..].to_vec(),
        })
    }

    /// Zerlegt einen großen Körper in MTU-freundliche Teilstücke; alle
    /// tragen dieselbe Seq, das letzte [`FLAG_LAST`]. Kleine Körper
    /// kommen als Einzelteil zurück.
    pub fn split(&self) -> Vec<Frame> {
        let head = 4 + varint_len(self.seq) + varint_len(self.ack);
        let max_body = MTU_BYTES.saturating_sub(head);
        if max_body == 0 || self.body.len() <= max_body {
            let mut part = self.clone();
            part.flags |= FLAG_LAST;
            return vec![part];
        }
        self.body
            .chunks(max_body)
            .enumerate()
            .map(|(i, chunk)| {
                let mut part = Frame {
                    kind: self.kind,
                    flags: self.flags,
                    seq: self.seq,
                    ack: self.ack,
                    body: chunk.to_vec(),
                };
                if i * max_body + chunk.len() == self.body.len() {
                    part.flags |= FLAG_LAST;
                }
                part
            })
            .collect()
    }
}

/// Setzt geteilte Rahmen wieder zusammen und meldet Lücken. Ein Rahmen
/// mit neuer Seq, während noch Teilstücke fehlen, überwirft das
/// Stückwerk und meldet `gap` (Parität zu Go's `Assembler`).
#[derive(Debug, Default)]
pub struct Assembler {
    seq: u64,
    have: bool,
    parts: Vec<u8>,
}

impl Assembler {
    /// Übergibt einen Rahmen. Rückgabe: (vollständiger körper, lücke?).
    /// Ein `Some(body)` ist immer ein abgeschlossener Rahmeninhalt.
    pub fn push(&mut self, f: &Frame) -> (Option<Vec<u8>>, bool) {
        let mut gap = false;
        if self.have && f.seq != self.seq {
            // Lücke: das alte Stückwerk ist wertlos.
            *self = Assembler::default();
            gap = true;
        }
        if f.flags & FLAG_LAST != 0 {
            if self.have && f.seq == self.seq {
                let mut out = std::mem::take(&mut self.parts);
                out.extend_from_slice(&f.body);
                *self = Assembler::default();
                return (Some(out), gap);
            }
            if !self.have {
                return (Some(f.body.clone()), gap);
            }
            *self = Assembler::default();
            return (None, true); // letztes stück ohne anfang
        }
        self.parts.extend_from_slice(&f.body);
        self.seq = f.seq;
        self.have = true;
        (None, gap)
    }
}

fn read_varint(b: &[u8]) -> Result<(u64, usize), Error> {
    match varint::read(b) {
        varint::ReadVarint::Value { value, used } => Ok((value, used)),
        _ => Err(Error::BadVarint),
    }
}

fn varint_len(v: u64) -> usize {
    let mut out = Vec::new();
    varint::append(&mut out, v);
    out.len()
}
