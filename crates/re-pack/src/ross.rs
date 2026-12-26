//! Ross-Export: das Install-Paket `.rpp` (Ross Program Package).
//!
//! Benutzer-Anweisung vom 2026-12-20: die Engine unterstützt Ross
//! (`Projekt/os/ross`) von Anfang an — der Export übernimmt darum das
//! Paketformat, das Ross einsetzt. Dieses Modul ist die redliche
//! Spiegelung von `rossmod::container` (Format `RPP1`) und von
//! `rossmod::manifest` (der strenge, flache TOML-Ausschnitt, den Ross
//! WIRKLICH parsen kann — `[Sektionen]` kennt der Ross-Parser M1 noch
//! nicht und lehnt unbekannte Zeilen ab).
//!
//! Layout (alles little-endian, Spiegel der Ross-Quelle):
//!
//! ```text
//! "RPP1" | manifest_len u32 | manifest | n_files u32 |
//!   [ path_len u16 | path | data_len u32 | data ]* |
//!   sig_block_len u32 | sig_block
//! sig_block = key_id_len u16 | key_id | sig
//! ```
//!
//! Signiert wird der Bereich vom Anfang bis (ausschließlich)
//! `sig_block_len`. Die Krypto-Haken sind, wie bei Ross selbst, Traits:
//! der Produktions-Backend (ed25519 + BLAKE3) kommt mit der
//! Krypto-Freigabe (Ross docs/08); bis dahin sind [`Sha256`] der
//! Digest-Platzhalter und [`DevSigner`] die Platzhalter-Signatur —
//! Mechanik real, Vertrauen nie.
//!
//! Die Beziehung zum Hausformat: `.rpak` (RPAK1, [`crate`]) bleibt das
//! montierbare Spieldaten-Archiv; `.rpp` ist das INSTALL-Paket darum
//! herum — manifest.toml plus die Dateien der Auslage (Rpakete,
//! ausführbare Last, Icon). Ein Spiel für Ross exportieren heißt:
//! die `assemble`-Auslage durch [`export`] in ein `.rpp` legen.
//!
//! Zwei ABIs kennt das Modul: das Grund-ABI `ross/1` (die fünf flachen
//! Felder) und `ross/2` (Ross M12) mit dem signierten **Datei-Verzeichnis**
//! — [`Dateizweck`], [`Datei`]-Einträge, Top-Level-Feld `einstieg`. Eine
//! Engine lädt dann **nach Zweck**, nie nach Endung (§17). [`DateiKatalog`]
//! ist die Laufzeit-Leseansicht, [`pruefe_verzeichnis`] die fail-closed-
//! Prüfung der Deklaration gegen den echten Container.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};

use crate::{collect_tree, sha_of};

/// Magie + Formatversion am Containeranfang (Spiegel zu Ross).
pub const MAGIC: &[u8; 4] = b"RPP1";

/// Grenzen gegen böswillige Header — dieselben Kappen wie Ross: jeder
/// Wert wird gegen die Pufferlänge geprüft, diese Kappen nur gegen
/// Wahnsinnige mit riesigen Bildern.
const MAX_MANIFEST: usize = 1 << 20; // 1 MiB
const MAX_FILES: usize = 10_000;
const MAX_SIG_BLOCK: usize = 4096;

/// Das Grund-ABI, das Ross M1 versteht (nur die fünf flachen Felder).
pub const SUPPORTED_ABI: &str = "ross/1";
/// Das Datei-/Zweck-ABI (Ross M12): einführt `einstieg` und `[[datei]]`.
/// Ein `ross/1`-Leser lehnt diese Felder ab — darum schreibt der Export sie
/// nur, wenn das Manifest sich selbst über `abi = "ross/2"` erklärt.
pub const ABI_DATEIZWECK: &str = "ross/2";

// ---------- Krypto-Haken (Spiegel der Ross-Traits) ----------

/// Der austauschbare Hash-Haken über beliebige Bytes.
pub trait Digester {
    fn digest(&self, data: &[u8]) -> [u8; 32];
}

/// Erzeugt Signaturen (nur im Export-/Verleger-Lauf nötig).
pub trait Signer {
    fn key_id(&self) -> Vec<u8>;
    fn sign(&self, digest: &[u8; 32]) -> Vec<u8>;
}

/// Prüft eine Signatur gegen den Vertrauensanker (Ross: Verlegerliste).
pub trait SignatureVerifier {
    /// true nur, wenn `sig` zu `digest` passt UND `key_id` beglaubigt ist.
    fn verify(&self, key_id: &[u8], digest: &[u8; 32], sig: &[u8]) -> bool;
}

/// Platzhalter-Digester: SHA-256, derselbe Hash, den der Seek-Table
/// führt. Ross steigt mit der Krypto-Freigabe auf BLAKE3 — der Haken
/// bleibt derselbe, das Paketformat wächst nicht mit.
pub struct Sha256;

impl Digester for Sha256 {
    fn digest(&self, data: &[u8]) -> [u8; 32] {
        sha_of(data)
    }
}

/// Platzhalter-Signierer für Tests und Eigenbau: Signatur = Digest-Echo
/// (dieselbe Spielerei wie Ross' Toy-Backend). KEIN Ernst — bis zur
/// Krypto-Freigabe ist das die MECHANIK ohne das Vertrauen.
pub struct DevSigner {
    pub key_id: Vec<u8>,
}

impl DevSigner {
    pub fn new(key_id: &str) -> Self {
        Self {
            key_id: key_id.as_bytes().to_vec(),
        }
    }
}

impl Signer for DevSigner {
    fn key_id(&self) -> Vec<u8> {
        self.key_id.clone()
    }

    fn sign(&self, digest: &[u8; 32]) -> Vec<u8> {
        digest.to_vec()
    }
}

/// Spiegel von [`DevSigner`] zum Prüfen von Eigenbau-Paketen: gilt nur,
/// wenn Schlüsselkennung und Echo zueinander passen.
pub struct DevVerifier {
    pub key_id: Vec<u8>,
}

impl DevVerifier {
    pub fn new(key_id: &str) -> Self {
        Self {
            key_id: key_id.as_bytes().to_vec(),
        }
    }
}

impl SignatureVerifier for DevVerifier {
    fn verify(&self, key_id: &[u8], digest: &[u8; 32], sig: &[u8]) -> bool {
        key_id == self.key_id && sig == digest
    }
}

/// Toy-Verifier, der nur das Echo prüft und die Schlüsselkennung offenlässt.
/// Er ist ausschließlich für [`PublisherVerifier`] gedacht: Ohne die Liste
/// wäre dies kein Vertrauensanker, sondern nur der bekannte Toy-Backend.
pub struct DevEchoVerifier;

impl SignatureVerifier for DevEchoVerifier {
    fn verify(&self, key_id: &[u8], digest: &[u8; 32], sig: &[u8]) -> bool {
        !key_id.is_empty() && sig == digest
    }
}

// ---------- Verlegerliste (Spiegel von Ross `verlag`) ----------

