//! re-pack — das Paket-Dateisystem (M10): montierbare, komprimierte
//! Spieldaten-Archive im Stil von MPQE/.pak.
//!
//! Ein Archiv (`RPAK1`, Format in docs/packagefs.md) legt alle Dateien
//! eines Baums in einem einzigen Blob ab und hängt einen Seek-Table
//! an: pro Datei Pfad, SHA-256 des Klartexts und eine Blocktabelle
//! (komprimierte/klare Größe je Block). Damit sind Zufallslesungen
//! ohne Entpacken möglich — der Loader sucht den Zielblock, entpackt
//! nur ihn. Patches sind weitere Archive: Ein [`Mount`] stapelt
//! Archive, das oberste gewinnt, Löschungen erledigt der Launcher
//! über die Manifest-Diff aus `services/buildkit`.
//!
//! Determinismus (Paritäts-Doktrin): Sortierung nach Pfad, feste
//! Blockgrößen, kein Zeitstempel — derselbe Baum ergibt byte-identische
//! Archive (der Schreiber `zstd` ist versionsfixiert im Lock).
//!
//! Die Release-Seite (Siegeln, `release.toml`, Auslage, Arzt) lebt in
//! [`release`]. Die Update-Seite ([`update`]) ist der Auslieferungs-
//! Kreislauf der Patch-Kette (M24): Ziel-Manifest holen, Manifest-Diff
//! als Plan, Laden mit SHA-256-Prüfung — Löschungen entscheidet das
//! Manifest. Das Ketten-Buch ([`kette`]) hält die Landkarte, welcher
//! Patch auf welchen Stand (Ketten-Hash) zieht. Die Ross-Seite ([`ross`]) exportiert dieselbe Auslage
//! als `.rpp`-Install-Paket im Format des Betriebssystems Ross
//! (`rossmod::container`, RPP1; ABI `ross/1` flach, `ross/2` mit
//! Datei-Zweck-Verzeichnis) — Krypto-Haken wie dort, Platzhalter
//! bis zur Krypto-Freigabe. Die Executable-Seite ([`rex`]) fertigt
//! daraus die startbare `.rex` (ELF64 + Signatursatz, Ross §17).

pub mod delta;
pub mod kette;
pub mod release;
pub mod rex;
pub mod ross;
pub mod update;

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};

/// Magie am Dateianfang (im Footer) — Versionierung über Bytes 8..12.
pub const MAGIC: &[u8; 8] = b"RPAK1\0\0\0";
/// Aktuelle Formatversion.
pub const VERSION: u32 = 1;
/// Footergröße in Bytes (fest).
const FOOTER_LEN: u64 = 64;

/// Kompressionsmethode je Datei (im Seek-Table als u8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Byte-für-Byte unkomprimiert (Golden-Tests, Kleinstdaten).
    Stored,
    /// pro Block zstd (Level 3, Single-Thread — deterministisch).
    Zstd,
}

impl Method {
    fn as_u8(self) -> u8 {
        match self {
            Method::Stored => 0,
            Method::Zstd => 1,
        }
    }
    fn from_u8(v: u8) -> Result<Self> {
        match v {
            0 => Ok(Method::Stored),
            1 => Ok(Method::Zstd),
            other => bail!("unbekannte Methode {other} im Seek-Table"),
        }
    }
}

/// Optionen beim Anlegen eines Archivs.
#[derive(Debug, Clone, Copy)]
pub struct CreateOpts {
    pub method: Method,
    /// Blockgröße im Klartext; 0 = ganze Datei ein Block.
    pub block_size: u32,
}

impl Default for CreateOpts {
    fn default() -> Self {
        Self {
            method: Method::Zstd,
            block_size: 1 << 20,
        }
    }
}

/// Ein Block im Seek-Table: kompilierte und klare Größe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Block {
    pub comp: u64,
    pub plain: u32,
}

/// Ein Dateieintrag im Seek-Table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub method: Method,
    /// SHA-256 des kompletten Klartextinhalts.
    pub sha256: [u8; 32],
    pub blocks: Vec<Block>,
    /// Absolute Datenanfangsstelle im Archiv.
    pub data_start: u64,
}

