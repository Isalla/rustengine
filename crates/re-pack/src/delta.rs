//! M24 Kiste 5 — das Binär-Delta: was sich in einer großen Datei
//! geändert hat, statt der ganzen Datei bewegen (bsdiff-artig).
//!
//! Die Kette aus den Kisten 1 bis 4 denkt in Dateien: die Manifest-Diff
//! meldet `geaendert`, und der Launcher holt die *ganze* neue Datei.
//! Bei einem Mesh-Blob von mehreren Megabytes, in dem ein einziger
//! Satz Vertexdaten umgezogen wurde, ist das Körnung zu grob — dieser
//! Satz misst es ( [`messen`] ) und baut den feineren Weg.
//!
//! Das Format **RDIF1** (docs/packagefs.md) legt drei Ströme ab:
//!
//! - einen **Kontroll-Strom** aus Anweisungen — `Kopie(laenge, offset)`
//!   über einen Treffer in der alten Datei oder `Literal(laenge)` aus
//!   dem Daten-Strom, LEB128-Zahlen, kleinstmöglich;
//! - einen **Daten-Strom**: die Literal-Bytes und je Kopierlauf die
//!   *Differenz* der Bytes zur alten Datei — unveränderte Runs werden
//!   zu lauter Nullen;
//! - beide Ströme laufen durch zstd (Stufe 3, Single-Thread), der Kopf
//!   trägt SHA-256 von Basis *und* Ziel.
//!
//! Die Treffersuche ist bsdiffs Geist, ohne seine Buchführung: eine
//! Suffix-Tafel der alten Datei (Präfix-Verdopplung mit stabilen
//! Zähl-Sortierungen, ohne Datenvergleich aufgelöste Gleichstände —
//! also deterministisch), Binärsuche mit dem besten angetroffenen
//! Anlauf, gierige Deckung des Ziels. Kein Transzendente, kein
//! Zeitstempel, kein Zufall: derselbe Input backt bitgleiches Delta.
//!
//! [`anwende`] prüft beide Enden — die Basis muss zum Delta passen und
//! das Ergebnis seine versprochene Summe haben. Ein Delta auf falscher
//! Basis oder ein beschädigtes Delta ist ein Fehler, nie ein halbes
//! Bild.

use anyhow::{bail, Context, Result};

/// Magie am Dateianfang — der RDIF1-Behälter (docs/packagefs.md).
pub const MAGIC: &[u8; 8] = b"RDEL1\0\0\0";
/// Kopflänge in Bytes (fest): Magie, drei Längen, zwei SHA-256.
pub const HEAD_LEN: usize = 96;
/// Küzester Treffer, der als Kopierlauf gilt — kürzeres lohnt die
/// Anweisung nicht und wird Literal.
const MIN_TREFF: usize = 16;

// ---------- Kopf-Legen (Haus-Idiom: to_le_bytes) ----------

fn put_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

/// LEB128-Tritt: kleinste Zahlencodierung, die je 7 Bits ein Byte gibt.
fn var(buf: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        buf.push(if v > 0 { b | 0x80 } else { b });
        if v == 0 {
            return;
        }
    }
}

/// LEB128-Tritt zurück: Wert und verbrauchte Bytes.
fn var_lese(b: &[u8]) -> Result<(usize, usize)> {
    let mut v = 0u64;
    let mut spreizung = 0u32;
    for (i, &byte) in b.iter().enumerate() {
        v |= u64::from(byte & 0x7f) << spreizung;
        if byte & 0x80 == 0 {
            return Ok((v as usize, i + 1));
        }
        spreizung += 7;
        if spreizung >= 64 {
            bail!("Varint überläuft");
        }
    }
    bail!("Varint abgeschnitten")
}

// ---------- Suffix-Tafel (Präfix-Verdopplung) ----------

/// Schlüssel des zweiten Halbsuffix-Schlüssels: Rang von `i + k`, oder 0
/// jenseits des Endes — eine echte Rangnummer ist nie die Null.
fn zweitschluessel(rang: &[u32], i: usize, k: usize, n: usize) -> u32 {
    if i + k < n {
        rang[i + k] + 1
    } else {
        0
    }
}