/// Größte Länge einer beglaubigten Schlüsselkennung (Bytes).
pub const PUBLISHER_KEY_MAX: usize = 32;
/// Größte Länge eines Herausgeber-Namens (Bytes; bei ASCII gleich Zeichen).
pub const PUBLISHER_NAME_MAX: usize = 48;

#[derive(Clone, PartialEq, Eq, Debug)]
struct PublisherEntry {
    key_id: Vec<u8>,
    name: String,
}

/// Beglaubigte Schlüssel → Herausgeber-Namen, wie Ross' `Verlegerliste`.
///
/// Der Name ist nur ein Anzeigewert. Der Vertrauensanker bleibt der exakt
/// beglaubigte Schlüssel; ein Name im Paket oder in der Dateiname-Endung
/// hat hier keinen Einfluss.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PublisherList {
    entries: Vec<PublisherEntry>,
}

impl PublisherList {
    pub fn new() -> Self {
        Self::default()
    }

    /// Nimmt einen Schlüssel auf. Die Grenzen sind hart und entsprechen
    /// Ross: 1..=32 Bytes druckbares ASCII für den Schlüssel,
    /// 1..=48 Bytes druckbares ASCII für den Namen, kein Doppelschlüssel.
    pub fn add(&mut self, key_id: &[u8], name: &str) -> Result<()> {
        if key_id.is_empty()
            || key_id.len() > PUBLISHER_KEY_MAX
            || !key_id.iter().all(|b| b.is_ascii_graphic() || *b == b' ')
        {
            bail!("rpp: Verleger-Schlüssel unzulässig (1..={PUBLISHER_KEY_MAX} Bytes, druckbares ASCII)");
        }
        if name.is_empty()
            || name.len() > PUBLISHER_NAME_MAX
            || !name.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        {
            bail!(
                "rpp: Verleger-Name unzulässig (1..={PUBLISHER_NAME_MAX} Bytes, druckbares ASCII)"
            );
        }
        if self.entries.iter().any(|e| e.key_id == key_id) {
            bail!("rpp: doppelter Verleger-Schlüssel");
        }
        self.entries.push(PublisherEntry {
            key_id: key_id.to_vec(),
            name: name.to_string(),
        });
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Der einzige Weg zu einem Herausgeber-Namen: ein exakt beglaubigter
    /// Schlüssel. Unbeglaubigte Schlüssel bleiben `None`.
    pub fn publisher(&self, key_id: &[u8]) -> Option<&str> {
        self.entries
            .iter()
            .find(|e| e.key_id == key_id)
            .map(|e| e.name.as_str())
    }

    /// Strenge lokale Listendatei: eine Zeile `key_id<TAB>Herausgeber`,
    /// leere Zeilen werden ignoriert. Keine Kommentare, kein Quoting und
    /// kein Trimmen — beides würde Schlüssel oder Namen still verändern.
    /// CRLF wird als Zeilenende akzeptiert.
    pub fn parse(input: &str) -> Result<Self> {
        let mut list = Self::new();
        let mut lines = input.split('\n').peekable();
        let mut line_no = 0usize;
        while let Some(raw) = lines.next() {
            line_no += 1;
            // Nur ein LF, optional mit einem vorangehenden CR, ist Zeilenende.
            // Ein finales CR ohne LF bleibt im Wert und wird abgelehnt.
            let terminated = lines.peek().is_some();
            let line = if terminated {
                raw.strip_suffix('\r').unwrap_or(raw)
            } else {
                raw
            };
            if line.is_empty() {
                continue;
            }
            let mut fields = line.split('\t');
            let key_id = fields.next().unwrap_or_default();
            let Some(name) = fields.next() else {
                bail!(
                    "rpp: Verlegerliste Zeile {}: key_id<TAB>Herausgeber erwartet",
                    line_no
                );
            };
            if fields.next().is_some() {
                bail!(
                    "rpp: Verlegerliste Zeile {}: genau ein Tabulator erlaubt",
                    line_no
                );
            }
            list.add(key_id.as_bytes(), name)
                .with_context(|| format!("rpp: Verlegerliste Zeile {}", line_no))?;
        }
        Ok(list)
    }
}

/// Ein [`SignatureVerifier`], der zuerst die Beglaubigung prüft und erst
/// danach den eigentlichen Krypto-Verifier aufruft. Ein unbekannter
/// Schlüssel wird daher nicht an das Backend durchgereicht.
pub struct PublisherVerifier<'a, V> {
    publishers: &'a PublisherList,
    inner: &'a V,
}

impl<'a, V> PublisherVerifier<'a, V> {
    pub fn new(publishers: &'a PublisherList, inner: &'a V) -> Self {
        Self { publishers, inner }
    }
}

impl<V: SignatureVerifier> SignatureVerifier for PublisherVerifier<'_, V> {
    fn verify(&self, key_id: &[u8], digest: &[u8; 32], sig: &[u8]) -> bool {
        self.publishers.publisher(key_id).is_some() && self.inner.verify(key_id, digest, sig)
    }
}

// ---------- Pfadregeln (Spiegel von Ross `path_ok`) ----------

/// Nur relativ, nur druckbares ASCII (Leerzeichen erlaubt), kein `..`,
/// kein `.`, kein führendes `/`, keine leeren Segmente, höchstens
/// 255 Byte — Ross liest sonst nicht.
pub fn path_ok(p: &str) -> bool {
    let b = p.as_bytes();
    if b.is_empty() || b.len() > 255 || b[0] == b'/' {
        return false;
    }
    b.iter().all(|c| c.is_ascii_graphic() || *c == b' ')
        && p.split('/')
            .all(|seg| seg != ".." && seg != "." && !seg.is_empty())
}

// ---------- Container ----------

/// Geprüfter Inhalt eines Containers (von [`inspect`] zurückgegeben).
#[derive(Debug, PartialEq, Eq)]
pub struct Contents {
    pub manifest: Vec<u8>,
    pub entries: Vec<(String, Vec<u8>)>,
    pub sig_block: Vec<u8>,
}

fn take(at: usize, n: usize, buf: &[u8]) -> Result<&[u8]> {
    let Some(end) = at.checked_add(n) else {
        return Err(anyhow!("rpp: Länge läuft über"));
    };
    buf.get(at..end)
        .ok_or_else(|| anyhow!("rpp: Schnitt über das Pufferende"))
}

fn take_u32(buf: &[u8], at: &mut usize) -> Result<usize> {
    let raw = take(*at, 4, buf)?;
    *at += 4;
    Ok(u32::from_le_bytes(raw.try_into().unwrap()) as usize)
}

fn take_u16(buf: &[u8], at: &mut usize) -> Result<usize> {
    let raw = take(*at, 2, buf)?;
    *at += 2;
    Ok(u16::from_le_bytes(raw.try_into().unwrap()) as usize)
}

