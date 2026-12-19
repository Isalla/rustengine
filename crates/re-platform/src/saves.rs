//! Spielstände (M21-3) — Plätze, Auto-Rettung, versionierte Hülle.
//!
//! Die Hülle heißt **RSAV1** und folgt dem Haus-Idiom von `re-pack`:
//! Magic + Version + length-Felder little-endian, ein strenger Leser,
//! der Schweifbytes nicht duldet, und ein SHA-256 über alles Vorherige.
//! Determinismus-Doktrin: **die Engine sieht niemals die Uhr.** Stempel
//! (`stamp`) und Takt (`dt`) reichen die Aufrufenden ein — gleiche Eingaben
//! ergeben gleiche Bytes, bewiesen durch Zwillings-Läufe.
//!
//! Zwei Versionsebenen, ehrlich getrennt:
//!
//! * **Hüllen-Version** (Engine): `RSAV1` ist heilig, neuer als bekannt ⇒
//!   Absage. Ein Nachbau-Lader braucht keine Ratespiele.
//! * **Schema-Version** (Spiel): eine Zahl in der Hülle, die der Payload
//!   selbst erklärt. Migration ist die Tür des Spiels — [`SaveDoc::schema`]
//!   liefert ihm die alte Zahl mit, damit es hochheben kann.
//!
//! [`Saves`] ist die Schreib-Tür auf dem Datenträger (atomar: tmp + rename,
//! damit ein Absturz mitten im Autosave den alten Platz nicht mitreißt);
//! der Belegungs-Text aus [`ActionMap`](crate::actions::ActionMap) und
//! künftige Einstellungs-Dokumente wohnen in denselben Plätzen, weil
//! Spiele sie einfach als Payload durchreichen.

/// Magie am Dateianfang — Versionierung über die Hüllen-Version.
pub const MAGIC: &[u8; 8] = b"RSAV1\0\0\0";
/// Aktuelle Hüllen-Version.
pub const VERSION: u32 = 1;
/// Obergrenze für Payload-Bytes (Allokations-Bombe ⇒ ehrliche Absage).
pub const PAYLOAD_LIMIT: u64 = 64 * 1024 * 1024;

/// Fehler an der Speicher-Tür.
#[derive(Debug)]
pub enum SaveError {
    /// Kein erlaubter Platzname (nur `[A-Za-z0-9_-]`, 1..=48 Zeichen).
    SlotName(String),
    /// Der Platz existiert nicht.
    Missing(String),
    /// Falsche Magie — keine Spielstand-Datei.
    BadMagic,
    /// Hülle neuer als dieser Leser (`RSAV1` kennt nur eine).
    Version(u32),
    /// Payload länger als [`PAYLOAD_LIMIT`].
    TooLarge,
    /// Datei bricht mitten im Feld ab.
    Truncated,
    /// Bytes nach der Prüfsumme — da schleicht sich jemand an.
    Trailing,
    /// SHA-256 stimmt nicht (Bitfehler oder Bastelei).
    Checksum,
    /// Dateisystem-Widrigkeit als Text (Pfad samt Grund).
    Io(String),
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SlotName(s) => write!(f, "unerlaubter Platzname {s:?}"),
            Self::Missing(s) => write!(f, "Speicherplatz {s:?} existiert nicht"),
            Self::BadMagic => write!(f, "keine RSAV1-Datei"),
            Self::Version(v) => write!(f, "Hüllen-Version {v} nicht unterstützt"),
            Self::TooLarge => write!(f, "Payload über der Grenze"),
            Self::Truncated => write!(f, "Datei bricht ab"),
            Self::Trailing => write!(f, "Schweifbytes hinter der Prüfsumme"),
            Self::Checksum => write!(f, "Prüfsumme stimmt nicht"),
            Self::Io(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for SaveError {}

impl From<std::io::Error> for SaveError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

/// Ein Spielstand: Schema-Version (Sprache des Spiels), Stempel (vom Spiel
/// gereicht — Ticks, Unix-Sekunden, was immer es vergleicht) und der
/// undurchsichtige Payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveDoc {
    /// Formatversion des Payloads — Migration ist die Tür des Spiels.
    pub schema: u32,
    /// Vom Aufrufer gereichter Stempel; `0` = „unbekannt". Die Engine
    /// fragt niemals selbst die Uhr ab.
    pub stamp: u64,
    /// Der eigentliche Spielzustand, so dicht das Spiel ihn bauen will.
    pub payload: Vec<u8>,
}

impl SaveDoc {
    /// Kanonische Bytes: `magic | u32 version | u32 schema | u64 stamp |
    /// u64 len | payload | sha256(aller Bytes davor)`.
    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(32 + self.payload.len() + 32);
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&VERSION.to_le_bytes());
        b.extend_from_slice(&self.schema.to_le_bytes());
        b.extend_from_slice(&self.stamp.to_le_bytes());
        b.extend_from_slice(&(self.payload.len() as u64).to_le_bytes());
        b.extend_from_slice(&self.payload);
        b.extend_from_slice(&sha256(&b));
        b
    }

    /// Strenger Leser: falsche Magie, neue Version, Schweif oder ein
    /// Bitfehler in den Payload-Bytes ⇒ Absage, nie ein Ratespiel.
    pub fn decode(bytes: &[u8]) -> Result<Self, SaveError> {
        if bytes.len() < 64 {
            return Err(SaveError::Truncated);
        }
        if &bytes[0..8] != MAGIC {
            return Err(SaveError::BadMagic);
        }
        let mut r = Reader::new(bytes);
        r.skip(8)?;
        let version = r.u32()?;
        if version != VERSION {
            return Err(SaveError::Version(version));
        }
        let schema = r.u32()?;
        let stamp = r.u64()?;
        let len = r.u64()?;
        if len > PAYLOAD_LIMIT {
            return Err(SaveError::TooLarge);
        }
        let payload = r.take(len as usize)?.to_vec();
        let sum = r.take(32)?;
        if !r.at_end() {
            return Err(SaveError::Trailing);
        }
        if sha256(&bytes[..bytes.len() - 32]) != sum {
            return Err(SaveError::Checksum);
        }
        Ok(Self {
            schema,
            stamp,
            payload,
        })
    }
}

