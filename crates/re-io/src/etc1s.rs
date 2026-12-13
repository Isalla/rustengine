//! ETC1S-Decoder — Basis' kleiner Codec (DFD-Modell 163) in KTX2.
//!
//! ETC1S speichert eine Textur als Scheibenpaar je Stufe: eine Farb-
//! Scheibe (ETC1-Basisfarbe + Selektoren) und optional eine Alpha-
//! Scheibe. Beide arbeiten nicht auf rohen Blockbytes, sondern auf zwei
//! Codebüchern (Endpunkte, Selektoren) und vier Huffman-Tabellen, die
//! zusammen mit den Bildbeschreibungen im *Supercompression Group
//! Data*-Block des Containers liegen. Dieser Baustein rekonstruiert aus
//! den Bitströmen die ETC2-Blöcke (EAC-A8-Wort + ETC1-Wort je
//! 4×4-Block); die Pixel rechnet dann der fuzz-geprüfte `etc2`
//! -Pfad.
//!
//! Formatgrundlage ist das veröffentlichte ETC1S-Bitstromformat
//! (Binomial LLC, Apache-2.0); eigene Übersetzung nach dem Referenz-
//! Transcoder, Attribution siehe THIRD_PARTY_NOTICES. Bewusst nur der
//! 2D-Pfad: Video-Scheiben (P-Frames) und globale Codebücher lehnt der
//! Decoder mit klarer Meldung ab.
//!
//! Kurzüberblick über die Bitströme (alle LSB-zuerst, ein fortlaufender
//! Strom je Abschnitt — kein Deflate-Rahmen):
//!
//! * Tabellenstrom: vier Huffman-Tabellen (Endpunkt-Prädiktion,
//!   Endpunkt-Delta, Selektor, Selektor-RLE) + 13 Bit Puffergröße.
//! * Endpunktstrom: drei Farbdelta-Tabellen + Intensitätstabelle, dann
//!   je Endpunkt ein Intensitätsdelta und drei Farbdeltas (Graustufen:
//!   eines); die Delta-Tabelle wählt der Bereich des Vorsängerwerts.
//! * Selektorstrom: drei Rohbits (global/hybrid/roh — die ersten beide
//!   verboten), dann Roh- oder XOR-Delta-Codebuch.
//! * Scheibenstrom: je Block Prädiktion (links/oben/oben-links/Delta)
//!   und Selektor (Codebuch, Move-to-Front-Ring, RLE-Läufe).
//!
//! Tabellen-Kodierung: kanonische Huffman-Codes bis 16 Bit mit
//! sortierten Code-Längen (Deflate-Manier: Laufruns für Nullen und
//! Wiederholungen), schneller Nachschlageteil über 10 Bit.

use anyhow::{anyhow, bail, Result};

// ————— Bit-Leser (LSB-zuerst, Nachschub in 8-Bit-Scheiben) —————

/// Fortlaufender Bitpuffer über einem Bytespeicher. Lies über das Ende
/// hinaus, liefert der Strom Nullen — der Referenz-Decoder verhält sich
/// ebenso, damit abschneidende Dateien kontrolliert entschlüsseln statt
/// abzubrechen.
struct Bits<'a> {
    buf: &'a [u8],
    pos: usize,
    bb: u32,
    bs: u32,
}

impl<'a> Bits<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self {
            buf,
            pos: 0,
            bb: 0,
            bs: 0,
        }
    }

    /// Die untersten `n` Bits ansehen, bei Bedarf Bytes nachladen.
    fn peek(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        while self.bs < n {
            let c = self.buf.get(self.pos).copied().unwrap_or(0);
            if self.pos < self.buf.len() {
                self.pos += 1;
            }
            self.bb |= (c as u32) << self.bs;
            self.bs += 8;
        }
        self.bb & ((1u32 << n) - 1)
    }

    fn remove(&mut self, n: u32) {
        self.bb >>= n;
        self.bs -= n;
    }

    /// `n` Bits verbrauchen; mehr als 25 Bit in zwei Zügen, denn der
    /// Puffer fasst nur ein Wort.
    fn get(&mut self, n: u32) -> u32 {
        if n > 25 {
            let lo = self.peek(25);
            self.remove(25);
            let hi = self.peek(n - 25);
            self.remove(n - 25);
            return lo | (hi << 25);
        }
        let v = self.peek(n);
        self.remove(n);
        v
    }

    /// VLC im Stil des Formats: pro Chunk ein Übertrag-Bit hinter den
    /// Datenbits, LSB-zuerst.
    fn vlc(&mut self, chunk_bits: u32) -> u32 {
        let size = 1u32 << chunk_bits;
        let mask = size - 1;
        let mut v = 0u32;
        let mut ofs = 0u32;
        loop {
            let s = self.get(chunk_bits + 1);
            v |= (s & mask) << ofs;
            ofs += chunk_bits;
            if s & size == 0 {
                break;
            }
            if ofs >= 32 {
                break; // wie der Referenz-Decoder abbrechen
            }
        }
        v
    }
}

// ————— Huffman-Tabelle (kanonisch, 10-Bit-Schnellteil) —————

const FAST_BITS: u32 = 10;
const FAST_SIZE: usize = 1 << FAST_BITS;
const MAX_INTERNAL_CODE: usize = 31;
const CODELEN_TOTAL: usize = 21;
const CODE_SMALL_ZERO: i32 = 17;
const CODE_BIG_ZERO: i32 = 18;
const CODE_SMALL_REPEAT: i32 = 19;
const CODE_BIG_REPEAT: i32 = 20;

/// Reihenfolge, in der die Längen-Tabelle besetzt wird: erst die vier
/// Sonderläufe, dann die Längen aufsteigend über beide Hälften.
const SORTED_CODELEN_CODES: [u8; CODELEN_TOTAL] = [
    17, 18, 19, 20, 0, 8, 7, 9, 6, 0xA, 5, 0xB, 4, 0xC, 3, 0xD, 2, 0xE, 1, 0xF, 0x10,
];

/// Eine dekodierfertige Tabelle: `lookup` trägt Symbole als
/// `(code_len << 16) | sym` und Baumzeiger negativ; `tree` hängt die
/// langen Codes (über 10 Bit) an den Schnellteil.
struct Huff {
    sizes: Vec<u8>,
    lookup: Vec<i32>,
    tree: Vec<i32>,
}

impl Huff {
    fn empty() -> Self {
        Self {
            sizes: Vec::new(),
            lookup: Vec::new(),
            tree: Vec::new(),
        }
    }

    fn is_valid(&self) -> bool {
        !self.sizes.is_empty()
    }