impl Entry {
    /// Klartextgröße der Datei.
    pub fn size(&self) -> u64 {
        self.blocks.iter().map(|b| b.plain as u64).sum()
    }
}

// ---------- Kleines LE-Legen/Lesen (Haus-Idiom: chunks_exact) ----------

fn put_u16(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn put_u32(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_le_bytes());
}
fn put_u64(buf: &mut Vec<u8>, v: u64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .with_context(|| "Seek-Table läuft über".to_string())?;
        if end > self.data.len() {
            bail!("Seek-Table abgeschnitten");
        }
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        let head: [u8; 2] = self.take(2)?.try_into().map_err(|_| anyhow!("u16"))?;
        Ok(u16::from_le_bytes(head))
    }
    fn u32(&mut self) -> Result<u32> {
        let head: [u8; 4] = self.take(4)?.try_into().map_err(|_| anyhow!("u32"))?;
        Ok(u32::from_le_bytes(head))
    }
    fn u64(&mut self) -> Result<u64> {
        let head: [u8; 8] = self.take(8)?.try_into().map_err(|_| anyhow!("u64"))?;
        Ok(u64::from_le_bytes(head))
    }
}

// ---------- Baum-Sammeln (wie buildkit: reguläre Dateien, sortiert) ----------

/// Sammelt alle regulären Dateien unter `root` (relativ, Slash-Pfade,
/// byte-sortiert). Symlinks und Verzeichnisse sind keine Einträge.
pub fn collect_tree(root: &Path) -> Result<Vec<(String, PathBuf)>> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in
            std::fs::read_dir(&dir).with_context(|| format!("Verzeichnis {}", dir.display()))?
        {
            let e = e?;
            let ft = e.file_type()?;
            if ft.is_dir() {
                stack.push(e.path());
            } else if ft.is_file() {
                let rel = e
                    .path()
                    .strip_prefix(root)
                    .with_context(|| "Relativierung fehlgeschlagen")?
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((rel, e.path()));
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

fn sha256(data: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize().into()
}

/// Pfadgüte für Seek-Tabellen (Spiegel der Schreiber-Regel aus
/// `release.rs`): relative Slash-Pfade, keine leeren oder `.`/`..`-
/// Komponenten, keine RÜCKSTRICHE und keine Doppelpunkte — sonst
/// verlässt `Mount::extract` sein Zielverzeichnis (ZIP-Slip).
fn pfad_zulaessig(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains('\\')
        && !p.contains(':')
        && p.split('/').all(|k| !k.is_empty() && k != "." && k != "..")
}

/// SHA-256 eines Bytespeichers — derselbe Hash, den der Seek-Table führt.
pub fn sha_of(data: &[u8]) -> [u8; 32] {
    sha256(data)
}

// ---------- Schreiber ----------

/// Legt das Archiv `out` aus dem Baum `root` an. Deterministisch:
/// Sortierung, feste Blöcke, keine Zeitstempel.
pub fn create(out: &Path, root: &Path, opts: CreateOpts) -> Result<usize> {
    let files = collect_tree(root)?;
    let mut data: Vec<u8> = Vec::new();
    let mut entries: Vec<Entry> = Vec::with_capacity(files.len());
    for (rel, abs) in &files {
        if rel.len() > u16::MAX as usize {
            bail!("Pfad zu lang ({}): {rel}", rel.len());
        }
        // Spiegelgurte zur Leser-Regel: was hier durchfällt, wäre sonst
        // ein Archiv, das man selbst nicht mehr öffnen kann.
        if !pfad_zulaessig(rel) {
            bail!("Pfad nicht packbar (relative Slash-Pfade, ohne .. : \"): {rel}");
        }
        let mut plain = Vec::new();
        File::open(abs)
            .with_context(|| format!("Öffnen {abs:?}"))?
            .read_to_end(&mut plain)?;
        let step = if opts.block_size == 0 {
            plain.len().max(1)
        } else {
            opts.block_size as usize
        };
        let mut blocks = Vec::new();
        for chunk in plain.chunks(step.max(1)) {
            let comp = match opts.method {
                Method::Stored => chunk.to_vec(),
                Method::Zstd => {
                    zstd::encode_all(chunk, 3).with_context(|| format!("zstd {abs:?}"))?
                }
            };
            blocks.push(Block {
                comp: comp.len() as u64,
                plain: chunk.len() as u32,
            });
            data.extend_from_slice(&comp);
        }
        // Leere Dateien: ein Block der Länge 0 (ein Treffer im Seek-Table).
        if plain.is_empty() {
            blocks.push(Block { comp: 0, plain: 0 });
        }
        entries.push(Entry {
            path: rel.clone(),
            method: opts.method,
            sha256: sha256(&plain),
            blocks,
            data_start: 0, // wird unten gesetzt
        });
    }
    // Datenanfangsstellen: Blöcke liegen in Seek-Table-Reihenfolge
    // hintereinander — kumulative Summen der kompilierten Größen.
    {
        let mut cursor = 0u64;
        for e in &mut entries {
            e.data_start = cursor;
            cursor += e.blocks.iter().map(|b| b.comp).sum::<u64>();
        }
    }
    // Seek-Table bauen.
    let mut index: Vec<u8> = Vec::new();
    for e in &entries {
        put_u16(&mut index, e.path.len() as u16);
        index.extend_from_slice(e.path.as_bytes());
        index.push(e.method.as_u8());
        index.push(0); // reserviert (flags)
        put_u16(&mut index, 0); // reserviert
        put_u64(&mut index, e.size());
        put_u32(&mut index, e.blocks.len() as u32);
        for b in &e.blocks {
            put_u64(&mut index, b.comp);
            put_u32(&mut index, b.plain);
        }
        index.extend_from_slice(&e.sha256);
    }
    let index_offset = data.len() as u64;
    let index_len = index.len() as u64;
    // Footer (64 B, fest).
    let mut footer: Vec<u8> = Vec::with_capacity(FOOTER_LEN as usize);
    footer.extend_from_slice(MAGIC);
    put_u32(&mut footer, VERSION);
    put_u32(&mut footer, opts.block_size);
    put_u64(&mut footer, entries.len() as u64);
    put_u64(&mut footer, index_offset);
    put_u64(&mut footer, index_len);
    put_u64(&mut footer, index_offset); // data_end == index_offset
    put_u64(&mut footer, 0); // reserviert, muss 0 sein
    footer.resize(FOOTER_LEN as usize, 0);
    let mut f = File::create(out).with_context(|| format!("Anlegen {out:?}"))?;
    f.write_all(&data)?;
    f.write_all(&index)?;
    f.write_all(&footer)?;
    f.flush()?;
    Ok(entries.len())
}

// ---------- Leser ----------

/// Ein geöffnetes Archiv mit Seek-Table im Speicher; Daten werden
/// punktuell gelesen (Zufallszugriff ohne Totalentpacken).
pub struct Archive {
    file: File,
    pub block_size: u32,
    pub entries: Vec<Entry>,
    lookup: BTreeMap<String, usize>,
}

impl Archive {
    /// Öffnet ein Archiv: Footer prüfen, Seek-Table einlesen.
    pub fn open(path: &Path) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("Öffnen {path:?}"))?;
        let len = file.metadata()?.len();
        if len < FOOTER_LEN {
            bail!("{path:?}: zu kurz für RPAK1");
        }
        file.seek(SeekFrom::End(-(FOOTER_LEN as i64)))?;
        let mut footer = [0u8; FOOTER_LEN as usize];
        file.read_exact(&mut footer)?;
        let mut r = Reader::new(&footer);
        if r.take(8)? != MAGIC {
            bail!("{path:?}: keine RPAK1-Magie");
        }
        let version = r.u32()?;
        if version != VERSION {
            bail!("{path:?}: Version {version} nicht unterstützt");
        }
        let block_size = r.u32()?;
        let count = r.u64()?;
        let index_offset = r.u64()?;
        let index_len = r.u64()?;
        let data_end = r.u64()?;
        let reserved = r.u64()?;
        if reserved != 0
            || data_end != index_offset
            || index_offset.checked_add(index_len) != Some(len - FOOTER_LEN)
        {
            bail!("{path:?}: Footer-Widerspruch");
        }
        file.seek(SeekFrom::Start(index_offset))?;
        let mut index = vec![0u8; index_len as usize];
        file.read_exact(&mut index)?;
        // Guete gegen böse Tabellen (Sicherheitsphase 2026-12-13): jeder
        // Eintrag kostet im Seek-Table mindestens 51 Bytes — ein Footer,
        // der mehr verspricht, ist gelogen und würde hier blind allozieren.
        if count > index_len / 51 {
            bail!("Seek-Table zu klein für {count} Einträge");
        }
        let mut entries = Vec::with_capacity(count as usize);
        let mut ir = Reader::new(&index);
        for _ in 0..count {
            let plen = ir.u16()? as usize;
            let path = String::from_utf8(ir.take(plen)?.to_vec())
                .with_context(|| "Seek-Table: Pfad kein UTF-8")?;
            // Pfadgüte (ZIP-Slip-Gatter): der Schreiber lässt nur relative
            // Slash-Pfade ohne ..- und leere Komponenten zu — der Leser
            // muss dieselbe Regel fordern, sonst schreibt extract() jedes
            // präparierte Archiv quer über die Festplatte.
            if !pfad_zulaessig(&path) {
                bail!("{path:?}: unerlaubter Pfad im Seek-Table");
            }
            let method = Method::from_u8(ir.u8()?)?;
            let _flags = ir.u8()?;
            let _reserved = ir.u16()?;
            let size = ir.u64()?;
            let nblocks = ir.u32()?;
            let mut blocks = Vec::with_capacity(nblocks.min(1 << 16) as usize);
            for _ in 0..nblocks {
                let comp = ir.u64()?;
                let plain = ir.u32()?;
                match method {
                    // Stored-Blöcke sind bytegleich — wer comp != plain
                    // tabelliert, bringt jede Zufallslesung aus dem Rand.
                    Method::Stored => {
                        if comp != plain as u64 {
                            bail!("{path}: Stored-Block widerspricht sich ({comp} != {plain})");
                        }
                    }
                    // Zstd-Bremsklotz: echtes Material bleibt weit unter
                    // 1024× Dehnung; dahinter sitzt der Bomben-Typ, der
                    // hier sonst den RAM auffrisst.
                    Method::Zstd => {
                        if plain as u64 > 1_048_576 + comp.saturating_mul(1024) {
                            bail!("{path}: Zstd-Block unverhältnismäßig ({comp} → {plain})");
                        }
                    }
                }
                blocks.push(Block { comp, plain });
            }
            let sum: u64 = blocks.iter().map(|b| b.plain as u64).sum();
            if sum != size {
                bail!("{path}: Seek-Table widerspricht sich (size {size} != {sum})");
            }
            let mut sha256 = [0u8; 32];
            sha256.copy_from_slice(ir.take(32)?);
            let entry = Entry {
                path,
                method,
                sha256,
                blocks,
                data_start: 0,
            };
            // Datenanfang: kumulierte kompilierte Größen in Tabellenordnung.
            entries.push(entry);
        }
        if ir.pos != index.len() {
            bail!("{path:?}: Seek-Table hat Rest bytes");
        }
        // Datenanfangsstellen rekonstruieren.
        let mut cursor = 0u64;
        for e in &mut entries {
            e.data_start = cursor;
            cursor += e.blocks.iter().map(|b| b.comp).sum::<u64>();
        }
        if cursor != data_end {
            bail!("{path:?}: Datengröße passt nicht zum Footer");
        }
        // Sortierung nach Pfad ist Vertragsbestandteil.
        if entries.windows(2).any(|w| w[0].path >= w[1].path) {
            bail!("{path:?}: Seek-Table nicht sortiert");
        }
        let lookup = entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.path.clone(), i))
            .collect();
        Ok(Self {
            file,
            block_size,
            entries,
            lookup,
        })
    }

    /// Sucht einen Eintrag.
    pub fn entry(&self, path: &str) -> Option<&Entry> {
        self.lookup.get(path).map(|i| &self.entries[*i])
    }

    /// Liest eine komplette Datei und prüft dabei SHA-256.
    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        let Some(idx) = self.lookup.get(path).copied() else {
            bail!("kein Eintrag {path:?} im Archiv");
        };
        let e = self.entries[idx].clone();
        // Reservierung gedeckelt: die Tabelle darf Größen lügen lassen,
        // die echte Datei endet längst — die Endprüfung unten zählt mit.
        let mut out = Vec::with_capacity(e.size().min(32 << 20) as usize);
        let mut off = e.data_start;
        for b in &e.blocks {
            let mut blob = vec![0u8; b.comp as usize];
            self.file.seek(SeekFrom::Start(off))?;
            self.file.read_exact(&mut blob)?;
            off += b.comp;
            let plain = match e.method {
                Method::Stored => blob,
                Method::Zstd => {
                    // ruzstd (reines Rust, wie im Kern) versteht die
                    // Frames von zstd; Obergrenze gegen böse Tabellen.
                    let mut buf = Vec::with_capacity((b.plain as u64 + 64).min(8 << 20) as usize);
                    let mut d = ruzstd::decoding::StreamingDecoder::new(&blob[..])
                        .with_context(|| format!("ruzstd {path:?}"))?;
                    d.read_to_end(&mut buf)?;
                    if buf.len() != b.plain as usize {
                        bail!("{path:?}: Blockgröße {b:?} passt nicht");
                    }
                    buf
                }
            };
            out.extend_from_slice(&plain);
        }
        if out.len() as u64 != e.size() {
            bail!("{path:?}: gelesene Größe passt nicht zum Seek-Table");
        }
        if sha256(&out) != e.sha256 {
            bail!("{path:?}: SHA-256-Fehler (Archiv beschädigt?)");
        }
        Ok(out)
    }

    /// Zufallslesung: nur die betroffenen Blöcke werden entpackt.
    pub fn read_range(&mut self, path: &str, off: u64, len: usize) -> Result<Vec<u8>> {
        let Some(idx) = self.lookup.get(path).copied() else {
            bail!("kein Eintrag {path:?} im Archiv");
        };
        let e = self.entries[idx].clone();
        let total = e.size();
        if off > total {
            bail!("{path:?}: Bereich hinter Dateiende ({off} > {total})");
        }
        let want = len.min(total.saturating_sub(off) as usize);
        let mut out = Vec::with_capacity(want);
        let mut file_off = 0u64; // Klartextposition des aktuellen Blocks
        let mut data_off = e.data_start;
        for b in &e.blocks {
            let block_end = file_off + b.plain as u64;
            if out.len() < want && off < block_end {
                let mut blob = vec![0u8; b.comp as usize];
                self.file.seek(SeekFrom::Start(data_off))?;
                self.file.read_exact(&mut blob)?;
                let plain = match e.method {
                    Method::Stored => blob,
                    Method::Zstd => {
                        let mut buf =
                            Vec::with_capacity((b.plain as u64 + 64).min(8 << 20) as usize);
                        let mut d = ruzstd::decoding::StreamingDecoder::new(&blob[..])
                            .with_context(|| format!("ruzstd {path:?}"))?;
                        d.read_to_end(&mut buf)?;
                        if buf.len() != b.plain as usize {
                            bail!("{path:?}: Blockgröße passt nicht");
                        }
                        buf
                    }
                };
                // Ränder zusätzlich an die echte Blocklänge binden — nach
                // der Öffnungs-Guete (Stored: comp == plain) nur doppelte
                // Sicherung, aber die Zufallslesung soll nie anfassen,
                // was der Tisch nicht deckt.
                let n = plain.len() as u64;
                let from = (off.max(file_off) - file_off).min(n);
                let to = ((off + want as u64).min(block_end) - file_off).clamp(from, n);
                out.extend_from_slice(&plain[from as usize..to as usize]);
            }
            file_off = block_end;
            data_off += b.comp;
            if out.len() >= want {
                break;
            }
        }
        Ok(out)
    }

    /// Prüft alle Dateien (Entpacken + SHA-Table gegenprüfen), ohne
    /// Ergebnisse zu behalten.
    pub fn verify(&mut self) -> Result<Vec<String>> {
        let paths: Vec<String> = self.entries.iter().map(|e| e.path.clone()).collect();
        let mut broken = Vec::new();
        for p in paths {
            if let Err(e) = self.read(&p) {
                broken.push(format!("{p}: {e}"));
            }
        }
        Ok(broken)
    }
}