/// Wandert über den Header bis zum Anfang des sig_block_len-Felds —
/// [`pack`] und [`verify_signature`] nutzen dieselbe Stelle.
fn content_end(buf: &[u8]) -> Result<usize> {
    if buf.len() < 12 || &buf[..4] != MAGIC {
        bail!("rpp: Magie fehlt (kein RPP1)");
    }
    let mut at = 4usize;
    let mlen = take_u32(buf, &mut at)?;
    take(at, mlen, buf)?;
    at += mlen;
    let n = take_u32(buf, &mut at)?;
    if n > MAX_FILES {
        bail!("rpp: n_files {n} über der Kappe {MAX_FILES}");
    }
    for _ in 0..n {
        let plen = take_u16(buf, &mut at)?;
        take(at, plen, buf)?;
        at += plen;
        let dlen = take_u32(buf, &mut at)?;
        take(at, dlen, buf)?;
        at += dlen;
    }
    Ok(at)
}

/// Verpackt Manifest und Dateien zu einem signierten `.rpp`-Blob.
/// Fehler statt stiller Header-Abschneidung: ein Bild, das die eigenen
/// Grenzen nicht einhält, wird nie geschrieben.
pub fn pack(
    manifest: &[u8],
    entries: &[(String, Vec<u8>)],
    digester: &dyn Digester,
    signer: &dyn Signer,
) -> Result<Vec<u8>> {
    if manifest.is_empty() || manifest.len() > MAX_MANIFEST {
        bail!("rpp: Manifestlänge {} unzulässig", manifest.len());
    }
    if entries.is_empty() || entries.len() > MAX_FILES {
        bail!("rpp: {} Dateien unzulässig", entries.len());
    }
    let mut body = Vec::new();
    body.extend_from_slice(MAGIC);
    let Ok(mlen) = u32::try_from(manifest.len()) else {
        bail!("rpp: Manifest passt nicht ins u32-Feld");
    };
    body.extend_from_slice(&mlen.to_le_bytes());
    body.extend_from_slice(manifest);
    let n = u32::try_from(entries.len()).expect("durch MAX_FILES gedeckelt");
    body.extend_from_slice(&n.to_le_bytes());
    for (path, data) in entries {
        if !path_ok(path) {
            bail!("rpp: Pfad unzulässig: {path:?}");
        }
        let Ok(dlen) = u32::try_from(data.len()) else {
            bail!("rpp: Datei {path:?} größer als 4 GiB (u32-Feld)");
        };
        body.extend_from_slice(&(path.len() as u16).to_le_bytes());
        body.extend_from_slice(path.as_bytes());
        body.extend_from_slice(&dlen.to_le_bytes());
        body.extend_from_slice(data);
    }
    let digest = digester.digest(&body);
    let sig = signer.sign(&digest);
    let id = signer.key_id();
    if id.is_empty() || id.len() > u16::MAX as usize {
        bail!("rpp: Schlüsselkennung unzulässig ({} Byte)", id.len());
    }
    let mut block = Vec::new();
    block.extend_from_slice(&(id.len() as u16).to_le_bytes());
    block.extend_from_slice(&id);
    block.extend_from_slice(&sig);
    if block.len() > MAX_SIG_BLOCK {
        bail!(
            "rpp: Signatursatz {} über der Kappe {MAX_SIG_BLOCK}",
            block.len()
        );
    }
    let slen = u32::try_from(block.len()).expect("durch MAX_SIG_BLOCK gedeckelt");
    body.extend_from_slice(&slen.to_le_bytes());
    body.extend_from_slice(&block);
    Ok(body)
}

/// Streng parsen: Struktur, Pfade, Längen — ohne Krypto (Spiegel zu
/// Ross `inspect`). Doppelte Pfade sind verboten: die Entpack-Reihenfolge
/// darf nie entscheiden, welche Fassung gilt.
pub fn inspect(buf: &[u8]) -> Result<Contents> {
    if buf.len() < 12 || &buf[..4] != MAGIC {
        bail!("rpp: Magie fehlt (kein RPP1)");
    }
    let mut at = 4usize;
    let mlen = take_u32(buf, &mut at)?;
    if mlen == 0 || mlen > MAX_MANIFEST {
        bail!("rpp: Manifestlänge {mlen} unzulässig");
    }
    let manifest = take(at, mlen, buf)?.to_vec();
    at += mlen;
    let n = take_u32(buf, &mut at)?;
    if n == 0 || n > MAX_FILES {
        bail!("rpp: {n} Dateien unzulässig");
    }
    let mut entries = Vec::new();
    for _ in 0..n {
        let plen = take_u16(buf, &mut at)?;
        let path_raw = take(at, plen, buf)?;
        at += plen;
        let Ok(path) = std::str::from_utf8(path_raw) else {
            bail!("rpp: Pfad kein UTF-8");
        };
        if !path_ok(path) {
            bail!("rpp: Pfad unzulässig: {path:?}");
        }
        let dlen = take_u32(buf, &mut at)?;
        let data = take(at, dlen, buf)?.to_vec();
        at += dlen;
        entries.push((path.to_string(), data));
    }
    {
        let mut pfade: Vec<&str> = entries.iter().map(|(p, _)| p.as_str()).collect();
        pfade.sort_unstable();
        if pfade.windows(2).any(|w| w[0] == w[1]) {
            bail!("rpp: doppelter Pfad");
        }
    }
    let slen = take_u32(buf, &mut at)?;
    if slen == 0 || slen > MAX_SIG_BLOCK {
        bail!("rpp: Signatursatzlänge {slen} unzulässig");
    }
    let sig_block = take(at, slen, buf)?.to_vec();
    at += slen;
    if at != buf.len() {
        bail!("rpp: {} Byte Schweif nach dem Signatursatz", buf.len() - at);
    }
    Ok(Contents {
        manifest,
        entries,
        sig_block,
    })
}

/// Der Signatursatz zerlegt: (key_id, sig).
pub fn sig_block_parts(block: &[u8]) -> Result<(&[u8], &[u8])> {
    if block.len() < 2 {
        bail!("rpp: Signatursatz zu kurz");
    }
    let idlen = u16::from_le_bytes(block[..2].try_into().unwrap()) as usize;
    if 2 + idlen > block.len() {
        bail!("rpp: Schlüsselkennung ragt aus dem Signatursatz");
    }
    Ok((&block[2..2 + idlen], &block[2 + idlen..]))
}

/// Signatur prüfen: Digest über den Inhalt neu berechnen, Verifier
/// fragen. Prüft ZUERST die Signatur — erst danach darf jemand
/// [`inspect`] auswerten (die Reihenfolge ist Sicherheitsentscheidung).
pub fn verify_signature(
    buf: &[u8],
    verifier: &dyn SignatureVerifier,
    digester: &dyn Digester,
) -> Result<()> {
    let end = content_end(buf)?;
    let contents = inspect(buf)?;
    let (key_id, sig) = sig_block_parts(&contents.sig_block)?;
    let d = digester.digest(&buf[..end]);
    if !verifier.verify(key_id, &d, sig) {
        bail!("rpp: Signatur verworfen");
    }
    Ok(())
}

// ---------- Manifest (der strenge flache Ausschnitt, den Ross parst) ----------

/// Die vier Schutzklassen von Ross §5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Core,
    System,
    Standard,
    Optional,
}