/// Stabile Zähl-Sortierung der Indizes nach einem Schlüssel unter
/// `anzahl.len()`. Rückwärts-Einlegen hält die Reihenfolge gleicher
/// Schlüssel — die Stabilität ist der halbe Algorithmus.
fn zahlen_sortieren(
    ein: &[u32],
    aus: &mut [u32],
    anzahl: &mut [u32],
    schluessel: &dyn Fn(usize) -> u32,
) {
    anzahl.fill(0);
    for &i in ein {
        anzahl[schluessel(i as usize) as usize] += 1;
    }
    let mut sammel = 0u32;
    for a in anzahl.iter_mut() {
        sammel += *a;
        *a = sammel;
    }
    for &i in ein.iter().rev() {
        let s = schluessel(i as usize) as usize;
        anzahl[s] -= 1;
        aus[anzahl[s] as usize] = i;
    }
}

/// Sortiert die Suffixe von `alt`: Tafelindex → Startposition.
/// Präfix-Verdopplung mit zwei stabilen Zähl-Sortierungen je Runde —
/// nur Grundrechenarten und Vertikale, kein Datenvergleich, der
/// Gleichstände auflösen müsste: gleicher Input, bitgleiche Tafel.
fn suffix_tafel(alt: &[u8]) -> Vec<u32> {
    let n = alt.len();
    let mut tafel: Vec<u32> = (0..n as u32).collect();
    if n < 2 {
        return tafel;
    }
    let mut rang: Vec<u32> = alt.iter().map(|&b| u32::from(b)).collect();
    let mut neuer_rang = vec![0u32; n];
    let mut hilfe = vec![0u32; n];
    // In der ersten Runde sind die Ränge rohe Bytes (bis 255) — das
    // Zählfeld braucht 257 Plätze; später deckt n + 1 alles.
    let mut anzahl = vec![0u32; n.max(256) + 1];
    let mut k = 1usize;
    loop {
        // Paar-Schlüssel (rang[i], rang[i+k]): erst nach dem zweiten
        // Schlüssel sortieren, dann stabil nach dem ersten — zwei
        // Zähl-Sortierungen ergeben die lexikographische Ordnung.
        zahlen_sortieren(&tafel, &mut hilfe, &mut anzahl, &|i| {
            zweitschluessel(&rang, i, k, n)
        });
        zahlen_sortieren(&hilfe, &mut tafel, &mut anzahl, &|i| rang[i] + 1);
        let mut klassen = 1u32;
        neuer_rang[tafel[0] as usize] = 0;
        for f in tafel.windows(2) {
            let (a, b) = (f[0] as usize, f[1] as usize);
            if rang[a] != rang[b]
                || zweitschluessel(&rang, a, k, n) != zweitschluessel(&rang, b, k, n)
            {
                klassen += 1;
            }
            neuer_rang[b] = klassen - 1;
        }
        std::mem::swap(&mut rang, &mut neuer_rang);
        if klassen as usize == n {
            break; // alle Ränge verschieden — die Tafel ist fertig
        }
        k = k.saturating_mul(2);
    }
    tafel
}

/// Länge des gemeinsamen Anlaufs von `alt[von..]` und `frage`.
fn anlauf(alt: &[u8], von: usize, frage: &[u8]) -> usize {
    let hoechste = (alt.len() - von).min(frage.len());
    let mut i = 0;
    while i < hoechste && alt[von + i] == frage[i] {
        i += 1;
    }
    i
}

/// Der längste Treffer der `frage` in `alt` — Binärsuche über die
/// Tafel, der beste angetroffene Anlauf gewinnt (bsdiscs `search`
/// tut dasselbe). Meldet (Start in der alten Datei, Länge).
fn treff(tafel: &[u32], alt: &[u8], frage: &[u8]) -> (usize, usize) {
    let mut best_pos = 0usize;
    let mut best_len = 0usize;
    if tafel.is_empty() || frage.is_empty() {
        return (best_pos, best_len);
    }
    let mut lo = 0i64;
    let mut hi = tafel.len() as i64 - 1;
    while lo <= hi {
        let mitte = (lo + hi) >> 1;
        let pos = tafel[mitte as usize] as usize;
        let l = anlauf(alt, pos, frage);
        if l > best_len {
            best_len = l;
            best_pos = pos;
            if best_len == frage.len() {
                break; // besser geht nicht: ganze Frage getroffen
            }
        }
        if l == frage.len() {
            hi = mitte - 1; // Suffix beginnt mit der Frage — links suchen
        } else if pos + l == alt.len() || alt[pos + l] < frage[l] {
            lo = mitte + 1; // Suffix kleiner — rechts suchen
        } else {
            hi = mitte - 1;
        }
    }
    (best_pos, best_len)
}