// ---------- Mount (Overlay-Stapel) ----------

/// Stapel aus Archiven: das zuletzt montierte gewinnt bei
/// gleichen Pfaden (Patches oben drauf).
pub struct Mount {
    archives: Vec<Archive>,
    /// Pfad -> Index des obersten Archivs mit diesem Eintrag.
    top: BTreeMap<String, usize>,
}

impl Mount {
    /// Montiert Archive in gegebener Reihenfolge (Basis zuerst).
    pub fn open(paths: &[PathBuf]) -> Result<Self> {
        let mut archives = Vec::with_capacity(paths.len());
        let mut top = BTreeMap::new();
        for p in paths {
            let a = Archive::open(p)?;
            let i = archives.len();
            for e in &a.entries {
                top.insert(e.path.clone(), i);
            }
            archives.push(a);
        }
        Ok(Self { archives, top })
    }

    /// true, wenn der Pfad in irgendeinem montierten Archiv liegt.
    pub fn contains(&self, path: &str) -> bool {
        self.top.contains_key(path)
    }

    /// SHA-256 des sichtbaren Eintrags aus dem Seek-Table (ohne Lesen).
    pub fn entry_sha(&self, path: &str) -> Option<[u8; 32]> {
        let (ai, ei) = self.locate(path)?;
        Some(self.archives[ai].entries[ei].sha256)
    }