    /// Kanonischer Aufbau aus Code-Längen — exakt die Regel des
    /// Referenz-Transcoders, inklusive seiner Prüfungen, die kaputte
    /// Präfixcodes abweisen.
    fn build(sizes: &[u8]) -> Option<Self> {
        if sizes.is_empty() {
            return Some(Self::empty());
        }
        let total = sizes.len();
        let mut cnt = [0u32; MAX_INTERNAL_CODE + 1];
        for &s in sizes {
            if s as usize > MAX_INTERNAL_CODE {
                return None;
            }
            cnt[s as usize] += 1;
        }
        let mut next_code = [0u32; MAX_INTERNAL_CODE + 1];
        let mut used = 0u32;
        let mut t = 0u32;
        for i in 1..MAX_INTERNAL_CODE {
            used += cnt[i];
            t = t.wrapping_add(cnt[i]).wrapping_mul(2);
            next_code[i + 1] = t;
        }
        if t != (1u32 << 31) && used != 1 {
            return None;
        }

        let mut ct = Self {
            sizes: sizes.to_vec(),
            lookup: vec![0; FAST_SIZE],
            tree: vec![0; total * 2],
        };
        let mut tree_next = -1i32;
        for (sym_index, &cs) in sizes.iter().enumerate() {
            let code_size = cs as u32;
            if code_size == 0 {
                continue;
            }
            let mut cur_code = next_code[code_size as usize];
            next_code[code_size as usize] += 1;
            // Code Bit-für-Bit wenden, damit der Schnellteil mit dem
            // LSB-Bitpuffer direkt nachschlagen kann.
            let mut rev = 0u32;
            let mut l = code_size;
            while l > 0 {
                rev = (rev << 1) | (cur_code & 1);
                cur_code >>= 1;
                l -= 1;
            }
            if code_size <= FAST_BITS {
                let k = ((code_size << 16) | sym_index as u32) as i32;
                let mut idx = rev as usize;
                while idx < FAST_SIZE {
                    if ct.lookup[idx] != 0 {
                        return None; // kein gültiger Präfixcode
                    }
                    ct.lookup[idx] = k;
                    idx += 1usize << code_size;
                }
                continue;
            }
            let mut tree_cur = ct.lookup[(rev as usize) & (FAST_SIZE - 1)];
            if tree_cur == 0 {
                ct.lookup[(rev as usize) & (FAST_SIZE - 1)] = tree_next;
                tree_cur = tree_next;
                tree_next -= 2;
            }
            if tree_cur >= 0 {
                return None;
            }
            let mut rev2 = rev >> (FAST_BITS - 1);
            let mut j = code_size;
            while j > FAST_BITS + 1 {
                rev2 >>= 1;
                tree_cur -= (rev2 & 1) as i32;
                let idx = (-tree_cur - 1) as usize;
                if idx >= ct.tree.len() {
                    ct.tree.resize(idx + 1, 0);
                }
                if ct.tree[idx] == 0 {
                    ct.tree[idx] = tree_next;
                    tree_cur = tree_next;
                    tree_next -= 2;
                } else {
                    tree_cur = ct.tree[idx];
                    if tree_cur >= 0 {
                        return None;
                    }
                }
                j -= 1;
            }
            rev2 >>= 1;
            tree_cur -= (rev2 & 1) as i32;
            let idx = (-tree_cur - 1) as usize;
            if idx >= ct.tree.len() {
                ct.tree.resize(idx + 1, 0);
            }
            if ct.tree[idx] != 0 {
                return None;
            }
            ct.tree[idx] = sym_index as i32;
        }
        Some(ct)
    }
}

impl Bits<'_> {
    /// Ein Symbol dekodieren. Der Puffer hält beim Eintritt mindestens
    /// 16 Bit und die längsten gültigen Codes sind 16 Bit kurz; leere
    /// Tabellen liefern 0 (der Referenz-Decoder liest in ihr ebenfalls
    /// nur Nullen).
    fn decode_huff(&mut self, ct: &Huff) -> u32 {
        if ct.lookup.is_empty() {
            return 0;
        }
        while self.bs < 16 {
            let c = self.buf.get(self.pos).copied().unwrap_or(0);
            if self.pos < self.buf.len() {
                self.pos += 1;
            }
            self.bb |= (c as u32) << self.bs;
            self.bs += 8;
        }
        let mut sym = ct.lookup[(self.bb & (FAST_SIZE as u32 - 1)) as usize];
        if sym >= 0 {
            let code_len = (sym >> 16) as u32;
            self.remove(code_len);
            return (sym & 0xFFFF) as u32;
        }
        let mut len = FAST_BITS;
        while sym < 0 {
            let bit = ((self.bb >> len) & 1) as usize;
            len += 1;
            sym = ct.tree[(-sym - 1) as usize + bit];
        }
        self.remove(len);
        (sym & 0xFFFF) as u32
    }

    /// Eine Huffman-Tabelle aus dem Strom lesen: 14 Bit Symbolzahl,
    /// 5 Bit Größe der Längen-Tabelle, je 3 Bit Länge, dann die
    /// sortierten Längen inklusive Laufruns.
    fn read_table(&mut self) -> Result<Huff> {
        let total_used = self.get(14) as usize;
        if total_used == 0 {
            return Ok(Huff::empty());
        }
        let num_clc = self.get(5) as usize;
        if !(1..=CODELEN_TOTAL).contains(&num_clc) {
            bail!("etc1s: unzulässige Größe der Längen-Tabelle");
        }
        let mut clc_sizes = [0u8; CODELEN_TOTAL];
        for i in 0..num_clc {
            clc_sizes[SORTED_CODELEN_CODES[i] as usize] = self.get(3) as u8;
        }
        let code_len_table = Huff::build(&clc_sizes)
            .filter(|t| t.is_valid())
            .ok_or_else(|| anyhow!("etc1s: kaputte Längen-Tabelle"))?;

        let mut code_sizes = vec![0u8; total_used];
        let mut cur = 0usize;
        while cur < total_used {
            let c = self.decode_huff(&code_len_table) as i32;
            if c <= 16 {
                code_sizes[cur] = c as u8;
                cur += 1;
            } else if c == CODE_SMALL_ZERO {
                cur += self.get(3) as usize + 3;
            } else if c == CODE_BIG_ZERO {
                cur += self.get(7) as usize + 11;
            } else if c == CODE_SMALL_REPEAT || c == CODE_BIG_REPEAT {
                if cur == 0 {
                    bail!("etc1s: Wiederholung ohne Vorsänger");
                }
                let extra = if c == CODE_SMALL_REPEAT { 2 } else { 7 };
                let min = if c == CODE_SMALL_REPEAT { 3 } else { 7 };
                let mut l = self.get(extra) as usize + min;
                let prev = code_sizes[cur - 1];
                if prev == 0 {
                    bail!("etc1s: Wiederholung einer Null-Länge");
                }
                loop {
                    if cur >= total_used {
                        bail!("etc1s: Laufrun über Tabellenende");
                    }
                    code_sizes[cur] = prev;
                    cur += 1;
                    l -= 1;
                    if l == 0 {
                        break;
                    }
                }
            } else {
                bail!("etc1s: unzulässiges Längen-Symbol {c}");
            }
        }
        if cur != total_used {
            bail!("etc1s: Tabelle füllt Symbolzahl nicht exakt");
        }
        Huff::build(&code_sizes).ok_or_else(|| anyhow!("etc1s: kaputte Huffman-Tabelle"))
    }
}

// ————— Codebücher —————

/// Ein Endpunkt: Basisfarbe mit 5 Bit je Kanal plus Intensitäts-
/// Tabellenindex — beide Teilblöcke teilen ihn, ETC1S schreibt nie
/// verschiedene.
#[derive(Clone, Copy)]
struct Endpoint {
    color5: [u8; 3],
    inten5: u8,
}

/// Ein Selektor: je vier Bildpunkte einer Zeile zwei Bit Farbe, dazu
/// die ETC1-Rohbytes (Spalten Hauptteil der Blockbytes) und die
/// Spanne, die der EAC-Umrechner braucht.
#[derive(Clone, Copy)]
struct Selector {
    rows: [u8; 4],
    bytes: [u8; 4],
    lo: u8,
    hi: u8,
}

/// Farbwert-Index → ETC1-Rohcode (Reihenfolge der Modifikatoren).
const SELECTOR_INDEX_TO_ETC1: [u8; 4] = [3, 2, 0, 1];

impl Selector {
    fn set_selector(&mut self, x: usize, y: usize, val: u32) {
        self.rows[y] &= !(3u8 << (x * 2));
        self.rows[y] |= (val as u8) << (x * 2);
        let bit = x * 4 + y;
        let byte_i = 3 - (bit >> 3);
        let bit_o = bit & 7;
        let etc1v = SELECTOR_INDEX_TO_ETC1[val as usize & 3];
        self.bytes[byte_i] |= (etc1v & 1) << bit_o;
        self.bytes[byte_i - 2] |= ((etc1v >> 1) & 1) << bit_o;
    }

    fn init_flags(&mut self) {
        self.lo = 3;
        self.hi = 0;
        for y in 0..4usize {
            for x in 0..4usize {
                let s = (self.rows[y] >> (x * 2)) & 3;
                if s < self.lo {
                    self.lo = s;
                }
                if s > self.hi {
                    self.hi = s;
                }
            }
        }
    }
}

