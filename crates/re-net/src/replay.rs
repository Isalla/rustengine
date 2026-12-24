//! replay — die Aufzeichnung von M29 Kiste 3: Nachspiele.
//!
//! Ein Nachspiel ist der Eingabe-Strom einer Partie, nichts weiter:
//! Wer die Aufzeichnung durch denselben Schritt-Mechanismus schickt
//! wie die Live-Partie ([`crate::rollback::Replica`]), bekommt die
//! Partie zurück — Takt für Takt zeichengleich. Das ist die
//! Determinismus-Doktrin als Speicherformat.
//!
//! ## Das Format `RPL1`
//!
//! ```text
//! 8            Magie b"RPL1\0\0\0\0"
//! varint       Länge des Spielnamens, dann die Namen-Bytes
//! varint       Takt rate (Hz) — Anzeige für die Wiedergabe
//! varint       Zahl der Eingaben, dann je Eingabe
//!              spieler, takt, laenge, bits   (kanonisch sortiert)
//! 8            Prüfsumme FNV-1a (little-endian) über alles Vorherige
//! ```
//!
//! Die Eingaben stehen kanonisch sortiert nach `(spieler, takt)` —
//! dieselbe Regel, die [`crate::rollback::encode_inputs`] auf die
//! Leitung schreibt, also backt dieselbe Menge immer dieselben
//! Bytes. Die Prüfsumme ist ein handgemachter FNV-1a: sie fängt
//! Korruption und Riss, nicht einen entschlossenen Fälscher — dafür
//! trägt das Format keine Unterschrift. [`backen`] verwirft
//! Doppelgänger `(spieler, takt)` und Takt Null, [`lesen`] verwirft
//! alles Zerrüttete als Fehler, nie als Winke.
//!
//! [`fahren`] schiebt eine gelesene Folge taktrein durch einen
//! [`Replica`][crate::rollback::Replica]: je Takt erst alle Eingaben
//! notieren, dann schreiten — pünktlich wie beim Gastgeber, ohne
//! jede Schätzung und ohne jeden Rückspul.

use crate::rollback::{Input, InputError, Replica, Tick};

/// Magie des Nachspiel-Containers.
const MAGIE: &[u8; 8] = b"RPL1\0\0\0\0";

/// FNV-1a: Grundwert und Prime (handgemacht, wie alles hier).
const FNV_GRUND: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn pruefsumme(b: &[u8]) -> u64 {
    let mut h = FNV_GRUND;
    for &byte in b {
        h ^= byte as u64;
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// Der Kopf einer Aufzeichnung: welches Spiel, in welcher Takt rate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kopf {
    pub spiel: String,
    pub tick_rate: u32,
}

/// Fehler beim Backen oder Lesen einer Aufzeichnung.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayError {
    /// Die Folge endet mitten im Feld.
    Kurz,
    /// Der Anfang ist nicht `RPL1`.
    Magie,
    /// Die Prüfsumme deckt sich nicht mit dem Inhalt.
    Summe,
    /// Ein Feld verspricht mehr, als die Folge hat.
    Bomb,
    /// Derselbe Spieler schickt zweimal denselben Takt — die
    /// Wahrheitstafel wäre mehrdeutig.
    Doppelt { player: u64, tick: Tick },
    /// Eine Eingabe trägt Takt Null — Aufzeichnungen beginnen bei 1.
    TaktNull,
    /// Der Eingabe-Schwanz ist zerrüttet.
    Eingabe(InputError),
}

/// Eine Aufzeichnung backen: Kopf plus Eingabe-Strom plus Prüfsumme.
/// Deterministisch — dieselbe Menge backt bitgleiche Bytes.
pub fn backen(kopf: &Kopf, eingaben: &[Input]) -> Result<Vec<u8>, ReplayError> {
    let mut sortiert: Vec<&Input> = eingaben.iter().collect();
    sortiert.sort_by(|a, b| a.player.cmp(&b.player).then(a.tick.cmp(&b.tick)));
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(MAGIE);
    crate::varint::append(&mut out, kopf.spiel.len() as u64);
    out.extend_from_slice(kopf.spiel.as_bytes());
    crate::varint::append(&mut out, u64::from(kopf.tick_rate));
    crate::varint::append(&mut out, sortiert.len() as u64);
    let mut vorher: Option<(u64, Tick)> = None;
    for e in sortiert {
        if e.tick == 0 {
            return Err(ReplayError::TaktNull);
        }
        let kante = (e.player, e.tick);
        if vorher == Some(kante) {
            return Err(ReplayError::Doppelt {
                player: e.player,
                tick: e.tick,
            });
        }
        vorher = Some(kante);
        crate::varint::append(&mut out, e.player);
        crate::varint::append(&mut out, e.tick);
        crate::varint::append(&mut out, e.bits.len() as u64);
        out.extend_from_slice(&e.bits);
    }
    let summe = pruefsumme(&out);
    out.extend_from_slice(&summe.to_le_bytes());
    Ok(out)
}