// ---------- Schreiber ----------

/// Backt das RDIF1-Delta von `alte` nach `neue`. Deterministisch —
/// derselbe Input backt bitgleich.
pub fn delta(alte: &[u8], neue: &[u8]) -> Result<Vec<u8>> {
    if alte.len() >= u32::MAX as usize {
        bail!(
            "Basis zu groß für das Delta (u32-Grenze): {} bytes",
            alte.len()
        );
    }
    let tafel = suffix_tafel(alte);
    let mut ctrl: Vec<u8> = Vec::new();
    let mut dat: Vec<u8> = Vec::new();
    // Gierige Deckung: längster Treffer von der Stelle ab, sonst ein
    // Byte mehr im offenen Literal. `ruhr` markiert, wo das Literal
    // anfing, das noch nicht in den Strom gelegt ist.
    let offenes_literal = |von: usize, bis: usize, ctrl: &mut Vec<u8>, dat: &mut Vec<u8>| {
        if bis > von {
            ctrl.push(0);
            var(ctrl, (bis - von) as u64);
            dat.extend_from_slice(&neue[von..bis]);
        }
    };
    let mut pos = 0usize;
    let mut ruhr = 0usize;
    while pos < neue.len() {
        let (alt_off, len) = treff(&tafel, alte, &neue[pos..]);
        if len >= MIN_TREFF {
            offenes_literal(ruhr, pos, &mut ctrl, &mut dat);
            ctrl.push(1);
            var(&mut ctrl, len as u64);
            var(&mut ctrl, alt_off as u64);
            // Der Kopierlauf trägt die *Differenz* — unveränderte Runs
            // werden zu Nullen, die der Kompressor schluckt.
            for i in 0..len {
                dat.push(neue[pos + i].wrapping_sub(alte[alt_off + i]));
            }
            pos += len;
            ruhr = pos;
        } else {
            pos += 1;
        }
    }
    offenes_literal(ruhr, neue.len(), &mut ctrl, &mut dat);
    // Beide Ströme durch zstd — dieselbe Stufe wie das Archiv.
    let ctrl_komp = zstd::encode_all(&ctrl[..], 3).context("zstd Kontroll-Strom")?;
    let dat_komp = zstd::encode_all(&dat[..], 3).context("zstd Daten-Strom")?;
    let mut head: Vec<u8> = Vec::with_capacity(HEAD_LEN);
    head.extend_from_slice(MAGIC);
    put_u64(&mut head, neue.len() as u64);
    put_u64(&mut head, ctrl_komp.len() as u64);
    put_u64(&mut head, dat_komp.len() as u64);
    head.extend_from_slice(&crate::sha_of(alte));
    head.extend_from_slice(&crate::sha_of(neue));
    debug_assert_eq!(head.len(), HEAD_LEN);
    let mut out = head;
    out.extend_from_slice(&ctrl_komp);
    out.extend_from_slice(&dat_komp);
    Ok(out)
}

// ---------- Leser ----------

/// Dekomprimiert gedeckelt — was über der Grenze landet, war gelogen.
fn entpacken(komp: &[u8], grenze: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut strom = ruzstd::decoding::StreamingDecoder::new(komp)
        .map_err(|e| anyhow::anyhow!("ruzstd: {e}"))?;
    let mut buf = Vec::new();
    loop {
        let mut fenster = [0u8; 4096];
        let n = strom
            .read(&mut fenster)
            .map_err(|e| anyhow::anyhow!("ruzstd-Lauf: {e}"))?;
        if n == 0 {
            break;
        }
        if buf.len() + n > grenze {
            bail!("Delta-Strom über der Obergrenze {grenze}");
        }
        buf.extend_from_slice(&fenster[..n]);
    }
    Ok(buf)
}