impl Class {
    pub fn as_str(&self) -> &'static str {
        match self {
            Class::Core => "core",
            Class::System => "system",
            Class::Standard => "standard",
            Class::Optional => "optional",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "core" => Class::Core,
            "system" => Class::System,
            "standard" => Class::Standard,
            "optional" => Class::Optional,
            _ => bail!("rpp: Klasse {s:?} unbekannt"),
        })
    }
}

/// Umgekehrte Punkt-Notation, mindestens zwei Segmente (`game.raider`),
/// 3..=64 Byte, kleingebunden, Segmente starten mit Kleinbuchstaben —
/// exakt die Ross-Regel, damit der Export nie ein Bild schreibt, das
/// Ross ablehnt.
pub fn valid_name(s: &str) -> bool {
    if s.len() < 3 || s.len() > 64 || !s.contains('.') {
        return false;
    }
    s.split('.').all(|seg| {
        let mut chars = seg.chars();
        match chars.next() {
            Some(c) if c.is_ascii_lowercase() => seg
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'),
            _ => false,
        }
    })
}

/// Genau `x.y.z`, dezimal, keine Leerzeichen, keine führenden Nullen.
pub fn valid_version(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.len() <= 9
                && p.bytes().all(|b| b.is_ascii_digit())
                && !(p.len() > 1 && p.starts_with('0'))
        })
}

/// Capability-Namen wie bei Ross: 1..=32 Byte,
/// Kleinbuchstaben/Ziffern/`._-`.
pub fn valid_capability(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-')
        })
}

// ---------- Datei-Zweck (Spiegel von `rosslib::Dateizweck`, Ross M12) ----------

/// Der deklarierte **Zweck** einer Datei im Paket (Ross `rosslib::Dateizweck`).
/// Er **ersetzt das Raten nach Endung** und erbt so die §17-Lehre: einer Datei
/// wird nie aufgrund ihres Namens vertraut, sondern nur aufgrund des im
/// signierten Manifests deklarierten Zwecks. Die Kleinschreibungs-Kennungen
/// sind die Manifest-Syntax (Spiegel zu `Dateizweck::as_str`/`aus_kennung`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dateizweck {
    /// Die startbare Datei (die `.rex`). Die einzige, die ausgeführt wird.
    Einstieg,
    /// Mitgeführte Bibliothek — wird geladen, nicht direkt gestartet.
    Bibliothek,
    /// Asset (Bild, Ton, Mesh, Textur).
    Ressource,
    /// KI-Modell-Gewichte.
    Modell,
    /// GPU-Programm (nur über die Grafik-Pipeline).
    Shader,
    /// Vorgaben des Pakets.
    Konfiguration,
    /// Locale-/Übersetzungstexte.
    Uebersetzung,
    /// Anzeigebild für Desktop/Raster.
    Icon,
    /// Rechts-/Quellennachweis.
    Lizenz,
    /// Spielstand-/Cache-Schema, Datendatei.
    Daten,
    /// Deklariert, aber ohne Sonderbehandlung.
    Sonstiges,
}

impl Dateizweck {
    /// Kanonische Kleinschreibungs-Kennung (Manifest-Wert).
    pub fn as_str(self) -> &'static str {
        match self {
            Dateizweck::Einstieg => "einstieg",
            Dateizweck::Bibliothek => "bibliothek",
            Dateizweck::Ressource => "ressource",
            Dateizweck::Modell => "modell",
            Dateizweck::Shader => "shader",
            Dateizweck::Konfiguration => "konfiguration",
            Dateizweck::Uebersetzung => "uebersetzung",
            Dateizweck::Icon => "icon",
            Dateizweck::Lizenz => "lizenz",
            Dateizweck::Daten => "daten",
            Dateizweck::Sonstiges => "sonstiges",
        }
    }

    /// Kennung → Zweck. Streng: nur die bekannte Kleinschreibung, sonst `None`
    /// (ein unbekannter Zweck darf nie stillschweigend als harmlos gelten).
    pub fn aus_kennung(s: &str) -> Option<Dateizweck> {
        Some(match s {
            "einstieg" => Dateizweck::Einstieg,
            "bibliothek" => Dateizweck::Bibliothek,
            "ressource" => Dateizweck::Ressource,
            "modell" => Dateizweck::Modell,
            "shader" => Dateizweck::Shader,
            "konfiguration" => Dateizweck::Konfiguration,
            "uebersetzung" => Dateizweck::Uebersetzung,
            "icon" => Dateizweck::Icon,
            "lizenz" => Dateizweck::Lizenz,
            "daten" => Dateizweck::Daten,
            "sonstiges" => Dateizweck::Sonstiges,
            _ => return None,
        })
    }

    /// §17 / Grundregel: Nur der Einstieg wird ausgeführt.
    pub fn ist_ausfuehrbar(self) -> bool {
        matches!(self, Dateizweck::Einstieg)
    }
}

/// Ein Datei-Eintrag des Verzeichnisses (`ross/2`): Pfad + Zweck + optionaler
/// Einzel-Hash (Spiegel zu `rossmod::manifest::Datei`). Der Hash ist erst mit
/// der Krypto-Wurzel real; Pflicht ist er nicht — der Parser erkennt nur die Form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datei {
    pub pfad: String,
    pub zweck: Dateizweck,
    pub sha256: Option<String>,
}

/// Pfadregel **innerhalb** eines Pakets (Spiegel zu Ross `valid_path`, M12):
/// druckbares ASCII + Leerzeichen, relativer POSIX-Pfad, keine Flucht nach
/// außen (kein führendes/endendes `/`, kein `.`/`..`-Segment, kein `\`, keine
/// Doppelslash), höchstens 256 Byte. Ein Pfad, der den Paktkontext verlässt,
/// darf nie deklariert werden.
fn manifest_pfad_ok(p: &str) -> bool {
    if p.is_empty() || p.len() > 256 || !p.is_ascii() {
        return false;
    }
    if p.starts_with('/') || p.ends_with('/') || p.contains("//") || p.contains('\\') {
        return false;
    }
    p.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != "..")
        && p.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
}

/// 64-stelliger Hex-Wert in Kleinschreibung (SHA-256), Spiegel zu Ross.
fn ist_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Ein Export-Manifest: die vier Pflichtfelder plus die (optionalen)
/// Capability-Bitten. Die Zielbild-Sektionen `[iface] [role] [grant]`
/// (abi-Versionierung, Scope, Identität) parsen erst künftige
/// Ross-Stufen — der M1-Parser lehnt sie als unbekannte Zeilen ab,
/// darum schreibt der Export, was Ross heute schon gilt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub class: Class,
    pub abi: String,
    pub capabilities: Vec<String>,
    /// Der deklarierte Starteinstieg (nur `ross/2`); sonst `None`.
    pub einstieg: Option<String>,
    /// Das Datei-Verzeichnis (nur `ross/2`); sonst leer.
    pub dateien: Vec<Datei>,
}