// ————— Tabellenstrom —————

const ENDPOINT_PRED_TOTAL: u32 = 4 * 4 * 4 * 4 + 1; // 257
const ENDPOINT_PRED_REPEAT: u32 = ENDPOINT_PRED_TOTAL - 1; // 256
const ENDPOINT_PRED_MIN_REPEAT: u32 = 3;
const SELECTOR_RLE_THRESH: u32 = 3;
const SELECTOR_RLE_LAST: u32 = 63; // 2^6 − 1

/// Die vier Tabellen des Scheibenstroms plus die Größe des
/// Vorsänger-Rings.
struct Tables {
    ep_pred: Huff,
    delta_ep: Huff,
    sel: Huff,
    sel_rle: Huff,
    hist_size: usize,
}

fn decode_table_checked(bits: &mut Bits, what: &str) -> Result<Huff> {
    let t = bits.read_table()?;
    if !t.is_valid() {
        bail!("etc1s: {what} fehlt");
    }
    Ok(t)
}

fn decode_tables(data: &[u8]) -> Result<Tables> {
    let mut bits = Bits::new(data);
    let ep_pred = decode_table_checked(&mut bits, "Endpunkt-Prädiktionstabelle")?;
    let delta_ep = decode_table_checked(&mut bits, "Endpunkt-Delta-Tabelle")?;
    let sel = decode_table_checked(&mut bits, "Selektor-Tabelle")?;
    let sel_rle = decode_table_checked(&mut bits, "Selektor-RLE-Tabelle")?;
    let hist_size = bits.get(13) as usize;
    if hist_size == 0 {
        bail!("etc1s: Vorsänger-Puffergröße Null");
    }
    Ok(Tables {
        ep_pred,
        delta_ep,
        sel,
        sel_rle,
        hist_size,
    })
}

// ————— Codebuchströme —————

/// Farb-Delta-Bereichsgrenzen: Vorsänger ≤ 9 → Modell 0, ≤ 21 → 1, sonst 2.
const COLOR5_PAL0_PREV_HI: u32 = 9;
const COLOR5_PAL1_PREV_HI: u32 = 21;

fn decode_palettes(
    ep_data: &[u8],
    num_endpoints: usize,
    sel_data: &[u8],
    num_selectors: usize,
) -> Result<(Vec<Endpoint>, Vec<Selector>)> {
    // — Endpunkte: drei Farbdelta-Modelle plus Intensität —
    let mut bits = Bits::new(ep_data);
    let cm0 = bits.read_table()?;
    let cm1 = bits.read_table()?;
    let cm2 = bits.read_table()?;
    let im = bits.read_table()?;
    let grayscale = bits.get(1) != 0;

    let mut endpoints = vec![
        Endpoint {
            color5: [16, 16, 16],
            inten5: 0
        };
        num_endpoints
    ];
    let mut prev = [16u32; 3];
    let mut prev_inten = 0u32;
    for ep in endpoints.iter_mut() {
        let d = bits.decode_huff(&im);
        ep.inten5 = ((d + prev_inten) & 7) as u8;
        prev_inten = ep.inten5 as u32;
        let nch = if grayscale { 1 } else { 3 };
        for (prev_c, color) in prev.iter_mut().zip(ep.color5.iter_mut()).take(nch) {
            let delta = if *prev_c <= COLOR5_PAL0_PREV_HI {
                bits.decode_huff(&cm0)
            } else if *prev_c <= COLOR5_PAL1_PREV_HI {
                bits.decode_huff(&cm1)
            } else {
                bits.decode_huff(&cm2)
            };
            let v = (*prev_c + delta) & 31;
            *color = v as u8;
            *prev_c = v;
        }
        if grayscale {
            ep.color5[1] = ep.color5[0];
            ep.color5[2] = ep.color5[0];
        }
    }

    // — Selektoren: Roh-, XOR-Delta- oder verbotene globale Kodierung —
    let mut bits = Bits::new(sel_data);
    if bits.get(1) == 1 {
        bail!("etc1s: globales Selektor-Codebuch nicht unterstützt");
    }
    if bits.get(1) == 1 {
        bail!("etc1s: gemischtes Selektor-Codebuch nicht unterstützt");
    }
    let mut selectors = vec![
        Selector {
            rows: [0; 4],
            bytes: [0; 4],
            lo: 0,
            hi: 0
        };
        num_selectors
    ];
    if bits.get(1) == 1 {
        for sel in selectors.iter_mut() {
            for j in 0..4usize {
                let byte = bits.get(8) as u8;
                for k in 0..4usize {
                    sel.set_selector(k, j, ((byte >> (k * 2)) & 3) as u32);
                }
            }
            sel.init_flags();
        }
    } else {
        let model = bits.read_table()?;
        if num_selectors > 1 && !model.is_valid() {
            bail!("etc1s: Selektor-Tabelle fehlt");
        }
        let mut prev_bytes = [0u8; 4];
        for (i, sel) in selectors.iter_mut().enumerate() {
            for (j, prev_b) in prev_bytes.iter_mut().enumerate() {
                let cur = if i == 0 {
                    let raw = bits.get(8) as u8;
                    *prev_b = raw;
                    raw
                } else {
                    let d = bits.decode_huff(&model) as u8;
                    let c = d ^ *prev_b;
                    *prev_b = c;
                    c
                };
                for k in 0..4usize {
                    sel.set_selector(k, j, ((cur >> (k * 2)) & 3) as u32);
                }
            }
            sel.init_flags();
        }
    }
    Ok((endpoints, selectors))
}

// ————— Scheibe → ETC2-Blöcke —————

/// Move-to-Front-Vorsänger, exakt die Ringvariante des Referenz-
/// Transcoders (Tausch gegen die halbe Position — sie ist das Format).
struct Ring {
    v: Vec<u32>,
    rover: usize,
}

impl Ring {
    fn new(n: usize) -> Self {
        Self {
            v: vec![0; n],
            rover: n / 2,
        }
    }

    fn add(&mut self, value: u32) {
        self.v[self.rover] = value;
        self.rover += 1;
        if self.rover == self.v.len() {
            self.rover = self.v.len() / 2;
        }
    }

    fn use_at(&mut self, i: usize) {
        if i != 0 {
            self.v.swap(i / 2, i);
        }
    }
}

/// Intransparenter Alpha-Block (EAC-A8): Basis 255, Tabelle 13,
/// Multiplikator 1, alle Selektoren auf Wert 4.
const OPAQUE_A8: [u8; 8] = [0xFF, 0x1D, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24];

/// ETC1-Intensitätsmodifikatoren (Spezifikation C.2.1).
const INTEN: [[i32; 4]; 8] = [
    [-8, -2, 2, 8],
    [-17, -5, 5, 17],
    [-29, -9, 9, 29],
    [-42, -13, 13, 42],
    [-60, -18, 18, 60],
    [-80, -24, 24, 80],
    [-106, -33, 33, 106],
    [-183, -47, 47, 183],
];

fn c8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Umrechnung ETC1 → EAC-A8 nach der Referenztabelle:
/// Index `(Basisfarbe, Intensität)` mal Selektor-Spanne; gepackt als
/// `(trans << 16) | (table_mul << 8) | base`.
fn a8_entry(base5_r: u8, inten: u8, lo: u8, hi: u8) -> (u8, u8, u8, u16) {
    let range = match (lo, hi) {
        (0, 3) => 0usize,
        (1, 3) => 1,
        (0, 2) => 2,
        (1, 2) => 3,
        _ => 0,
    };
    let e = ETC1_G_TO_ETC2_A8[(base5_r as usize + inten as usize * 32) * 4 + range];
    let base = (e & 0xFF) as u8;
    let tm = ((e >> 8) & 0xFF) as u8;
    (base, tm >> 4, tm & 15, (e >> 16) as u16)
}