// ---------------------------------------------------------------------------
// Plätze auf dem Datenträger
// ---------------------------------------------------------------------------

/// Was ein Platz von sich preisgibt, ohne dass man ihn ganz liest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotInfo {
    pub slot: String,
    pub schema: u32,
    pub stamp: u64,
    pub bytes: u64,
}

/// Die Speicher-Tür: ein Wurzelverzeichnis voller Platz-Dateien
/// (`<slot>.rsav`). Auf dem Desktop legt [`for_app`](Self::for_app) den
/// Ordner nach Haus-Regel an (XDG, ehrlich aus ohne beide Variablen);
/// Web und Konsolen reichen später ihre eigene Wurzel durch
/// [`at`](Self::at) ein, die Tür selbst bleibt dieselbe.
#[derive(Debug, Clone)]
pub struct Saves {
    root: std::path::PathBuf,
}

impl Saves {
    /// Tür auf ein beliebiges Verzeichnis (Spiele-Tests, Backend-Wurzeln).
    pub fn at(root: impl Into<std::path::PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Haus-Regel wie bei den Editor-Einstellungen: `$RE_SAVES_ROOT`
    /// (Test-Ausweichter) schlägt `$XDG_DATA_HOME`, das `$HOME/.local/share`
    /// schlägt; darunter `rustengine/<app>`. Ohne beides: `None` — die
    /// Persistenz bleibt ehrlich ausgeschaltet.
    pub fn for_app(app: &str) -> Option<Self> {
        if !valid_slot(app) {
            return None;
        }
        fn basis() -> Option<std::path::PathBuf> {
            if let Some(p) = std::env::var_os("RE_SAVES_ROOT") {
                return Some(std::path::PathBuf::from(p));
            }
            if let Some(p) = std::env::var_os("XDG_DATA_HOME") {
                let p = std::path::PathBuf::from(p);
                return p.is_absolute().then(|| p.join("rustengine"));
            }
            let home = std::env::var_os("HOME")?;
            Some(
                std::path::PathBuf::from(home)
                    .join(".local")
                    .join("share")
                    .join("rustengine"),
            )
        }
        Some(Self {
            root: basis()?.join(app),
        })
    }

    pub fn root(&self) -> &std::path::Path {
        &self.root
    }

    fn datei(&self, slot: &str) -> Result<std::path::PathBuf, SaveError> {
        if !valid_slot(slot) {
            return Err(SaveError::SlotName(slot.to_string()));
        }
        Ok(self.root.join(format!("{slot}.rsav")))
    }

    /// Atomar schreiben: erst die Temp-Datei, dann umbenennen. Ein Absturz
    /// zwischen den beiden Schritten lässt den alten Platz ganz.
    pub fn save(&self, slot: &str, doc: &SaveDoc) -> Result<(), SaveError> {
        let pfad = self.datei(slot)?;
        if let Some(vater) = pfad.parent() {
            std::fs::create_dir_all(vater)?;
        }
        let tmp = pfad.with_extension("rsav.tmp");
        std::fs::write(&tmp, doc.encode())?;
        std::fs::rename(&tmp, &pfad)?;
        Ok(())
    }

    pub fn load(&self, slot: &str) -> Result<SaveDoc, SaveError> {
        let pfad = self.datei(slot)?;
        if !pfad.exists() {
            return Err(SaveError::Missing(slot.to_string()));
        }
        SaveDoc::decode(&std::fs::read(pfad)?)
    }

    pub fn exists(&self, slot: &str) -> bool {
        self.datei(slot).is_ok_and(|p| p.is_file())
    }

    /// Platz löschen; `true` = es war einer da.
    pub fn remove(&self, slot: &str) -> Result<bool, SaveError> {
        let pfad = self.datei(slot)?;
        match std::fs::remove_file(&pfad) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// Alle Plätze, nach Namen sortiert (Doktrin: sortierte Liste, jede
    /// Maschine zählt gleich). Unlesbares (etwa eine halbe alte Datei)
    /// verschwindet still aus der Liste, wirft nie das Menü um.
    pub fn list(&self) -> Vec<SlotInfo> {
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(&self.root) else {
            return out;
        };
        for eintrag in rd.flatten() {
            let pfad = eintrag.path();
            if pfad.extension().and_then(|e| e.to_str()) != Some("rsav") {
                continue;
            }
            let Some(name) = pfad.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !valid_slot(name) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&pfad) else {
                continue;
            };
            let Ok(meta) = eintrag.metadata() else {
                continue;
            };
            if let Ok(doc) = SaveDoc::decode(&bytes) {
                out.push(SlotInfo {
                    slot: name.to_string(),
                    schema: doc.schema,
                    stamp: doc.stamp,
                    bytes: meta.len(),
                });
            }
        }
        out.sort_by(|a, b| a.slot.cmp(&b.slot));
        out
    }
}

/// Platznamen bleiben Escape-frei in Pfad und Text: nur `[A-Za-z0-9_-]`,
/// 1..=48 Zeichen. Das schließt `..`, Trenner und Blanks von vornherein aus.
pub fn valid_slot(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

// ---------------------------------------------------------------------------
// Auto-Rettung — reiner Takt, keine Uhr
// ---------------------------------------------------------------------------

/// Der Auto-Retter: schiebt alle `interval` Takteinheit einen Platz zum
/// Beschreiben über — im Ring `autosave-0 .. autosave-{keep-1}`, damit die
/// letzten `keep` Retter überleben und kein Platz je wächst und wächst.
///
/// [`tick`](Self::tick) ist pure Logik: hier wird kein Verzeichnis angefasst
/// und keine Uhr abgelesen. Das Spiel nimmt den Namen, schreibt den
/// aktuellen [`SaveDoc`] durch [`Saves::save`] und ist fertig.
#[derive(Debug, Clone)]
pub struct Autosave {
    interval: f64,
    keep: usize,
    anhieb: f64,
    naechster: usize,
}

impl Autosave {
    /// `interval` > 0: Abstand zweier Retter in derselben Zeiteinheit, die
    /// das Spiel in [`tick`](Self::tick) einwirft (Sekunden, Ticks —
    /// der Retter weiß es nicht und braucht es nicht). `keep` Ringe.
    pub fn new(interval: f64, keep: usize) -> Self {
        Self {
            interval: interval.max(1e-6),
            keep: keep.max(1),
            anhieb: 0.0,
            naechster: 0,
        }
    }

    /// Name des Platzes, der jetzt beschrieben werden soll — oder `None`.
    /// Pro Aufruf höchstens ein Retter; Nachholbedarf aus langen Pausen
    /// rätelt über die folgenden Takte ab, statt zehn Dateien auf einmal
    /// zu verlangen.
    pub fn tick(&mut self, dt: f64) -> Option<String> {
        self.anhieb += dt.max(0.0);
        if self.anhieb < self.interval {
            return None;
        }
        self.anhieb -= self.interval;
        let slot = format!("autosave-{}", self.naechster % self.keep);
        self.naechster += 1;
        Some(slot)
    }

    /// Ringgröße (Plätze, die überleben).
    pub fn keep(&self) -> usize {
        self.keep
    }
}

// ---------------------------------------------------------------------------
// Kleiner LE-Leser (Haus-Idiom) und SHA-256 ohne Fremdkörper
// ---------------------------------------------------------------------------

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], SaveError> {
        let ende = self.pos.checked_add(n).ok_or(SaveError::Truncated)?;
        if ende > self.data.len() {
            return Err(SaveError::Truncated);
        }
        let scheibe = &self.data[self.pos..ende];
        self.pos = ende;
        Ok(scheibe)
    }
    fn skip(&mut self, n: usize) -> Result<(), SaveError> {
        self.take(n).map(|_| ())
    }
    fn u32(&mut self) -> Result<u32, SaveError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, SaveError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }
    fn at_end(&self) -> bool {
        self.pos == self.data.len()
    }
}