impl Manifest {
    /// Frisches Spiele-Manifest: `class = optional` — nachinstalliert,
    /// im Nutzerordner, die Ross-Klasse für Spiele (§5). Zwecklos (`ross/1`):
    /// ohne deklarierten Einstieg und ohne Datei-Verzeichnis.
    pub fn new(name: &str, version: &str) -> Self {
        Self {
            name: name.to_string(),
            version: version.to_string(),
            class: Class::Optional,
            abi: SUPPORTED_ABI.to_string(),
            capabilities: Vec::new(),
            einstieg: None,
            dateien: Vec::new(),
        }
    }

    /// Ein Spiele-Manifest mit deklariertem Datei-Verzeichnis: hebt die ABI auf
    /// [`ABI_DATEIZWECK`] (`ross/2`) und setzt `einstieg`/`dateien` aus einer
    /// [`Verzeichnis`]-Deklaration. Das ist der Autoren-Weg zu `ross/2` — der
    /// Zweck kommt aus der Deklaration, nie aus einer Dateiendung geraten (§17).
    /// Überlässt `class` bei `Optional`; der Aufrufer stellt die Capabilities ein.
    pub fn mit_verzeichnis(name: &str, version: &str, verzeichnis: &Verzeichnis) -> Self {
        Self {
            name: name.to_string(),
            version: version.to_string(),
            class: Class::Optional,
            abi: ABI_DATEIZWECK.to_string(),
            capabilities: Vec::new(),
            einstieg: verzeichnis.einstieg.clone(),
            dateien: verzeichnis.dateien.clone(),
        }
    }

    /// Prüft jedes Feld gegen die Ross-Regeln — der Export scheitert
    /// lieber hier als vor der Verlegerliste. Für `ross/2` gilt zusätzlich die
    /// Strenge von Ross' `manifest::parse`: Einstieg vorhanden, Verzeichnis
    /// nicht leer, jeder Pfad paket-gültig; die Zweck-Felder sind im Grund-ABI
    /// (`ross/1`) verboten (`FeldNichtInAbi`).
    pub fn validate(&self) -> Result<()> {
        if !valid_name(&self.name) {
            bail!(
                "rpp: Name {:?} verletzt die Ross-Regel (umgekehrte Punkt-Notation, klein)",
                self.name
            );
        }
        if !valid_version(&self.version) {
            bail!(
                "rpp: Version {:?} muss x.y.z sein (keine führenden Nullen)",
                self.version
            );
        }
        let ist_v2 = self.abi == ABI_DATEIZWECK;
        if self.abi != SUPPORTED_ABI && !ist_v2 {
            bail!(
                "rpp: ABI {:?} — Ross kennt nur {SUPPORTED_ABI:?} und {ABI_DATEIZWECK:?}",
                self.abi
            );
        }
        for c in &self.capabilities {
            if !valid_capability(c) {
                bail!("rpp: Capability {c:?} unzulässig");
            }
        }
        if !ist_v2 {
            if self.einstieg.is_some() || !self.dateien.is_empty() {
                bail!("rpp: Zweck-Felder (einstieg/[[datei]]) gehören nur zu {ABI_DATEIZWECK:?}");
            }
            return Ok(());
        }
        let einstieg = self
            .einstieg
            .as_deref()
            .ok_or_else(|| anyhow!("rpp: {ABI_DATEIZWECK:?} ohne Feld \"einstieg\""))?;
        if !manifest_pfad_ok(einstieg) {
            bail!("rpp: Einstiegs-Pfad {einstieg:?} verlässt den Paktkontext");
        }
        if self.dateien.is_empty() {
            bail!("rpp: {ABI_DATEIZWECK:?} ohne [[datei]]-Verzeichnis");
        }
        let mut pfade: Vec<&str> = self.dateien.iter().map(|d| d.pfad.as_str()).collect();
        for d in &self.dateien {
            if !manifest_pfad_ok(&d.pfad) {
                bail!(
                    "rpp: deklarierter Pfad {:?} verlässt den Paktkontext",
                    d.pfad
                );
            }
            if let Some(h) = &d.sha256 {
                if !ist_sha256(h) {
                    bail!("rpp: sha256 {h:?} kein 64-stelliger Kleinbuchstaben-Hex");
                }
            }
        }
        pfade.sort_unstable();
        if pfade.windows(2).any(|w| w[0] == w[1]) {
            bail!("rpp: doppelter [[datei]]-Pfad im Manifest");
        }
        Ok(())
    }

    /// Schreibt das Manifest als Zeilen, die Ross' `manifest::parse`
    /// abnimmt: flache Schlüssel, keine Sektionen, keine unbekannten
    /// Felder. Die capabilities-Zeile fällt weg, wenn die Liste leer ist.
    /// Für `ross/2` folgen nach den Grundfeldern das `einstieg`-Feld und die
    /// wiederholten `[[datei]]`-Abschnitte — Top-Level-Felder vor den Blöcken,
    /// wie es Ross' Parser verlangt (nach dem ersten Blockheader gelten
    /// Schlüssel als Blockfelder).
    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("name = \"{}\"\n", self.name));
        out.push_str(&format!("version = \"{}\"\n", self.version));
        out.push_str(&format!("class = \"{}\"\n", self.class.as_str()));
        out.push_str(&format!("abi = \"{}\"\n", self.abi));
        if !self.capabilities.is_empty() {
            let liste: Vec<String> = self
                .capabilities
                .iter()
                .map(|c| format!("\"{c}\""))
                .collect();
            out.push_str(&format!("capabilities = [{}]\n", liste.join(", ")));
        }
        if let Some(e) = &self.einstieg {
            out.push_str(&format!("einstieg = \"{e}\"\n"));
        }
        for d in &self.dateien {
            out.push_str("\n[[datei]]\n");
            out.push_str(&format!("pfad = \"{}\"\n", d.pfad));
            out.push_str(&format!("zweck = \"{}\"\n", d.zweck.as_str()));
            if let Some(h) = &d.sha256 {
                out.push_str(&format!("sha256 = \"{h}\"\n"));
            }
        }
        out
    }
}

/// Sammelbehälter für einen offenen `[[datei]]`-Block — von [`manifest_parse`]
/// und [`verzeichnis_parse`] **gemeinsam** benutzt, damit die Zweck-Grammatik
/// nur an einer Stelle wohnt (kein zweites Maul, kein Drift).
#[derive(Default)]
struct Block {
    pfad: Option<String>,
    zweck: Option<Dateizweck>,
    sha256: Option<String>,
}