    /// Klartextgröße, wenn vorhanden.
    pub fn size(&self, path: &str) -> Option<u64> {
        let (ai, ei) = self.locate(path)?;
        Some(self.archives[ai].entries[ei].size())
    }

    /// Alle sichtbaren Pfade (Oberstes gewinnt), sortiert.
    pub fn list(&self) -> Vec<String> {
        self.top.keys().cloned().collect()
    }

    /// Liest eine Datei aus dem obersten Archiv, das sie enthält.
    pub fn read(&mut self, path: &str) -> Result<Vec<u8>> {
        let (ai, _) = self
            .locate(path)
            .with_context(|| format!("{path:?} nicht im Mount"))?;
        self.archives[ai].read(path)
    }

    /// Zufallslesung aus dem obersten Treffer.
    pub fn read_range(&mut self, path: &str, off: u64, len: usize) -> Result<Vec<u8>> {
        let (ai, _) = self
            .locate(path)
            .with_context(|| format!("{path:?} nicht im Mount"))?;
        self.archives[ai].read_range(path, off, len)
    }

    /// Extrahiert den sichtbaren Stand nach `dest` (überschreibt).
    pub fn extract(&mut self, dest: &Path) -> Result<usize> {
        let paths = self.list();
        std::fs::create_dir_all(dest)?;
        for p in &paths {
            let bytes = self.read(p)?;
            let full = dest.join(p);
            if let Some(dir) = full.parent() {
                std::fs::create_dir_all(dir)?;
            }
            File::create(&full)?.write_all(&bytes)?;
        }
        Ok(paths.len())
    }

    fn locate(&self, path: &str) -> Option<(usize, usize)> {
        let ai = *self.top.get(path)?;
        let ei = self.archives[ai].lookup.get(path).copied()?;
        Some((ai, ei))
    }
}