/// Eine Aufzeichnung lesen: beide Enden streng, die Prüfsumme zuerst.
pub fn lesen(b: &[u8]) -> Result<(Kopf, Vec<Input>), ReplayError> {
    if b.len() < MAGIE.len() + 8 + 1 {
        return Err(ReplayError::Kurz);
    }
    if &b[..MAGIE.len()] != MAGIE {
        return Err(ReplayError::Magie);
    }
    let (rest, summe) = b.split_at(b.len() - 8);
    if u64::from_le_bytes(summe.try_into().expect("8 Bytes wie geschnitten")) != pruefsumme(rest) {
        return Err(ReplayError::Summe);
    }
    let mut pos = MAGIE.len();
    let lese = |pos: &mut usize| -> Result<u64, ReplayError> {
        match crate::varint::read(&rest[*pos..]) {
            crate::varint::ReadVarint::Value { value, used } => {
                *pos += used;
                Ok(value)
            }
            _ => Err(ReplayError::Kurz),
        }
    };
    let name_len = lese(&mut pos)? as usize;
    if name_len > rest.len() - pos {
        return Err(ReplayError::Bomb);
    }
    let spiel =
        String::from_utf8(rest[pos..pos + name_len].to_vec()).map_err(|_| ReplayError::Bomb)?;
    pos += name_len;
    let tick_rate_u = lese(&mut pos)?;
    if tick_rate_u > u64::from(u32::MAX) {
        return Err(ReplayError::Bomb);
    }
    let tick_rate = tick_rate_u as u32;
    // Der Rest bis zur Prüfsumme gehört dem Eingabe-Strom.
    let eingaben = crate::rollback::decode_inputs(&rest[pos..]).map_err(ReplayError::Eingabe)?;
    let mut gesehen: Vec<(u64, Tick)> = Vec::new();
    for e in &eingaben {
        if e.tick == 0 {
            return Err(ReplayError::TaktNull);
        }
        let kante = (e.player, e.tick);
        if gesehen.last() == Some(&kante) {
            return Err(ReplayError::Doppelt {
                player: e.player,
                tick: e.tick,
            });
        }
        gesehen.push(kante);
    }
    Ok((Kopf { spiel, tick_rate }, eingaben))
}

/// Eine Eingabe-Folge taktrein durch einen Lauf schieben: je Takt
/// erst alle Eingaben notieren, dann schreiten — pünktlich wie beim
/// Gastgeber. Eingaben auf oder unter dem jetzigen Takt des Laufes
/// fallen still hinaus (der Lauf ist dort bereits vorüber); der
/// Rückgabe-Wert sagt, wie viele Takte geschritten wurden.
pub fn fahren<Z, F>(lauf: &mut Replica<Z, F>, eingaben: &[Input]) -> Tick
where
    Z: Clone + PartialEq,
    F: FnMut(Tick, &[Input], &Z) -> Z,
{
    let spitze = eingaben.iter().map(|e| e.tick).max().unwrap_or(0);
    if spitze <= lauf.tick() {
        return 0;
    }
    let mut sortiert: Vec<&Input> = eingaben.iter().collect();
    sortiert.sort_by(|a, b| a.tick.cmp(&b.tick).then(a.player.cmp(&b.player)));
    let mut i = 0usize;
    let von = lauf.tick();
    for t in von + 1..=spitze {
        while i < sortiert.len() && sortiert[i].tick <= t {
            if sortiert[i].tick == t {
                lauf.note(sortiert[i].clone());
            }
            i += 1;
        }
        lauf.advance();
    }
    spitze - von
}