impl Block {
    /// Setzt ein Block-Feld (`pfad`/`zweck`/`sha256`); alles andere und jede
    /// Doppelung lehnt es streng ab. `was` benennt die Quelle in der Meldung.
    fn feld(&mut self, k: &str, v: &str, zeile: usize, was: &str) -> Result<()> {
        match k {
            "pfad" => {
                if self.pfad.is_some() {
                    bail!("rpp: {was}: doppelter Schlüssel \"pfad\" im Block");
                }
                let s = quoted(v, zeile)?;
                if !manifest_pfad_ok(s) {
                    bail!("rpp: {was}: Pfad {s:?} verlässt den Paktkontext");
                }
                self.pfad = Some(s.to_string());
            }
            "zweck" => {
                if self.zweck.is_some() {
                    bail!("rpp: {was}: doppelter Schlüssel \"zweck\" im Block");
                }
                let s = quoted(v, zeile)?;
                let Some(z) = Dateizweck::aus_kennung(s) else {
                    bail!("rpp: {was}: unbekannter Zweck {s:?}");
                };
                self.zweck = Some(z);
            }
            "sha256" => {
                if self.sha256.is_some() {
                    bail!("rpp: {was}: doppelter Schlüssel \"sha256\" im Block");
                }
                let s = quoted(v, zeile)?;
                if !ist_sha256(s) {
                    bail!("rpp: {was}: sha256 {s:?} kein 64-stelliger Kleinbuchstaben-Hex");
                }
                self.sha256 = Some(s.to_string());
            }
            other => bail!("rpp: {was}: Block-Feld {other:?} unbekannt"),
        }
        Ok(())
    }

    fn finish(self, was: &str) -> Result<Datei> {
        Ok(Datei {
            pfad: self
                .pfad
                .ok_or_else(|| anyhow!("rpp: {was}: [[datei]]-Block lässt \"pfad\" aus"))?,
            zweck: self
                .zweck
                .ok_or_else(|| anyhow!("rpp: {was}: [[datei]]-Block lässt \"zweck\" aus"))?,
            sha256: self.sha256,
        })
    }
}

/// Liest das Top-Level-Feld `einstieg` (nur ein paket-interner Pfad).
fn feld_einstieg(ein: &mut Option<String>, v: &str, zeile: usize, was: &str) -> Result<()> {
    if ein.is_some() {
        bail!("rpp: {was}: doppelter Schlüssel \"einstieg\"");
    }
    let s = quoted(v, zeile)?;
    if !manifest_pfad_ok(s) {
        bail!("rpp: {was}: Einstiegs-Pfad {s:?} verlässt den Paktkontext");
    }
    *ein = Some(s.to_string());
    Ok(())
}

/// Die gemeinsamen Pflichtregeln des Datei-Verzeichnisses: Einstieg vorhanden,
/// Verzeichnis nicht leer, kein Pfad doppelt. `was` benennt die Fehlerquelle.
fn pruefe_verzeichnis_felder(
    einstieg: &Option<String>,
    dateien: &[Datei],
    was: &str,
) -> Result<()> {
    if einstieg.is_none() {
        bail!("rpp: {was}: {ABI_DATEIZWECK} ohne Feld \"einstieg\"");
    }
    if dateien.is_empty() {
        bail!("rpp: {was}: {ABI_DATEIZWECK} ohne [[datei]]-Verzeichnis");
    }
    let mut pfade: Vec<&str> = dateien.iter().map(|d| d.pfad.as_str()).collect();
    pfade.sort_unstable();
    if pfade.windows(2).any(|w| w[0] == w[1]) {
        bail!("rpp: {was}: doppelter [[datei]]-Pfad");
    }
    Ok(())
}

/// Parst und validiert ein Manifest — Spiegel von Ross' strenger
/// Grammatik: flache `schluessel = wert`-Zeilen, Kommentare und Leeren
/// erlaubt, unbekannte Schlüssel und Sektionen verboten, Doppelungen
/// verboten, Pflichtfelder name/version/class/abi. `ross/2` trägt zusätzlich
/// das Datei-Verzeichnis (`einstieg` + `[[datei]]`); die Grammatik dafür teilt
/// es mit [`verzeichnis_parse`] (derselbe `Block`, dieselben Pflichtregeln).
pub fn manifest_parse(input: &str) -> Result<Manifest> {
    let was = "Manifest";
    let mut name: Option<String> = None;
    let mut version: Option<String> = None;
    let mut class: Option<Class> = None;
    let mut abi: Option<String> = None;
    let mut capabilities: Option<Vec<String>> = None;
    let mut einstieg: Option<String> = None;
    let mut dateien: Vec<Datei> = Vec::new();
    let mut cur: Option<Block> = None;

    for (i, raw) in input.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Abschnitts-Header: schließt den offenen Block und eröffnet einen neuen.
        if line == "[[datei]]" {
            if let Some(b) = cur.take() {
                dateien.push(b.finish(was)?);
            }
            cur = Some(Block::default());
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            bail!(
                "rpp: Manifest Zeile {}: kein schluessel = wert ({line:?})",
                i + 1
            );
        };
        let k = k.trim();
        let v = v.trim();

        // Innerhalb eines offenen Blocks: nur pfad/zweck/sha256 erlaubt.
        if let Some(b) = cur.as_mut() {
            b.feld(k, v, i + 1, was)?;
            continue;
        }

        match k {
            "name" => {
                if name.is_some() {
                    bail!("rpp: Manifest: doppelter Schlüssel \"name\"");
                }
                let s = quoted(v, i + 1)?;
                if !valid_name(s) {
                    bail!("rpp: Manifest: Name {s:?} verletzt die Ross-Regel");
                }
                name = Some(s.to_string());
            }
            "version" => {
                if version.is_some() {
                    bail!("rpp: Manifest: doppelter Schlüssel \"version\"");
                }
                let s = quoted(v, i + 1)?;
                if !valid_version(s) {
                    bail!("rpp: Manifest: Version {s:?} muss x.y.z sein");
                }
                version = Some(s.to_string());
            }
            "class" => {
                if class.is_some() {
                    bail!("rpp: Manifest: doppelter Schlüssel \"class\"");
                }
                class = Some(Class::parse(quoted(v, i + 1)?)?);
            }
            "abi" => {
                if abi.is_some() {
                    bail!("rpp: Manifest: doppelter Schlüssel \"abi\"");
                }
                let s = quoted(v, i + 1)?;
                if s != SUPPORTED_ABI && s != ABI_DATEIZWECK {
                    bail!(
                        "rpp: Manifest: ABI {s:?} — Ross kennt nur {SUPPORTED_ABI} und {ABI_DATEIZWECK}"
                    );
                }
                abi = Some(s.to_string());
            }
            "capabilities" => {
                if capabilities.is_some() {
                    bail!("rpp: Manifest: doppelter Schlüssel \"capabilities\"");
                }
                let list = string_list(v, i + 1)?;
                for c in &list {
                    if !valid_capability(c) {
                        bail!("rpp: Manifest: Capability {c:?} unzulässig");
                    }
                }
                capabilities = Some(list);
            }
            "einstieg" => feld_einstieg(&mut einstieg, v, i + 1, was)?,
            other => bail!("rpp: Manifest: unbekannter Schlüssel {other:?}"),
        }
    }
    // Möglichst offenen Block am Dateiende schließen.
    if let Some(b) = cur.take() {
        dateien.push(b.finish(was)?);
    }

    let abi = abi.ok_or_else(|| anyhow!("rpp: Manifest: Feld \"abi\" fehlt"))?;
    let ist_v2 = abi == ABI_DATEIZWECK;
    // Strenge ABI-Trennung: Zweck-Felder kennt nur `ross/2` — was das Grund-ABI
    // nicht interpretiert, darf nicht stillschweigend mitlaufen (V1).
    if !ist_v2 && (einstieg.is_some() || !dateien.is_empty()) {
        bail!("rpp: Manifest: Zweck-Felder (einstieg/[[datei]]) gehören nicht zu {SUPPORTED_ABI}");
    }
    if ist_v2 {
        pruefe_verzeichnis_felder(&einstieg, &dateien, was)?;
    }

    Ok(Manifest {
        name: name.ok_or_else(|| anyhow!("rpp: Manifest: Feld \"name\" fehlt"))?,
        version: version.ok_or_else(|| anyhow!("rpp: Manifest: Feld \"version\" fehlt"))?,
        class: class.ok_or_else(|| anyhow!("rpp: Manifest: Feld \"class\" fehlt"))?,
        abi,
        capabilities: capabilities.unwrap_or_default(),
        einstieg,
        dateien,
    })
}