/// Wendet ein RDIF1-Delta auf die Basis an und prüft beide Enden:
/// die Basis muss zum Delta passen (SHA im Kopf), das Ergebnis muss
/// seine versprochene Summe haben. Ein Delta auf falscher Basis oder
/// ein beschädigtes Delta ist ein Fehler, nie ein halbes Bild.
pub fn anwende(alte: &[u8], d: &[u8]) -> Result<Vec<u8>> {
    if d.len() < HEAD_LEN || &d[..8] != MAGIC {
        bail!("kein RDIF1-Delta (Magie fehlt)");
    }
    let lese = |o: usize| -> u64 {
        let a: [u8; 8] = d[o..o + 8].try_into().expect("Kopf hat 96 Bytes");
        u64::from_le_bytes(a)
    };
    let neue_len = lese(8) as usize;
    let ctrl_len = lese(16) as usize;
    let dat_len = lese(24) as usize;
    let mut alte_sha = [0u8; 32];
    alte_sha.copy_from_slice(&d[32..64]);
    let mut neue_sha = [0u8; 32];
    neue_sha.copy_from_slice(&d[64..96]);
    if d.len() != HEAD_LEN + ctrl_len + dat_len {
        bail!("RDIF1-Kopf und Leib passen nicht zusammen");
    }
    if crate::sha_of(alte) != alte_sha {
        bail!("Delta gehört zu einer anderen Basis (SHA-256)");
    }
    let ctrl = entpacken(
        &d[HEAD_LEN..HEAD_LEN + ctrl_len],
        neue_len.saturating_mul(16).saturating_add(4096),
    )
    .context("Kontroll-Strom")?;
    let dat = entpacken(&d[HEAD_LEN + ctrl_len..], neue_len.saturating_add(4096))
        .context("Daten-Strom")?;
    let mut out: Vec<u8> = Vec::with_capacity(neue_len.min(64 << 20));
    let (mut c, mut t) = (0usize, 0usize);
    while c < ctrl.len() {
        let anweisung = ctrl[c];
        c += 1;
        let (len, verzehrt) = var_lese(&ctrl[c..]).context("Längen-Varint")?;
        c += verzehrt;
        let ende = match t.checked_add(len) {
            Some(e) if e <= dat.len() => e,
            _ => bail!("Daten-Strom zu kurz"),
        };
        match anweisung {
            0 => out.extend_from_slice(&dat[t..ende]),
            1 => {
                let (alt_off, verzehrt) = var_lese(&ctrl[c..]).context("Offset-Varint")?;
                c += verzehrt;
                if alt_off.checked_add(len).is_none_or(|b| b > alte.len()) {
                    bail!("Kopierlauf über die Basis hinaus");
                }
                for i in 0..len {
                    out.push(dat[t + i].wrapping_add(alte[alt_off + i]));
                }
            }
            andere => bail!("unbekannter Delta-Befehl {andere}"),
        }
        t = ende;
        if out.len() > neue_len {
            bail!("Delta verspricht mehr als die neue Länge");
        }
    }
    if out.len() != neue_len {
        bail!("Delta endet bei {} von {neue_len}", out.len());
    }
    if crate::sha_of(&out) != neue_sha {
        bail!("Ergebnis-Hash stimmt nicht (Delta beschädigt?)");
    }
    Ok(out)
}

// ---------- Messung der Datei-Körnung ----------

/// Ein Messwert der Datei-Körnung (M24 Kiste 5): was die Kette heute
/// bewegt, wenn eine Datei sich ändert, gegen was ein Delta bewegte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Messung {
    /// Bytes, die die Kette bewegt: die ganze neue Datei.
    pub datei_bytes: u64,
    /// Bytes, die das Delta bewegte (Kopf und Leib, komprimiert).
    pub delta_bytes: u64,
}

impl Messung {
    /// Der Anteil des Deltas an der Datei, in Tausendstel.
    pub fn anteil_pro_mille(&self) -> u64 {
        // Leere Datei: kein Nenner, kein Anteil.
        self.delta_bytes
            .saturating_mul(1000)
            .checked_div(self.datei_bytes)
            .unwrap_or(0)
    }
}

/// Mißt die Körnung: Delta backen und gegen die ganze Datei stellen.
pub fn messen(alte: &[u8], neue: &[u8]) -> Result<Messung> {
    let d = delta(alte, neue)?;
    Ok(Messung {
        datei_bytes: neue.len() as u64,
        delta_bytes: d.len() as u64,
    })
}
