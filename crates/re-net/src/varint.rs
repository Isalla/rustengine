//! Vorzeichenlose LEB128-Varints — der Spiegel von Go's
//! `encoding/binary.{PutUvarint,Uvarint}`. Die Leitung (docs/netcode.md §1)
//! kodiert alle Ganzzahlen so; die Paritäts-Tore vergleichen Byte für Byte
//! mit dem Go-Dienst, darum muss auch die Ablehnung präparierter Zahlen
//! (Überlauf, Abschneiden) übereinstimmen.

/// Höchstens 10 Bytes dürfen eine `u64` füllen (7 Bit je Byte, 64/7 → 10).
const MAX_BYTES: usize = 10;

/// Hängt `v` als Varint an `out` an (Go: `PutUvarint`).
pub fn append(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut byte = (v & 0x7f) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if v == 0 {
            return;
        }
    }
}

/// Liest einen Varint ab `buf` und gibt (wert, verbrauchte Bytes) zurück.
/// Wie Go's `Uvarint` unterscheidet der Decoder drei Fälle:
/// * zu kurz / abgeschnitten → [`ReadVarint::NeedMore`]
/// * Überlauf (Fortsetzung übers 10. Byte oder Hochbit > 1) → [`ReadVarint::Overflow`]
/// * Erfolg → [`ReadVarint::Value`]
pub fn read(buf: &[u8]) -> ReadVarint {
    let mut result: u64 = 0;
    let mut shift = 0u32;
    for (i, &byte) in buf.iter().enumerate() {
        if i == MAX_BYTES - 1 {
            // Zehntes Byte: darf nur noch 0 oder 1 als Wert tragen —
            // jedes Fortsetzungs- oder Hochbit darüber wäre u64-Überlauf
            // (Go liefert hier ein negatives n).
            if byte > 1 {
                return ReadVarint::Overflow;
            }
            return ReadVarint::Value {
                value: result | ((byte as u64) << 63),
                used: MAX_BYTES,
            };
        }
        if byte < 0x80 {
            result |= (byte as u64) << shift;
            return ReadVarint::Value {
                value: result,
                used: i + 1,
            };
        }
        result |= ((byte & 0x7f) as u64) << shift;
        shift += 7;
    }
    ReadVarint::NeedMore
}

/// Ergebnis eines Varint-Leseversuchs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadVarint {
    /// Erfolg: Wert und verbrauchte Bytes.
    Value { value: u64, used: usize },
    /// Datagramm/Puffer reicht nicht für den vollständigen Varint.
    NeedMore,
    /// Varint füllt keine `u64` (Go liefert hier ein negatives `n`).
    Overflow,
}

impl ReadVarint {
    /// Erfolgspfad als `Option`, Fehlerpfade als `None`.
    pub fn value(self) -> Option<u64> {
        match self {
            ReadVarint::Value { value, .. } => Some(value),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(v: u64) -> Vec<u8> {
        let mut out = Vec::new();
        append(&mut out, v);
        out
    }

    #[test]
    fn goldene_variants_wie_go() {
        assert_eq!(round(0), [0x00]);
        assert_eq!(round(1), [0x01]);
        assert_eq!(round(42), [0x2a]);
        assert_eq!(round(127), [0x7f]);
        assert_eq!(round(128), [0x80, 0x01]);
        assert_eq!(round(300), [0xac, 0x02]);
        assert_eq!(
            round(u64::MAX),
            [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]
        );
    }

    #[test]
    fn rundlese_alle_randwerte() {
        for v in [0u64, 1, 127, 128, 16383, 16384, u32::MAX as u64, u64::MAX] {
            let b = round(v);
            assert_eq!(
                read(&b),
                ReadVarint::Value {
                    value: v,
                    used: b.len()
                },
                "wert {v}"
            );
        }
    }

    #[test]
    fn abschneiden_ist_needmore() {
        // Fortsetzung gesetzt, aber kein Endbyte → NeedMore.
        assert_eq!(read(&[0x80]), ReadVarint::NeedMore);
        assert_eq!(read(&[]), ReadVarint::NeedMore);
    }

    #[test]
    fn ueberlauf_wie_go() {
        // 10 Fortsetzungsbytes: zu lang für eine u64 (Go: negatives n).
        assert_eq!(read(&[0x80; 10]), ReadVarint::Overflow);
        // 0x01 am 64. Bit-Slot ist noch u64::MAX, 0x02 nicht mehr.
        let mut ok = vec![0xff; 9];
        ok.push(0x01);
        assert_eq!(
            read(&ok),
            ReadVarint::Value {
                value: u64::MAX,
                used: 10
            }
        );
        let mut bad = vec![0xff; 9];
        bad.push(0x02);
        assert_eq!(read(&bad), ReadVarint::Overflow);
    }

    #[test]
    fn fuehrende_bytes_bleiben_unangetastet() {
        // read liest nur den Varint, der Rest gehört dem Rahmen-Leser.
        let mut b = round(300);
        b.extend_from_slice(b"rest");
        match read(&b) {
            ReadVarint::Value { value: 300, used } => assert_eq!(&b[used..], b"rest"),
            other => panic!("erwartet wert 300, bekam {other:?}"),
        }
    }
}