/// Ein deklariertes Datei-Verzeichnis ohne die Manifest-Hülle: `einstieg` plus
/// die `[[datei]]`-Einträge. Das ist das **Deklarations-Primitiv**, aus dem die
/// CLI (über `-zwecke`) und dereinst der Editor ein `ross/2`-Manifest bauen —
/// die Zwecke kommen aus dieser Deklaration, nie aus einer Dateiendung (§17).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Verzeichnis {
    pub einstieg: Option<String>,
    pub dateien: Vec<Datei>,
}

/// Parst ein Datei-Verzeichnis streng: nur `einstieg` als Top-Level-Feld und
/// die wiederholten `[[datei]]`-Blöcke (`pfad`/`zweck`/`sha256`). Grammatik und
/// Pflichtregeln teilt es mit [`manifest_parse`] — derselbe `Block`,
/// dieselben Feldregeln, dieselbe `pruefe_verzeichnis_felder`. Sektionen außer
/// `[[datei]]` und unbekannte Schlüssel lehnt es ab; Einstieg und mindestens
/// ein Eintrag sind Pflicht (sonst ist das Verzeichnis kein Angebot).
pub fn verzeichnis_parse(input: &str) -> Result<Verzeichnis> {
    let was = "Verzeichnis";
    let mut einstieg: Option<String> = None;
    let mut dateien: Vec<Datei> = Vec::new();
    let mut cur: Option<Block> = None;

    for (i, raw) in input.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line == "[[datei]]" {
            if let Some(b) = cur.take() {
                dateien.push(b.finish(was)?);
            }
            cur = Some(Block::default());
            continue;
        }
        // Jeder andere Abschnitt (auch `[id]`) ist hier verboten.
        if line.starts_with('[') {
            bail!("rpp: {was}: Sektion {line:?} unbekannt (nur [[datei]])");
        }
        let Some((k, v)) = line.split_once('=') else {
            bail!(
                "rpp: {was} Zeile {}: kein schluessel = wert ({line:?})",
                i + 1
            );
        };
        let k = k.trim();
        let v = v.trim();
        if let Some(b) = cur.as_mut() {
            b.feld(k, v, i + 1, was)?;
            continue;
        }
        match k {
            "einstieg" => feld_einstieg(&mut einstieg, v, i + 1, was)?,
            other => bail!("rpp: {was}: unbekannter Schlüssel {other:?}"),
        }
    }
    if let Some(b) = cur.take() {
        dateien.push(b.finish(was)?);
    }
    pruefe_verzeichnis_felder(&einstieg, &dateien, was)?;
    Ok(Verzeichnis { einstieg, dateien })
}

fn quoted(v: &str, line: usize) -> Result<&str> {
    let b = v.as_bytes();
    if b.len() >= 2 && b[0] == b'"' && b[b.len() - 1] == b'"' && !v[1..v.len() - 1].contains('"') {
        Ok(&v[1..v.len() - 1])
    } else {
        bail!("rpp: Manifest Zeile {line}: Wert nicht sauber quotiert ({v:?})")
    }
}

fn string_list(v: &str, line: usize) -> Result<Vec<String>> {
    let t = v.trim();
    if !t.starts_with('[') || !t.ends_with(']') {
        bail!("rpp: Manifest Zeile {line}: Liste in eckigen Klammern erwartet");
    }
    let inner = t[1..t.len() - 1].trim();
    if inner.is_empty() {
        return Ok(Vec::new());
    }
    inner
        .split(',')
        .map(|p| quoted(p.trim(), line).map(str::to_string))
        .collect()
}

// ---------- Datei-Katalog zur Laufzeit (Spiegel zu `rossmod::katalog`, M12-3) ----------

/// Leseansicht auf die deklarierten Dateien eines Pakets (in Manifest-Reihenfolge).
///
/// Baut ausschließlich aus dem geparsten Manifest — nie aus dem Dateisystem.
/// Damit gilt die Regel „registriert vs. nur auf Platte": Nur deklarierte
/// Dateien erscheinen; Scratch-Reste und Nutzerdateien haben **keinen** Zweck
/// und sind hier unsichtbar. Die Ansicht ist **keine neue Pforte**, die ein
/// Gast seitlich erreicht — sie zeigt stets nur das eigene, geprüfte Paket.
///
/// Zweck ist **kein Recht**: [`DateiKatalog::ist_ausfuehrbar`] sagt nur, welche
/// Datei der deklarierte Einstieg ist; die Erlaubnis zu handeln bleibt bei
/// `capabilities` + Konsent (docs/29 §2.6).
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DateiKatalog {
    dateien: Vec<(String, Dateizweck)>,
    einstieg: Option<String>,
}

impl DateiKatalog {
    /// Baut den Katalog aus einem geparsten Manifest. Für `ross/1` (und jedes
    /// ABI ohne Datei-Semantik) ist der Katalog leer — das bedeutet korrekt
    /// „keine deklarierten Zwecke", ohne dass das ein Fehler wäre.
    pub fn aus_manifest(m: &Manifest) -> DateiKatalog {
        DateiKatalog {
            dateien: m
                .dateien
                .iter()
                .map(|d| (d.pfad.clone(), d.zweck))
                .collect(),
            einstieg: m.einstieg.clone(),
        }
    }

    /// Der deklarierte Starteinstieg, falls das Paket einen trägt.
    pub fn einstieg(&self) -> Option<&str> {
        self.einstieg.as_deref()
    }

    /// Welchen Zweck hat `pfad`? `None` für jede nicht deklarierte Datei
    /// (Scratch, Nutzerreste, erfundene Pfade) — „nur auf Platte ist nicht
    /// registriert".
    pub fn was_ist(&self, pfad: &str) -> Option<Dateizweck> {
        self.dateien
            .iter()
            .find(|(p, _)| p == pfad)
            .map(|(_, z)| *z)
    }

    /// Alle deklarierten Pfade mit dem gesuchten Zweck — so lädt eine Engine
    /// Assets nach Bedeutung, statt Pfade nach Endung zu raten (§17).
    pub fn dateien_mit_zweck(&self, zweck: Dateizweck) -> Vec<&str> {
        self.dateien
            .iter()
            .filter(|(_, z)| *z == zweck)
            .map(|(p, _)| p.as_str())
            .collect()
    }