/// Alpha-Wort (8 Byte) eines Blocks aus Endpunkt + Selektor bauen.
fn eac_a8_word(ep: &Endpoint, sel: &Selector) -> [u8; 8] {
    let mut w = [0u8; 8];
    if sel.lo == sel.hi {
        // Konstanter Block: Basis aus Farbe × Modifikator, Tabelle 13,
        // Multiplikator 1, alle Selektoren auf 4.
        let b = ep.color5[0] as i32;
        let br = (b << 3) | (b >> 2);
        w[0] = c8(br + INTEN[ep.inten5 as usize][sel.lo as usize & 3]);
        w[1] = 13 | (1 << 4);
        w[2..8].copy_from_slice(&OPAQUE_A8[2..8]);
        return w;
    }
    let (base, table, mult, trans) = a8_entry(ep.color5[0], ep.inten5, sel.lo, sel.hi);
    w[0] = base;
    // Wort byte 1: Multiplikator hoch, Tabelle niedrig — wie die
    // Referenz-Blockstruktur sie ablegt (Konstantpfad: 0x1D = Multi 1,
    // Tabelle 13).
    w[1] = (mult << 4) | table;
    let mut bits = 0u64;
    for y in 0..4usize {
        for x in 0..4usize {
            let s = (sel.rows[y] >> (x * 2)) & 3;
            let ds = ((trans >> (s * 3)) & 7) as u64;
            bits |= ds << (45 - (y + x * 4) as u64 * 3);
        }
    }
    w[2..8].copy_from_slice(&bits.to_be_bytes()[2..8]);
    w
}

/// Farb-Wort (8 Byte) eines Blocks: ETC1 differenziell mit gleicher
/// Intensitätstabelle in beiden Teilblöcken, Flip aus.
fn etc1_word(ep: &Endpoint, sel: &Selector) -> [u8; 8] {
    let (r, g, b) = (
        ep.color5[0] as u64,
        ep.color5[1] as u64,
        ep.color5[2] as u64,
    );
    let inten = ep.inten5 as u64;
    let color = (r << 59) | (g << 51) | (b << 43) | (inten << 37) | (inten << 34) | (1 << 33);
    let mut w = color.to_be_bytes();
    w[4..8].copy_from_slice(&sel.bytes);
    w
}

/// Vorsänger-Zelle eines Blocks (Prädiktionsbits + Endpunktindex).
#[derive(Clone, Copy)]
struct PredCell {
    pred_bits: u8,
    ep_index: u16,
}

/// Eine Scheibe (Farb- oder Alpha-Strom) in Blöcke übersetzen.
/// `write_a8` entscheidet, ob das Alpha-Wort (vorne) oder das
/// Farb-Wort (hinten) der 16-Byte-Blöcke beschrieben wird; die
/// Blockzahl kommt — wie im Containerpfad des Referenz-Transcoders —
/// aus den Bildmaßen, nicht aus einem Scheibenkopf.
fn transcode_slice(
    bits_in: &[u8],
    blocks: &mut [u8],
    bx: usize,
    by: usize,
    write_a8: bool,
    state: &Etc1s,
) -> Result<()> {
    let tables = &state.tables;
    let endpoints = &state.endpoints;
    let selectors = &state.selectors;
    if endpoints.is_empty() || selectors.is_empty() {
        bail!("etc1s: Codebücher nicht entfaltet");
    }
    let total_blocks = bx * by;
    let mut bits = Bits::new(bits_in);
    let mut ring = Ring::new(tables.hist_size);
    let mut rle_count = 0u32;
    let mut preds = [
        vec![
            PredCell {
                pred_bits: 0,
                ep_index: 0
            };
            bx
        ],
        vec![
            PredCell {
                pred_bits: 0,
                ep_index: 0
            };
            bx
        ],
    ];

    let rle_sym = (selectors.len() + tables.hist_size) as u32;
    let mut cur_pred_bits = 0u32;
    let mut prev_pred_sym = 0u32;
    let mut repeat = 0u32;
    let mut prev_ep = 0u32;

    for y in 0..by {
        let arr = y & 1;
        for x in 0..bx {
            // Prädiktion: je 2×2-Blockgruppe einmal entschlüsselt.
            if x & 1 == 0 {
                if y & 1 == 0 {
                    if repeat > 0 {
                        repeat -= 1;
                        cur_pred_bits = prev_pred_sym;
                    } else {
                        cur_pred_bits = bits.decode_huff(&tables.ep_pred);
                        if cur_pred_bits == ENDPOINT_PRED_REPEAT {
                            repeat = bits.vlc(4) + ENDPOINT_PRED_MIN_REPEAT - 1;
                            cur_pred_bits = prev_pred_sym;
                        } else {
                            prev_pred_sym = cur_pred_bits;
                        }
                    }
                    preds[arr ^ 1][x].pred_bits = (cur_pred_bits >> 4) as u8;
                } else {
                    cur_pred_bits = preds[arr][x].pred_bits as u32;
                }
            }

            let pred = cur_pred_bits & 3;
            cur_pred_bits >>= 2;
            let ep_index = match pred {
                0 => {
                    if x == 0 {
                        bail!("etc1s: Prädiktion links am Rand (Datei fehlerhaft)");
                    }
                    prev_ep
                }
                1 => {
                    if y == 0 {
                        bail!("etc1s: Prädiktion oben in oberster Zeile");
                    }
                    preds[arr ^ 1][x].ep_index as u32
                }
                2 => {
                    if x == 0 || y == 0 {
                        bail!("etc1s: Prädiktion oben-links am Rand");
                    }
                    preds[arr ^ 1][x - 1].ep_index as u32
                }
                _ => {
                    let d = bits.decode_huff(&tables.delta_ep);
                    let mut v = d + prev_ep;
                    if v as usize >= endpoints.len() {
                        v -= endpoints.len() as u32;
                    }
                    v
                }
            };
            preds[arr][x].ep_index = ep_index as u16;
            prev_ep = ep_index;

            // Selektor: Codebuch, Vorsänger-Ring oder RLE-Folge.
            let mut sel_index;
            if rle_count > 0 {
                rle_count -= 1;
                sel_index = selectors.len();
            } else {
                let s = bits.decode_huff(&tables.sel);
                if s == rle_sym {
                    let run = bits.decode_huff(&tables.sel_rle);
                    rle_count = if run == SELECTOR_RLE_LAST {
                        bits.vlc(7) + SELECTOR_RLE_THRESH
                    } else {
                        run + SELECTOR_RLE_THRESH
                    };
                    if rle_count as usize > total_blocks {
                        bail!("etc1s: Selektor-Lauf länger als die Scheibe");
                    }
                    sel_index = selectors.len();
                    rle_count -= 1;
                } else {
                    sel_index = s as usize;
                }
            }
            if sel_index >= selectors.len() {
                let h = sel_index - selectors.len();
                if h >= ring.v.len() {
                    bail!("etc1s: Vorsänger-Index außerhalb des Puffers");
                }
                sel_index = ring.v[h] as usize;
                if h != 0 {
                    ring.use_at(h);
                }
            } else if tables.hist_size > 0 {
                ring.add(sel_index as u32);
            }

            if ep_index as usize >= endpoints.len() || sel_index >= selectors.len() {
                bail!("etc1s: Codebuch-Index außerhalb (Datei fehlerhaft)");
            }
            let ep = &endpoints[ep_index as usize];
            let sel = &selectors[sel_index];
            let o = (y * bx + x) * 16;
            if write_a8 {
                blocks[o..o + 8].copy_from_slice(&eac_a8_word(ep, sel));
            } else {
                blocks[o + 8..o + 16].copy_from_slice(&etc1_word(ep, sel));
            }
        }
    }
    Ok(())
}

// ————— Container-Fenster —————