/// SHA-256 (FIPS 180-4), selbstgebaut — die eingefrorene Werkzeugkette
/// bleibt zu. Nicht auf Sicherheit gegen Profi-Angriffe getrimmt, sondern
/// gegen Bitfehler und Bastelei an Speicherplätzen; genau das ist die
/// Lehre aus `re-pack`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    // Auffüllen: 0x80, Nullen, dann Bitlänge groß-endian im letzten Block.
    let bit_len = (data.len() as u64) * 8;
    let mut strom: Vec<u8> = Vec::with_capacity(data.len() + 72);
    strom.extend_from_slice(data);
    strom.push(0x80);
    while strom.len() % 64 != 56 {
        strom.push(0);
    }
    strom.extend_from_slice(&bit_len.to_be_bytes());

    for block in strom.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, f) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([f[0], f[1], f[2], f[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, wert) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(wert);
        }
    }

    let mut out = [0u8; 32];
    for (i, wort) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&wort.to_be_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn muster() -> SaveDoc {
        SaveDoc {
            schema: 3,
            stamp: 42,
            payload: b"hero!".to_vec(),
        }
    }

    #[test]
    fn sha256_kennt_seine_vektoren() {
        // Die beiden Klassiker aus FIPS 180-4 / den Testvektoren.
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn huelle_hat_goldene_bytes() {
        // Von außen vorgerechnet — gleiche Eingabe, gleiche Bytes, jede
        // Maschine. Ein stiller Vertrag, hier laut gehalten.
        let golden = concat!(
            "5253415631000000",
            "01000000",
            "03000000",
            "2a00000000000000",
            "0500000000000000",
            "6865726f21",
            "22531a920c1398b87251d22f4eb883351068fc32b4901c652c25d5ba7646abf9"
        );
        assert_eq!(hex(&muster().encode()), golden);
    }

    #[test]
    fn zwillinge_sind_bytegleich_und_rundweg_fest() {
        let doc = muster();
        let a = doc.encode();
        let b = doc.encode();
        assert_eq!(a, b, "Zwillingsspeichern muss bytegleich sein");
        let zurueck = SaveDoc::decode(&a).expect("Roundtrip");
        assert_eq!(zurueck, doc);
    }

    #[test]
    fn der_leser_laesst_sich_nichts_gefallen() {
        let gut = muster().encode();
        // Falsche Magie.
        let mut schlecht = gut.clone();
        schlecht[0] = b'X';
        assert!(matches!(
            SaveDoc::decode(&schlecht),
            Err(SaveError::BadMagic)
        ));
        // Zu neue Hülle ⇒ ehrliche Absage, kein Ratespiel.
        let mut neu = gut.clone();
        neu[8..12].copy_from_slice(&9u32.to_le_bytes());
        assert!(matches!(SaveDoc::decode(&neu), Err(SaveError::Version(9))));
        // Ein Bit im Payload kippen ⇒ die Summe merkt es.
        let mut bit = gut.clone();
        let pos = gut.len() - 32 - 1;
        bit[pos] ^= 1;
        assert!(matches!(SaveDoc::decode(&bit), Err(SaveError::Checksum)));
        // Schweifbytes hinter der Summe.
        let mut schweif = gut.clone();
        schweif.push(0);
        assert!(matches!(
            SaveDoc::decode(&schweif),
            Err(SaveError::Trailing)
        ));
        // Zu kurz und Bombengroesse.
        assert!(matches!(
            SaveDoc::decode(b"kurz"),
            Err(SaveError::Truncated)
        ));
        let fake = {
            let mut f = Vec::new();
            f.extend_from_slice(MAGIC);
            f.extend_from_slice(&VERSION.to_le_bytes());
            f.extend_from_slice(&0u32.to_le_bytes());
            f.extend_from_slice(&0u64.to_le_bytes());
            f.extend_from_slice(&(PAYLOAD_LIMIT + 1).to_le_bytes());
            f.extend_from_slice(&[0u8; 32]);
            f
        };
        assert!(matches!(SaveDoc::decode(&fake), Err(SaveError::TooLarge)));
    }

    #[test]
    fn platznamen_bleiben_escape_frei() {
        assert!(valid_slot("Held_9"));
        assert!(valid_slot("autosave-2"));
        assert!(!valid_slot(""), "leer ist kein Platz");
        assert!(!valid_slot(".."), "Ausfluege sind nicht drin");
        assert!(!valid_slot("a/b"));
        assert!(!valid_slot("mit leer"));
        assert!(!valid_slot(&"x".repeat(49)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn plaetze_auf_der_scheibe_sind_zwillinge() {
        let wurzel = std::env::temp_dir().join(format!(
            "re-saves-test-{}-{}",
            std::process::id(),
            "zwilling"
        ));
        let saves = Saves::at(&wurzel);
        let doc = muster();
        saves.save("held-1", &doc).expect("Erstspeichern");
        saves.save("held-1", &doc).expect("Wiederspeichern");
        let datei = std::path::Path::new(&wurzel).join("held-1.rsav");
        let bytes = std::fs::read(&datei).expect("Datei muss da sein");
        assert_eq!(bytes, doc.encode(), "Zwillingsspeichern bytegleich");
        assert_eq!(saves.load("held-1").unwrap(), doc);
        assert!(saves.exists("held-1"));

        // Zweiter Platz, Liste sortiert, Unlesbares verschwindet still.
        saves
            .save(
                "autosave-0",
                &SaveDoc {
                    schema: 1,
                    stamp: 7,
                    payload: b"x".to_vec(),
                },
            )
            .unwrap();
        std::fs::write(
            std::path::Path::new(&wurzel).join("muell.rsav"),
            b"kein RSAV",
        )
        .unwrap();
        let namen: Vec<String> = saves.list().into_iter().map(|i| i.slot).collect();
        assert_eq!(namen, ["autosave-0", "held-1"], "sortiert, muell raus");

        assert!(
            !saves.remove("muell-ohne").unwrap(),
            "fehlt ist kein Fehler"
        );
        assert!(saves.remove("held-1").unwrap());
        assert!(!saves.exists("held-1"));
        assert!(matches!(saves.load("held-1"), Err(SaveError::Missing(_))));
        assert!(matches!(
            saves.save("../ausbruch", &doc),
            Err(SaveError::SlotName(_))
        ));
        let _ = std::fs::remove_dir_all(&wurzel);
    }

    #[test]
    fn autosave_ringt_dicht() {
        let mut ring = Autosave::new(10.0, 3);
        assert_eq!(ring.tick(4.0), None);
        assert_eq!(ring.tick(5.0), None, "9 von 10 — noch nicht");
        assert_eq!(ring.tick(1.0).as_deref(), Some("autosave-0"));
        assert_eq!(ring.tick(0.0), None, "kein Nachschieben ohne Zeit");
        assert_eq!(ring.tick(10.0).as_deref(), Some("autosave-1"));
        assert_eq!(ring.tick(10.0).as_deref(), Some("autosave-2"));
        assert_eq!(
            ring.tick(10.0).as_deref(),
            Some("autosave-0"),
            "Ring schliesst sich, nie ueber die keep-Grenze"
        );
        assert_eq!(ring.keep(), 3);

        // Lange Pause: pro Takt hoechstens ein Retter, Nachholbedarf raedelt
        // ueber die folgenden Takte ab, statt alles auf einmal zu verlangen.
        let mut sp = Autosave::new(10.0, 2);
        assert_eq!(sp.tick(25.0).as_deref(), Some("autosave-0")); // 25 => 2 Retter faellig
        assert_eq!(sp.tick(0.0).as_deref(), Some("autosave-1")); // nachholend, 5 bleiben
        assert_eq!(sp.tick(0.0), None, "und dann ist Ruhe");
    }

    #[test]
    fn schema_version_wandert_mit() {
        // Migration ist die Tür des Spiels — die Huelle trägt nur die Zahl.
        let alt = SaveDoc {
            schema: 1,
            stamp: 0,
            payload: b"alt".to_vec(),
        };
        let bytes = alt.encode();
        let gelesen = SaveDoc::decode(&bytes).unwrap();
        assert_eq!(gelesen.schema, 1);
        let neu = SaveDoc {
            schema: 2,
            stamp: gelesen.stamp,
            payload: gelesen.payload,
        };
        assert_eq!(neu.schema, 2);
    }
}