    /// Durchsetzungskern (M12-4): ausführbar ist genau die Datei mit Zweck
    /// [`Dateizweck::Einstieg`]. Alles andere — auch eine gültige `.rex` — ist
    /// Daten und wird nicht gestartet (nie nach Endung, nie nach Rat).
    pub fn ist_ausfuehrbar(&self, pfad: &str) -> bool {
        matches!(self.was_ist(pfad), Some(Dateizweck::Einstieg))
    }

    /// Anzahl der deklarierten Dateien.
    pub fn anzahl(&self) -> usize {
        self.dateien.len()
    }

    /// Leseiterator über alle `(pfad, zweck)`-Paare in Manifest-Reihenfolge.
    pub fn alle(&self) -> impl Iterator<Item = (&str, Dateizweck)> {
        self.dateien.iter().map(|(p, z)| (p.as_str(), *z))
    }
}

// ---------- Verzeichnis-Prüfung (Spiegel zu `rossmod::zweckpruefung`, M12-2) ----------

/// Ein Verstoß gegen die Verzeichnis-Semantik (fail-closed). Jeder Fall
/// bedeutet: Paket **ablehnen**, nie weiter starten — das System rät nie,
/// welche Datei die Startdatei sein könnte (Grundregel 1, §17).
#[derive(PartialEq, Eq, Debug)]
pub enum ZweckFehler {
    /// `ross/2` ohne Einstieg: kein `Einstieg`-Eintrag (oder kein `einstieg`-Feld).
    KeinEinstieg,
    /// Mehr als ein Eintrag trägt Zweck `Einstieg` — zwei Startdateien sind Streit.
    MehrdeutigerEinstieg,
    /// `einstieg`-Feld und der einzige `Einstieg`-Eintrag zeigen auf verschiedene Pfade.
    EinstiegZwist { feld: String, verzeichnis: String },
    /// Der deklarierte Einstiegs-Pfad fehlt als Datei im Container.
    EinstiegFehlt(String),
    /// Ein deklarierter Pfad hat keine Datei im Container (Geisterpfad).
    DateiFehlt(String),
    /// Eine Container-Datei hat keinen deklarierten Zweck (blind mitgeführt).
    ZweckFehlt(String),
}

/// Prüft, ob das deklarierte Datei-Verzeichnis eines Manifests den **tatsächlichen
/// Container-Inhalt** (`container` = die relativen Pfade der verpackten Dateien)
/// deckt — fail-closed, bevor ein Paket als Angebot gilt.
///
/// Für ABI `ross/1` (oder jedes ABI ohne Datei-Semantik) ist die Prüfung leer:
/// die Funktion kehrt sofort `Ok(())` zurück, damit ältere Pakete bitgenau
/// weiter funktionieren. Anders als Ross führt der Engine-Container (`.rpp`)
/// sein Manifest als Header-Blob, nicht als Datei-Eintrag — darum bleibt hier
/// kein Manifest-Pfad von der Deckung auszunehmen.
pub fn pruefe_verzeichnis(m: &Manifest, container: &[String]) -> Result<(), ZweckFehler> {
    if m.abi != ABI_DATEIZWECK {
        return Ok(());
    }
    let hat = |pfad: &str| container.iter().any(|c| c == pfad);

    // (1) Genau ein Zweck-`Einstieg`-Eintrag.
    let einstiege: Vec<&Datei> = m
        .dateien
        .iter()
        .filter(|d| d.zweck == Dateizweck::Einstieg)
        .collect();
    let einzig = match einstiege.len() {
        0 => return Err(ZweckFehler::KeinEinstieg),
        1 => einstiege[0],
        _ => return Err(ZweckFehler::MehrdeutigerEinstieg),
    };

    // (2) Das Feld `einstieg` und der Verzeichnis-Eintrag sagen dasselbe.
    match m.einstieg.as_deref() {
        Some(feld) if feld == einzig.pfad.as_str() => {}
        Some(feld) => {
            return Err(ZweckFehler::EinstiegZwist {
                feld: feld.to_string(),
                verzeichnis: einzig.pfad.clone(),
            })
        }
        None => return Err(ZweckFehler::KeinEinstieg),
    }

    // (3) Der Einstieg ist eine echte Datei im Container.
    if !hat(&einzig.pfad) {
        return Err(ZweckFehler::EinstiegFehlt(einzig.pfad.clone()));
    }

    // (4a) Kein Geisterpfad: jeder deklarierte Pfad hat eine Datei
    // (Duplikate im Verzeichnis verbietet schon [`manifest_parse`]).
    for d in &m.dateien {
        if !hat(&d.pfad) {
            return Err(ZweckFehler::DateiFehlt(d.pfad.clone()));
        }
    }

    // (4b) Keine blinde Datei: jede Container-Datei hat einen deklarierten Zweck.
    for c in container {
        if !m.dateien.iter().any(|d| &d.pfad == c) {
            return Err(ZweckFehler::ZweckFehlt(c.clone()));
        }
    }

    Ok(())
}

// ---------- Export ----------

/// Legt den Datei-Baum `baum` als signiertes `.rpp`-Install-Paket unter
/// `ausgabe` ab: Manifest aus `manifest`, Dateien mit ihren relativen
/// Pfaden — unzulässige Pfade werden abgelehnt, nicht verlustig
/// umgeschrieben. Die Sortierung kommt von [`collect_tree`], darum ist
/// der Export byte-genau deterministisch. Gibt die Zahl der verpackten
/// Dateien zurück.
pub fn export(
    baum: &Path,
    manifest: &Manifest,
    ausgabe: &Path,
    digester: &dyn Digester,
    signer: &dyn Signer,
) -> Result<usize> {
    manifest.validate()?;
    let gesammelt = collect_tree(baum)?;
    let mut entries = Vec::with_capacity(gesammelt.len());
    for (rel, quelle) in gesammelt {
        if !path_ok(&rel) {
            bail!("rpp: Exportpfad unzulässig: {rel:?}");
        }
        let daten = std::fs::read(&quelle)
            .with_context(|| format!("rpp: Datei {} lesen", quelle.display()))?;
        entries.push((rel, daten));
    }
    // Ein `ross/2`-Manifest verspricht ein Datei-Verzeichnis: die Deklaration
    // muss den tatsaechlichen Baum decken, sonst ist das Paket kein Angebot
    // (fail-closed, M12-2). Fuer `ross/1` ist die Pruefung leer.
    {
        let pfade: Vec<String> = entries.iter().map(|(p, _)| p.clone()).collect();
        pruefe_verzeichnis(manifest, &pfade)
            .map_err(|e| anyhow!("rpp: Verzeichnis deckt den Baum nicht: {e:?}"))?;
    }
    let blob = pack(&manifest.to_toml().into_bytes(), &entries, digester, signer)?;
    std::fs::write(ausgabe, &blob)
        .with_context(|| format!("rpp: Schreibe {}", ausgabe.display()))?;
    Ok(entries.len())
}