/// Ein Bildeintrag aus dem ETC1S-Global-Datenblock: Scheibenlagen
/// relativ zum Anfang der jeweiligen Stufe. Die Reihenfolge der
/// Einträge folgt dem Stufenindex (2D, eine Ebene, eine Fläche).
pub struct ImageDesc {
    pub rgb_off: usize,
    pub rgb_len: usize,
    pub alpha_off: usize,
    pub alpha_len: usize,
}

/// Bitmaske im Bildeintrag: Scheibe ist P-Frame (Videofolge).
const IMAGE_IS_P_FRAME: u32 = 2;

/// Der entschüsselte Zustand: Codebücher und Tabellen, gültig für alle
/// Stufen der Datei — KTX2 kennt kein globales Codebuch, alles steckt
/// in einem Satz lokaler Tabellen.
pub struct Etc1s {
    endpoints: Vec<Endpoint>,
    selectors: Vec<Selector>,
    tables: Tables,
    /// Hat die Datei Alpha-Scheiben (aus dem DFD abgeleitet).
    pub has_alpha: bool,
    descs: Vec<ImageDesc>,
}

impl Etc1s {
    /// Den ETC1S-Global-Datenblock (SGD) lesen: 20-Byte-Kopf,
    /// 20-Byte-Einträge je Bild, dann Endpunkt-, Selektor-, Tabellen-
    /// und erweitert-Abschnitt. `image_count` = Ebenen × Flächen ×
    /// Stufen; `has_alpha` kommt aus dem DFD, nicht aus dem SGD.
    pub fn parse(sgd: &[u8], image_count: usize, has_alpha: bool) -> Result<Self> {
        if sgd.len() < 20 {
            bail!("etc1s: Global-Datenblock abgeschnitten");
        }
        let num_endpoints = u16::from_le_bytes(sgd[0..2].try_into().unwrap()) as usize;
        let num_selectors = u16::from_le_bytes(sgd[2..4].try_into().unwrap()) as usize;
        let ep_len = u32::from_le_bytes(sgd[4..8].try_into().unwrap()) as usize;
        let sel_len = u32::from_le_bytes(sgd[8..12].try_into().unwrap()) as usize;
        let tbl_len = u32::from_le_bytes(sgd[12..16].try_into().unwrap()) as usize;
        let ext_len = u32::from_le_bytes(sgd[16..20].try_into().unwrap()) as usize;
        if num_endpoints == 0 || num_selectors == 0 || ep_len == 0 || sel_len == 0 || tbl_len == 0 {
            bail!("etc1s: Global-Datenblock unplausibel (leere Codebücher)");
        }
        let descs_bytes = image_count
            .checked_mul(20)
            .ok_or_else(|| anyhow!("etc1s: Bildzahl überläuft"))?;
        let need = 20usize
            .checked_add(descs_bytes)
            .and_then(|n| n.checked_add(ep_len))
            .and_then(|n| n.checked_add(sel_len))
            .and_then(|n| n.checked_add(tbl_len))
            .and_then(|n| n.checked_add(ext_len))
            .ok_or_else(|| anyhow!("etc1s: Global-Datenblock überläuft"))?;
        if need > sgd.len() {
            bail!("etc1s: Global-Datenblock kürzer als deklariert");
        }

        let mut descs = Vec::with_capacity(image_count);
        for i in 0..image_count {
            let d = &sgd[20 + i * 20..40 + i * 20];
            let g = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) as usize;
            let flags = u32::from_le_bytes(d[0..4].try_into().unwrap());
            let desc = ImageDesc {
                rgb_off: g(4),
                rgb_len: g(8),
                alpha_off: g(12),
                alpha_len: g(16),
            };
            if desc.rgb_len == 0 {
                bail!("etc1s: Bildeintrag ohne Farb-Scheibe");
            }
            if has_alpha && desc.alpha_len == 0 {
                bail!("etc1s: Bildeintrag ohne Alpha-Scheibe trotz Alpha-DFD");
            }
            if flags & IMAGE_IS_P_FRAME != 0 {
                bail!("etc1s: Videofolge (P-Frame-Scheibe) nicht unterstützt");
            }
            descs.push(desc);
        }

        let mut p = 20 + descs_bytes;
        let ep_data = &sgd[p..p + ep_len];
        p += ep_len;
        let sel_data = &sgd[p..p + sel_len];
        p += sel_len;
        let tbl_data = &sgd[p..p + tbl_len];

        let tables = decode_tables(tbl_data)?;
        let (endpoints, selectors) =
            decode_palettes(ep_data, num_endpoints, sel_data, num_selectors)?;
        Ok(Self {
            endpoints,
            selectors,
            tables,
            has_alpha,
            descs,
        })
    }

    /// Anzahl der Bildeinträge.
    pub fn image_count(&self) -> usize {
        self.descs.len()
    }

    /// Der Bildeintrag einer Stufe (Index = Stufenindex bei 2D).
    pub fn desc(&self, level: usize) -> Option<&ImageDesc> {
        self.descs.get(level)
    }

    /// Eine Scheibenstufe in ETC2-Blöcke übersetzen: 16 Byte je
    /// 4×4-Block, erst das EAC-A8-Wort (oder opak), dann das ETC1-Wort.
    /// `level_data` ist der rohe Stufenbereich der Datei, in den die
    /// Scheibenlagen des Eintrags zeigen.
    pub fn transcode(
        &self,
        level_data: &[u8],
        desc: &ImageDesc,
        w: u32,
        h: u32,
    ) -> Result<Vec<u8>> {
        let (bx, by) = ((w as usize).div_ceil(4), (h as usize).div_ceil(4));
        // Die Scheiben zuerst prüfen, dann allozieren: bei Lügen-Maßen
        // und winziger Stufe würde die Blöcke-Widmung sonst unnötige
        // zweihundertsechs MiB anfordern, ehe die Scheibenprüfung bailed
        // (Sicherheitsphase 2026-12-13).
        let rgb = level_data
            .get(desc.rgb_off..desc.rgb_off + desc.rgb_len)
            .ok_or_else(|| anyhow!("etc1s: Farb-Scheibe außerhalb der Stufe"))?;
        let alpha = if self.has_alpha {
            Some(
                level_data
                    .get(desc.alpha_off..desc.alpha_off + desc.alpha_len)
                    .ok_or_else(|| anyhow!("etc1s: Alpha-Scheibe außerhalb der Stufe"))?,
            )
        } else {
            None
        };
        let mut blocks = vec![0u8; bx * by * 16];
        if let Some(alpha) = alpha {
            transcode_slice(alpha, &mut blocks, bx, by, true, self)?;
        } else {
            for blk in blocks.chunks_exact_mut(16) {
                blk[..8].copy_from_slice(&OPAQUE_A8);
            }
        }
        transcode_slice(rgb, &mut blocks, bx, by, false, self)?;
        Ok(blocks)
    }

    /// Stufe direkt nach RGBA entschlüsseln (Blöcke + ETC2-Pfad).
    pub fn decode_rgba(
        &self,
        level_data: &[u8],
        desc: &ImageDesc,
        w: u32,
        h: u32,
    ) -> Result<Vec<u8>> {
        let blocks = self.transcode(level_data, desc, w, h)?;
        let mut rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        crate::etc2::decode_blocks(151, &blocks, 0, w, h, &mut rgba)?;
        Ok(rgba)
    }
}

// ————— Umrechnungstabelle ETC1 → EAC-A8 —————

/// 256 Farb-/Intensitätszeilen × 4 Selektor-Spannen, gepackt als
/// `(trans << 16) | (table_mul << 8) | base`. Die Werte stammen Wort
/// für Wort aus dem Referenz-Transcoder (Apache-2.0, Binomial LLC);
/// die Umrechnung selbst ist in THIRD_PARTY_NOTICES attestiert.
#[rustfmt::skip]
const ETC1_G_TO_ETC2_A8: [u32; 1024] = [
    0x0D000100, 0x0D000100, 0x01000100, 0x01000100, 0x0F60E200, 0x0F60E200, 0x01E85100, 0x01E85100,
    0x0FACB206, 0x0FA8B206, 0x01F59200, 0x01F08200, 0x0FACB20E, 0x0FA8B20E, 0x01F59208, 0x01F05206,
    0x0FACB217, 0x0FA8B217, 0x01F59211, 0x01F0E403, 0x0FACB21F, 0x0FA8B21F, 0x01F59219, 0x01F0E40B,
    0x0FACB227, 0x0FA8B227, 0x01F59221, 0x01F0E413, 0x0FACB22F, 0x0FA8B22F, 0x01F59229, 0x01F0E41B,
    0x0FACB238, 0x0FA8B238, 0x01F59232, 0x01F0E424, 0x0FACB240, 0x0FA8B240, 0x01F5923A, 0x01F0E42C,
    0x0FACB248, 0x0FA8B248, 0x01F59242, 0x01F0E434, 0x0FACB250, 0x0FA8B250, 0x01F5924A, 0x01F0E43C,
    0x0FACB259, 0x0FA8B259, 0x01F59253, 0x01F0E445, 0x0FACB261, 0x0FA8B261, 0x01F5925B, 0x01F0E44D,
    0x0FACB269, 0x0FA8B269, 0x01F59263, 0x01F0E455, 0x0FACB271, 0x0FA8B271, 0x01F5926B, 0x01F0E45D,
    0x0FACB27A, 0x0FA8B27A, 0x01F59274, 0x01F0E466, 0x0FACB282, 0x0FA8B282, 0x01F5927C, 0x01F0E46E,
    0x0FACB28A, 0x0FA8B28A, 0x01F59284, 0x01F0E476, 0x0FACB292, 0x0FA8B292, 0x01F5928C, 0x01F0E47E,
    0x0FACB29B, 0x0FA8B29B, 0x01F59295, 0x01F0E487, 0x0FACB2A3, 0x0FA8B2A3, 0x01F5929D, 0x01F0E48F,
    0x0FACB2AB, 0x0FA8B2AB, 0x01F592A5, 0x01F0E497, 0x0FACB2B3, 0x0FA8B2B3, 0x01F592AD, 0x01F0E49F,
    0x0FACB2BC, 0x0FA8B2BC, 0x01F592B6, 0x01F0E4A8, 0x0FACB2C4, 0x0FA8B2C4, 0x01F592BE, 0x01F0E4B0,
    0x0FACB2CC, 0x0FA8B2CC, 0x01F592C6, 0x01F0E4B8, 0x0FACB2D4, 0x0FA8B2D4, 0x01F592CE, 0x01F0E4C0,
    0x0FACB2DD, 0x0FA8B2DD, 0x01F592D7, 0x01F0E4C9, 0x0FACB2E5, 0x0FA8B2E5, 0x01F592DF, 0x01F0E4D1,
    0x0FAC42EB, 0x0FA864DD, 0x01F592E7, 0x01F0E4D9, 0x0FF566D3, 0x0FF01F76, 0x01F566D3, 0x01F01F76,
    0x0D000201, 0x0D000201, 0x01400100, 0x01400100, 0x0F41A207, 0x0F40A207, 0x01E01101, 0x01E01101,
    0x0F42A20F, 0x0F40A20F, 0x01607501, 0x01607501, 0x0F42A217, 0x0F40A217, 0x01F42205, 0x01A83504,
    0x0F42A220, 0x0F40A220, 0x01F4220E, 0x01A84503, 0x0F42A228, 0x0F40A228, 0x01F42216, 0x01F08501,
    0x0F42A230, 0x0F40A230, 0x01F4221E, 0x01F05504, 0x0F42A238, 0x0F40A238, 0x01F42226, 0x01F0550C,
    0x0F42A241, 0x0F40A241, 0x01F4222F, 0x01A86A01, 0x0F42A249, 0x0F40A249, 0x01F42237, 0x01A86A09,
    0x0F42A251, 0x0F40A251, 0x01F4223F, 0x01F0EA07, 0x0F42A259, 0x0F40A259, 0x01F42247, 0x01F0EA0F,
    0x0F42A262, 0x0F40A262, 0x01F42250, 0x01F0EA18, 0x0F42A26A, 0x0F40A26A, 0x01F42258, 0x01F0EA20,
    0x0F42A272, 0x0F40A272, 0x01F42260, 0x01F0EA28, 0x0F42A27A, 0x0F40A27A, 0x01F42268, 0x01F0EA30,
    0x0F42A283, 0x0F40A283, 0x01F42271, 0x01F0EA39, 0x0F42A28B, 0x0F40A28B, 0x01F42279, 0x01F0EA41,
    0x0F42A293, 0x0F40A293, 0x01F42281, 0x01F0EA49, 0x0F42A29B, 0x0F40A29B, 0x01F42289, 0x01F0EA51,
    0x0F42A2A4, 0x0F40A2A4, 0x01F42292, 0x01F0EA5A, 0x0F42A2AC, 0x0F40A2AC, 0x01F4229A, 0x01F0EA62,
    0x0F42A2B4, 0x0F40A2B4, 0x01F422A2, 0x01F0EA6A, 0x0F42A2BC, 0x0F40A2BC, 0x01F422AA, 0x01F0EA72,
    0x0F42A2C5, 0x0F40A2C5, 0x01F422B3, 0x01F0EA7B, 0x0F42A2CD, 0x0F40A2CD, 0x01F422BB, 0x01F0EA83,
    0x0F42A2D5, 0x0F40A2D5, 0x01F422C3, 0x01F0EA8B, 0x0F42A2DD, 0x0F40A2DD, 0x01F422CB, 0x01F0EA93,
    0x0F42A2E6, 0x0F40A2E6, 0x01F422D4, 0x01F0EA9C, 0x0F42A2EE, 0x0FA86AAE, 0x01F422DC, 0x01F0EAA4,
    0x0FA1B2F0, 0x0FA86AB6, 0x01F422E4, 0x01F0EAAC, 0x0FF56CA6, 0x0FF01F73, 0x01F56CA6, 0x01F01F73,
    0x0D004401, 0x0D004401, 0x01801100, 0x01801100, 0x0F409401, 0x0F409401, 0x01800201, 0x01800201,
    0x0F0B1215, 0x0F081215, 0x01E83201, 0x01E83201, 0x0F0BC31B, 0x0F08121D, 0x01E84300, 0x01E84300,
    0x0F43C322, 0x0F081226, 0x01E24214, 0x01F00300, 0x0F43C32A, 0x0F08122E, 0x01E2421C, 0x01A80602,
    0x0F43C332, 0x0F081236, 0x01E24224, 0x01A81604, 0x0F43C33A, 0x0F08123E, 0x01E2422C, 0x01A84903,
    0x0F43C343, 0x0F081247, 0x01E24235, 0x01F01603, 0x0F43C34B, 0x0F08124F, 0x01E2423D, 0x01F08902,
    0x0F43C353, 0x0F081257, 0x01E24245, 0x01F05901, 0x0F43C35B, 0x0F08125F, 0x01E2424D, 0x01F05909,
    0x0F43C364, 0x0F081268, 0x01E24256, 0x01F05912, 0x0F43C36C, 0x0F081270, 0x01E2425E, 0x01F0591A,
    0x0F43C374, 0x0F081278, 0x01E24266, 0x01F05922, 0x0F43C37C, 0x0F081280, 0x01E2426E, 0x01F0592A,
    0x0F43C385, 0x0F081289, 0x01E24277, 0x01F05933, 0x0F43C38D, 0x0F081291, 0x01E2427F, 0x01F0593B,
    0x0F43C395, 0x0F081299, 0x01E24287, 0x01F05943, 0x0F43C39D, 0x0F0812A1, 0x01E2428F, 0x01F0594B,
    0x0F43C3A6, 0x0F0812AA, 0x01E24298, 0x01F05954, 0x0F43C3AE, 0x0F0812B2, 0x01E242A0, 0x01F0595C,
    0x0F43C3B6, 0x0F0812BA, 0x01E242A8, 0x01F05964, 0x0F43C3BE, 0x0F0812C2, 0x01E242B0, 0x01F0596C,
    0x0F43C3C7, 0x0F0812CB, 0x01E242B9, 0x01F05975, 0x0F43C3CF, 0x0F0812D3, 0x01E242C1, 0x01F0597D,
    0x0F43C3D7, 0x0F0812DB, 0x01E242C9, 0x01F05985, 0x0F43C3DF, 0x0F0812E3, 0x01E242D1, 0x01F0598D,
    0x0F43C3E7, 0x0FA859A8, 0x01E242DA, 0x01F05996, 0x0F4312EC, 0x0FA859B0, 0x01E242E2, 0x01F0599E,
    0x0FF55A9E, 0x0FF01F67, 0x01F55A9E, 0x01F01F67, 0x0FF55AA6, 0x0FF01F6F, 0x01F55AA6, 0x01F01F6F,
    0x0D004600, 0x0D004600, 0x01002D00, 0x01002D00, 0x0F407500, 0x0F407500, 0x01802300, 0x01802300,
    0x0F41A50D, 0x0F40A50D, 0x01A0DD03, 0x01A0DD03, 0x0F42A515, 0x0F40A515, 0x01A0DD0B, 0x01A0DD0B,
    0x0F42A51E, 0x0F40A51E, 0x01603D07, 0x01603D07, 0x0F42A526, 0x0F40A526, 0x01607D02, 0x01607D02,
    0x0F42A52E, 0x0F40A52E, 0x01F42502, 0x01607D0A, 0x0F42A536, 0x0F40A536, 0x01F4250A, 0x01A83D05,
    0x0F42A53F, 0x0F40A53F, 0x01F42513, 0x01A8BD01, 0x0FACFE04, 0x0F40A547, 0x01F4251B, 0x01A8BD09,
    0x0FACFE0C, 0x0F40A54F, 0x01F42523, 0x01A84D04, 0x0FACFE14, 0x0F40A557, 0x01F4252B, 0x01A84D0C,
    0x0FACFE1D, 0x0F40A560, 0x01F42534, 0x01A85D08, 0x0FACFE25, 0x0F40A568, 0x01F4253C, 0x01F08D03,
    0x0FACFE2D, 0x0F40A570, 0x01F42544, 0x01F08D0B, 0x0FACFE35, 0x0F40A578, 0x01F4254C, 0x01F05D06,
    0x0FACFE3E, 0x0F40A581, 0x01F42555, 0x01F05D0F, 0x0FACFE46, 0x0F40A589, 0x01F4255D, 0x01F05D17,
    0x0FACFE4E, 0x0F40A591, 0x01F42565, 0x01F05D1F, 0x0FACFE56, 0x0F40A599, 0x01F4256D, 0x01F05D27,
    0x0FACFE5F, 0x0F40A5A2, 0x01F42576, 0x01F05D30, 0x0FACFE67, 0x0F40A5AA, 0x01F4257E, 0x01F05D38,
    0x0FACFE6F, 0x0F40A5B2, 0x01F42586, 0x01F05D40, 0x0FACFE77, 0x0F40A5BA, 0x01F4258E, 0x01F05D48,
    0x0FACFE80, 0x0F40A5C3, 0x01F42597, 0x01F05D51, 0x0FACFE88, 0x0F40A5CB, 0x01F4259F, 0x01F05D59,
    0x0F42A5D4, 0x0FA84D88, 0x01F425A7, 0x01F05D61, 0x0D42A5DC, 0x0FA85D83, 0x01F425AF, 0x01F05D69,
    0x0FA1B5D6, 0x0FA85D8C, 0x01F425B8, 0x01F05D72, 0x0FA1B5DE, 0x0FA85D94, 0x01F425C0, 0x01F05D7A,
    0x0FF55F72, 0x0FF01F63, 0x01F55F72, 0x01F01F63, 0x0FF55F7A, 0x0FF01F6B, 0x01F55F7A, 0x01F01F6B,
    0x0F006600, 0x0F006600, 0x01801200, 0x01801200, 0x0F40A705, 0x0F40A705, 0x01000D00, 0x01000D00,
    0x0F803604, 0x0F803604, 0x01C04301, 0x01C04301, 0x0F0AC61E, 0x0F08C61E, 0x01E00300, 0x01E00300,
    0x0F0AC627, 0x0F08C627, 0x01E83403, 0x01E83403, 0x0F0BC62F, 0x0F08C62F, 0x01E80403, 0x01E80403,
    0x0F0BC637, 0x0F08C637, 0x01E84601, 0x01E84601, 0x0F42A736, 0x0F08C63F, 0x01E81603, 0x01E81603,
    0x0F42A73E, 0x0F08C648, 0x01E87618, 0x01F00600, 0x0F42A746, 0x0F08C650, 0x01E87620, 0x01E85902,
    0x0F42A74E, 0x0F08C658, 0x01E87628, 0x01F04901, 0x0F42A756, 0x0F08C660, 0x01E87630, 0x01A81C00,
    0x0F42A75F, 0x0F08C669, 0x01E87639, 0x01A81C09, 0x0F42A767, 0x0F08C671, 0x01E87641, 0x01F06C05,
    0x0F42A76F, 0x0F08C679, 0x01E87649, 0x01F06C0D, 0x0F42A777, 0x0F08C681, 0x01E87651, 0x01F06C15,
    0x0F42A780, 0x0F08C68A, 0x01E8765A, 0x01F01C06, 0x0F42A788, 0x0F08C692, 0x01E87662, 0x01F01C0E,
    0x0F42A790, 0x0F08C69A, 0x01E8766A, 0x01F01C16, 0x0F42A798, 0x0F08C6A2, 0x01E87672, 0x01F01C1E,
    0x0F42A7A1, 0x0F08C6AB, 0x01E8767B, 0x01F01C27, 0x0F42A7A9, 0x0F08C6B3, 0x01E87683, 0x01F01C2F,
    0x0F42A7B1, 0x0F08C6BB, 0x01E8768B, 0x01F01C37, 0x0F42A7B9, 0x0F08C6C3, 0x01E87693, 0x01F01C3F,
    0x0F42A7C2, 0x0FA80C78, 0x01E8769C, 0x01F01C48, 0x0F43C6CE, 0x0FA81C74, 0x01E876A4, 0x01F01C50,
    0x0F43C6D6, 0x0FA81C7C, 0x01E876AC, 0x01F01C58, 0x0D43C6DE, 0x0FA81C84, 0x01E876B4, 0x01F01C60,
    0x0FA186CF, 0x0FA81C8D, 0x01E876BD, 0x01F01C69, 0x0FF51E5F, 0x0FF01F56, 0x01F51E5F, 0x01F01F56,
    0x0FF51E67, 0x0FF01F5E, 0x01F51E67, 0x01F01F5E, 0x0FF51E6F, 0x0FF01F66, 0x01F51E6F, 0x01F01F66,
    0x0F006800, 0x0F006800, 0x01C01200, 0x01C01200, 0x0F402704, 0x0F402704, 0x01800400, 0x01800400,
    0x0F803800, 0x0F803800, 0x01C05400, 0x01C05400, 0x0D006E06, 0x0D006E06, 0x01C01400, 0x01C01400,
    0x0F0AC829, 0x0F08C829, 0x01E00401, 0x01E00401, 0x0F0AC831, 0x0F08C831, 0x01A00801, 0x01A00801,
    0x0F0BC839, 0x0F08C839, 0x01E82601, 0x01E82601, 0x0F0BC841, 0x0F08C841, 0x01E87801, 0x01E87801,
    0x0F0BC84A, 0x0F08C84A, 0x01E84802, 0x01E84802, 0x0F430645, 0x0F08C852, 0x01E81802, 0x01E81802,
    0x0F43064D, 0x0F08C85A, 0x01E8781A, 0x01E8180A, 0x0D023F61, 0x0F08C862, 0x01E87822, 0x01F00802,
    0x0D023F6A, 0x0F08C86B, 0x01E8782B, 0x01E85C03, 0x0D023F72, 0x0F08C873, 0x01E87833, 0x01E85C0B,
    0x0D023F7A, 0x0F08C87B, 0x01E8783B, 0x01F04C07, 0x0D023F82, 0x0F08C883, 0x01E87843, 0x01F04C0F,
    0x0D023F8B, 0x0F08C88C, 0x01E8784C, 0x01F04C18, 0x0D023F93, 0x0F08C894, 0x01E87854, 0x01F04C20,
    0x0D023F9B, 0x0F08C89C, 0x01E8785C, 0x01F04C28, 0x0D023FA3, 0x0F08C8A4, 0x01E87864, 0x01F04C30,
    0x0D023FAC, 0x0F08C8AD, 0x01E8786D, 0x01F04C39, 0x0F0B06B8, 0x0F08C8B5, 0x01E87875, 0x01F04C41,
    0x0F0B06C0, 0x0F601C85, 0x01E8787D, 0x01F04C49, 0x0F43C8BD, 0x0F601C8D, 0x01E87885, 0x01F04C51,
    0x0F43C8C6, 0x0FA06C8A, 0x01E8788E, 0x01F04C5A, 0x0F43C8CE, 0x0FA06C92, 0x01E87896, 0x01F04C62,
    0x0D43C8D6, 0x0FA06C9A, 0x01E8789E, 0x01F04C6A, 0x0FA188BE, 0x0FA06CA2, 0x01E878A6, 0x01F04C72,
    0x0FEC1E7B, 0x0FF00F57, 0x01EC1E7B, 0x01F00F57, 0x0FF46E75, 0x0FF01F50, 0x01F46E75, 0x01F01F50,
    0x0FF46E7D, 0x0FF01F58, 0x01F46E7D, 0x01F01F58, 0x0FF46E85, 0x0FF01F60, 0x01F46E85, 0x01F01F60,
    0x0F403809, 0x0F403809, 0x01C04300, 0x01C04300, 0x0F400801, 0x0F400801, 0x01C05401, 0x01C05401,
    0x0F407C01, 0x0F407C01, 0x01802700, 0x01802700, 0x0F407C09, 0x0F407C09, 0x01C00401, 0x01C00401,
    0x0F404C06, 0x0F404C06, 0x01C04600, 0x01C04600, 0x0F13063E, 0x0F10063E, 0x01E02602, 0x01E02602,
    0x0F130646, 0x0F100646, 0x01A02B05, 0x01A02B05, 0x0F13064E, 0x0F10064E, 0x01A00B02, 0x01A00B02,
    0x0F130657, 0x0F100657, 0x01E8AB00, 0x01E8AB00, 0x0F420843, 0x0F10065F, 0x01E8AB08, 0x01E8AB08,
    0x0F43084B, 0x0F100667, 0x01E87B05, 0x01E87B05, 0x0F430853, 0x0F10066F, 0x01E84B02, 0x01E84B02,
    0x0F43085C, 0x0F100678, 0x01E81B00, 0x01E81B00, 0x0F430864, 0x0F100680, 0x01E81B08, 0x01E81B08,
    0x0F036A78, 0x0F100688, 0x01830664, 0x01E81B10, 0x0F036A80, 0x0F100690, 0x0183066C, 0x01F00B02,
    0x0F036A89, 0x0F100699, 0x01830675, 0x01F00B0B, 0x0F036A91, 0x0F1006A1, 0x0183067D, 0x01F00B13,
    0x0F0B08A3, 0x0F402B89, 0x01830685, 0x01F00B1B, 0x0F0B08AB, 0x0FA00B65, 0x0183068D, 0x01F00B23,
    0x0F0B08B4, 0x0FA00B6E, 0x01830696, 0x01F00B2C, 0x0F0B08BC, 0x0FA00B76, 0x0183069E, 0x01F00B34,
    0x0F4348AC, 0x0FA00B7E, 0x018306A6, 0x01F00B3C, 0x0F8306AE, 0x0FA00B86, 0x018306AE, 0x01F00B44,
    0x0F8306B7, 0x0FA00B8F, 0x018306B7, 0x01F00B4D, 0x0F8306BF, 0x0FA00B97, 0x018306BF, 0x01F00B55,
    0x0F8306C7, 0x0FA00B9F, 0x018306C7, 0x01F00B5D, 0x0FF40C5C, 0x0FF00F45, 0x01F40C5C, 0x01F00F45,
    0x0FF40C65, 0x0FF00F4E, 0x01F40C65, 0x01F00F4E, 0x0FF40C6D, 0x0FF00F56, 0x01F40C6D, 0x01F00F56,
    0x0FF40C75, 0x0FF01F4F, 0x01F40C75, 0x01F01F4F, 0x0FF40C7D, 0x0FF01F57, 0x01F40C7D, 0x01F01F57,
    0x0E120847, 0x0E100847, 0x01801502, 0x01801502, 0x0E1B084F, 0x0E18084F, 0x01C04500, 0x01C04500,
    0x0E1B0857, 0x0E180857, 0x01801700, 0x01801700, 0x0E1B085F, 0x0E18085F, 0x01C00501, 0x01C00501,
    0x0E1B0868, 0x0E180868, 0x01C05800, 0x01C05800, 0x0E1B0870, 0x0E180870, 0x01C04800, 0x01C04800,
    0x0E1B0878, 0x0E180879, 0x01CA1524, 0x01C81524, 0x0C132F85, 0x0E180881, 0x01CA152C, 0x01C8152C,
    0x0C132F8E, 0x0E18088A, 0x01CB1535, 0x01C81535, 0x0F0A0C62, 0x0F080C62, 0x01CB153D, 0x01C8153D,
    0x0F0A0C6A, 0x0F080C6A, 0x01E05C0A, 0x01C81545, 0x0F0B0C72, 0x0F080C72, 0x01E05C12, 0x01C8154D,
    0x0F420C57, 0x0F400C57, 0x01E82C03, 0x01C81556, 0x0F420C5F, 0x0F400C5F, 0x01E82C0B, 0x01C8155E,
    0x0F420C67, 0x0F400C67, 0x01E82C13, 0x01C81566, 0x0F430C6F, 0x0F400C6F, 0x01E92C1B, 0x01C8156E,
    0x0F430C78, 0x0F400C78, 0x01E92C24, 0x01C81577, 0x0F430C80, 0x0F400C80, 0x01E92C2C, 0x01C8157F,
    0x0F430C88, 0x0F400C88, 0x01E92C34, 0x01C81587, 0x0F430C90, 0x0F400C90, 0x01E92C3C, 0x01C8158F,
    0x0F430C99, 0x0F400C99, 0x01EA2C45, 0x01C81598, 0x0D430CA1, 0x0F80BC95, 0x01EA2C4D, 0x01C815A0,
    0x0D430CA9, 0x0F5815C6, 0x01EA2C55, 0x01C815A8, 0x0FA15F71, 0x0F9845C9, 0x01E3087D, 0x01C815B0,
    0x0FA15F7A, 0x0F9015C8, 0x01E30886, 0x01C815B9, 0x0FE3088E, 0x0F9015D0, 0x01E3088E, 0x01C815C1,
    0x0FE30897, 0x0FF00F2F, 0x01E30897, 0x01F00F2F, 0x0FE3089F, 0x0FF00F37, 0x01E3089F, 0x01F00F37,
    0x0FE308A8, 0x0FF00F40, 0x01E308A8, 0x01F00F40, 0x0FEB28A0, 0x0FF00F48, 0x01EB28A0, 0x01F00F48,
    0x0FEB28A8, 0x0FF00F50, 0x01EB28A8, 0x01F00F50, 0x0FF20890, 0x0FF00F58, 0x01F20890, 0x01F00F58,
];
