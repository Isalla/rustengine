//! Die Release-Seite des Paket-Dateisystems (M10, docs/packagefs.md):
//! Siegeln, Prüfen, Montieren — die Zertifizierungs-Helfer (Certification
//! helpers, M10).
//!
//! Ein Paket ist eine `.rpak` mit einer Seitenwagen-Datei
//! `<rpak>.manifest.jsonl`: ein Manifest im Manifest-JSONL-Vertrag aus
//! `docs/buildfarm.md` (Datensatzzeile + Fußzeile mit Ketten-Hash). Der
//! Launcher prüft damit vor dem Mount, ob das Paket unversehrt und die
//! erwartete Version ist — der Mount selbst prüft stückweise ohnehin
//! (SHA je Datei).
//!
//! Die Veröffentlichungs-Pipeline ist ein Verzeichnis-Bau:
//! `release.toml` (flach: `name`, `version`, `file = quelle -> ziel`)
//! beschreibt die Auslage; `assemble` kopiert, siegelt jedes Paket und
//! legt `launcher.manifest.jsonl` über den sichtbaren Stand —
//! `buildkit verify` muss es abnehmen können (sprachübergreifendes
//! Golden-Tor). `doctor` hält die Auslage ärztlich rein: kein
//! Nicht-UTF-8, keine absoluten Pfad-Spuren, keine NAS-/Home-Lecks —
//! genau die Kleinigkeiten, an denen Konsolen-Abnahmen sterben.

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, Context, Result};

use crate::{collect_tree, sha_of};

/// Der Vertrag aus docs/buildfarm.md: eine Zeile je Datei, sortiert,
/// dann die Fußzeile mit Ketten-Hash über jede Datensatzzeile plus LF.
pub const MANIFEST_NAME: &str = "launcher.manifest.jsonl";

// ---------- Kleiner JSON-Leser/Schreiber (flach, keine Dependencies) ----------

/// Wert in einem flachen JSON-Objekt.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Json {
    Str(String),
    Num(u64),
}

/// Liest genau ein flaches JSON-Objekt (Schachtelung ist im Vertrag nicht
/// vorgesehen) zu Paaren in Reihenfolge.
fn json_object(line: &str) -> Result<Vec<(String, Json)>> {
    let b = line.as_bytes();
    let mut i = 0usize;
    fn ws(b: &[u8], i: &mut usize) {
        while *i < b.len() && (b[*i] as char).is_ascii_whitespace() {
            *i += 1;
        }
    }
    ws(b, &mut i);
    if i >= b.len() || b[i] != b'{' {
        bail!("json: objekt erwartet: {line}");
    }
    i += 1;
    let mut out = Vec::new();
    loop {
        ws(b, &mut i);
        if i < b.len() && b[i] == b'}' {
            return Ok(out);
        }
        if i >= b.len() || b[i] != b'"' {
            bail!("json: schlüssel erwartet: {line}");
        }
        let key = json_string(b, &mut i)?;
        ws(b, &mut i);
        if i >= b.len() || b[i] != b':' {
            bail!("json: ':' erwartet: {line}");
        }
        i += 1;
        ws(b, &mut i);
        let value = if i < b.len() && b[i] == b'"' {
            Json::Str(json_string(b, &mut i)?)
        } else {
            let start = i;
            while i < b.len() && (b[i] as char).is_ascii_digit() {
                i += 1;
            }
            if start == i {
                bail!("json: wert erwartet: {line}");
            }
            let digits = &line[start..i];
            Json::Num(digits.parse().with_context(|| "json: zahl")?)
        };
        out.push((key, value));
        ws(b, &mut i);
        if i < b.len() && b[i] == b',' {
            i += 1;
            continue;
        }
    }
}

/// Liest einen JSON-String (mit Escape) ab Position i (auf dem
/// öffnenden Quote).
fn json_string(b: &[u8], i: &mut usize) -> Result<String> {
    *i += 1; // öffnender Quote
    let mut out = String::new();
    while *i < b.len() {
        let c = b[*i];
        *i += 1;
        match c {
            b'"' => return Ok(out),
            b'\\' => {
                if *i >= b.len() {
                    bail!("json: Escape abgeschnitten");
                }
                let e = b[*i];
                *i += 1;
                out.push(match e {
                    b'n' => '\n',
                    b't' => '\t',
                    b'r' => '\r',
                    b'\\' => '\\',
                    b'"' => '"',
                    b'/' => '/',
                    _ => bail!("json: Escape \\{} nicht unterstützt", e as char),
                });
            }
            _ => {
                // UTF-8-Fortsetzungsbits einsammeln (kein \u-Editor noetig:
                // der Vertrag schreibt Rohtext-UTF-8).
                if c < 0x80 {
                    out.push(c as char);
                } else {
                    let start = *i - 1;
                    let len = if c >= 0xF0 {
                        4
                    } else if c >= 0xE0 {
                        3
                    } else {
                        2
                    };
                    if start + len > b.len() {
                        bail!("json: UTF-8 abgeschnitten");
                    }
                    let s = std::str::from_utf8(&b[start..start + len])
                        .with_context(|| "json: UTF-8-Fehler")?;
                    out.push_str(s);
                    *i = start + len;
                }
            }
        }
    }
    bail!("json: String nicht geschlossen")
}

/// JSON-String mit Escape schreiben (unsere Werte sind kontrolliert).
fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Eine Datensatzzeile im Manifest-Vertrag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

impl Record {
    fn line(&self) -> String {
        format!(
            "{{\"path\":\"{}\",\"sha256\":\"{}\",\"size\":{}}}",
            json_escape(&self.path),
            self.sha256,
            self.size
        )
    }

    /// Zeile parsen und gegen den Vertrag prüfen (nur die drei Felder,
    /// Reihenfolge wie geschrieben).
    fn parse(line: &str) -> Result<Self> {
        let pairs = json_object(line)?;
        let mut path = None;
        let mut sha = None;
        let mut size = None;
        for (k, v) in pairs {
            match k.as_str() {
                "path" => path = Some(v),
                "sha256" => sha = Some(v),
                "size" => size = Some(v),
                other => bail!("manifest: unbekanntes Feld {other:?}"),
            }
        }
        let (Some(Json::Str(path)), Some(Json::Str(sha)), Some(Json::Num(size))) =
            (path, sha, size)
        else {
            bail!("manifest: Zeile hat falsche Feldtypen: {line}");
        };
        if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
            bail!("manifest: sha256 kein Hex: {line}");
        }
        Ok(Record {
            path,
            sha256: sha,
            size,
        })
    }
}

/// Ketten-Hash des Manifests: SHA-256 über jede Datensatzzeile plus LF,
/// aneinandergesetzt (exakt der buildkit-Vertrag).
pub fn chain_digest(records: &[Record]) -> String {
    let mut bytes = Vec::new();
    for r in records {
        bytes.extend_from_slice(r.line().as_bytes());
        bytes.push(b'\n');
    }
    hex(&sha_of(&bytes))
}

fn hex(bytes: &[u8; 32]) -> String {
    let mut s = String::with_capacity(64);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Manifest schreiben: sortierte Datensätze + Fußzeile.
pub fn write_manifest(out: &Path, records: &[Record]) -> Result<()> {
    let mut recs = records.to_vec();
    recs.sort_by(|a, b| a.path.cmp(&b.path));
    let mut body = String::new();
    for r in &recs {
        body.push_str(&r.line());
        body.push('\n');
    }
    let footer = format!(
        "{{\"kind\":\"manifest\",\"version\":1,\"count\":{},\"digest\":\"{}\"}}\n",
        recs.len(),
        chain_digest(&recs)
    );
    body.push_str(&footer);
    fs::write(out, body).with_context(|| format!("Manifest {out:?}"))?;
    Ok(())
}

/// Manifest lesen und gegen die Fußzeile prüfen — ein lügendes Manifest
/// ist ein Fehler, nie ein Hinweis.
pub fn read_manifest(path: &Path) -> Result<Vec<Record>> {
    let text = fs::read_to_string(path).with_context(|| format!("Manifest {path:?}"))?;
    let mut records = Vec::new();
    let mut footer: Option<&str> = None;
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        if line.contains("\"kind\":\"manifest\"") {
            footer = Some(line);
        } else {
            records.push(Record::parse(line)?);
        }
    }
    let Some(footer) = footer else {
        bail!("{path:?}: Fußzeile fehlt");
    };
    let pairs = json_object(footer)?;
    let mut count = None;
    let mut digest = None;
    let mut version = None;
    for (k, v) in pairs {
        match k.as_str() {
            "version" => version = Some(v),
            "count" => count = Some(v),
            "digest" => digest = Some(v),
            _ => {}
        }
    }
    if version != Some(Json::Num(1)) {
        bail!("{path:?}: Manifest-Version nicht 1");
    }
    if count != Some(Json::Num(records.len() as u64)) {
        bail!("{path:?}: count widerspricht den Datensätzen");
    }
    let Some(Json::Str(digest)) = digest else {
        bail!("{path:?}: digest fehlt");
    };
    if digest != chain_digest(&records) {
        bail!("{path:?}: Ketten-Hash stimmt nicht (Manifest beschädigt?)");
    }
    if records.windows(2).any(|w| w[0].path >= w[1].path) {
        bail!("{path:?}: Datensätze nicht sortiert");
    }
    Ok(records)
}

// ---------- Seitenwagen: Paket siegeln und prüfen ----------

fn sidecar_of(pkg: &Path) -> PathBuf {
    let mut name = file_name(pkg).to_string_lossy().into_owned();
    name.push_str(".manifest.jsonl");
    pkg.with_file_name(name)
}

fn file_name(p: &Path) -> &std::ffi::OsStr {
    p.file_name().unwrap_or(std::ffi::OsStr::new("paket"))
}

fn sha_file(path: &Path) -> Result<([u8; 32], u64)> {
    let mut f = fs::File::open(path).with_context(|| format!("Öffnen {path:?}"))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let size = buf.len() as u64;
    Ok((sha_of(&buf), size))
}

/// Siegelt ein Paket: schreibt `<rpak>.manifest.jsonl` mit einer
/// Datensatzzeile über den Archiv-Dateinamen (relativ, wie der Launcher
/// es findet) — buildkit-verifizierbar.
pub fn seal(pkg: &Path) -> Result<PathBuf> {
    if pkg.extension().map(|e| e != "rpak").unwrap_or(true) {
        bail!("siegeln erwartet .rpak: {pkg:?}");
    }
    let (sha, size) = sha_file(pkg)?;
    let rec = Record {
        path: file_name(pkg).to_string_lossy().into_owned(),
        sha256: hex(&sha),
        size,
    };
    let out = sidecar_of(pkg);
    write_manifest(&out, &[rec])?;
    Ok(out)
}

/// Prüft ein gesiegeltes Paket gegen seine Seitenwagen-Datei.
pub fn check(pkg: &Path) -> Result<()> {
    let side = sidecar_of(pkg);
    let records = read_manifest(&side)?;
    if records.len() != 1 || records[0].path != *file_name(pkg).to_string_lossy() {
        bail!("{side:?}: erwartet genau einen Datensatz über {pkg:?}");
    }
    let (sha, size) = sha_file(pkg)?;
    if hex(&sha) != records[0].sha256 || size != records[0].size {
        bail!("{pkg:?}: Paket passt nicht zum Manifest (beschädigt oder getauscht?)");
    }
    Ok(())
}

// ---------- release.toml ----------

/// Ein Auslageeintrag: Quelldatei -> Zielort.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseFile {
    pub src: String,
    pub dest: String,
}

/// Der Inhalt einer release.toml.
#[derive(Debug, Clone)]
pub struct Release {
    pub name: String,
    pub version: String,
    pub files: Vec<ReleaseFile>,
}

/// Name: Kleinbuchstaben/Ziffern-Segmente, durch Punkt/Bindestrich
/// getrennt (umkehrbar und überall tragbar).
fn name_zulässig(s: &str) -> bool {
    let mut letzte_bindestrich_punkt = true; // Segmentanfang
    for c in s.chars() {
        if c == '.' || c == '-' {
            if letzte_bindestrich_punkt {
                return false;
            }
            letzte_bindestrich_punkt = true;
        } else if c.is_ascii_lowercase() || c.is_ascii_digit() {
            letzte_bindestrich_punkt = false;
        } else {
            return false;
        }
    }
    !s.is_empty() && !letzte_bindestrich_punkt
}

/// Semver 2.0: major.minor.patch[-prerelease][+build], keine
/// führenden Nullen in numerischen Anteilen.
pub(crate) fn semver_zulässig(s: &str) -> bool {
    fn numerisch(t: &str) -> bool {
        !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()) && (t == "0" || !t.starts_with('0'))
    }
    fn kennung(t: &str, prerelease: bool) -> bool {
        !t.is_empty()
            && t.split('.').all(|id| {
                !id.is_empty()
                    && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                    && (!prerelease
                        || !id.bytes().all(|c| c.is_ascii_digit())
                        || !id.starts_with('0'))
            })
    }
    let (rest, build) = match s.split_once('+') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    if let Some(b) = build {
        if !kennung(b, false) {
            return false;
        }
    }
    let (core, pre) = match rest.rfind('-') {
        Some(i) => (&rest[..i], Some(&rest[i + 1..])),
        None => (rest, None),
    };
    let teile: Vec<&str> = core.split('.').collect();
    if teile.len() != 3 || !teile.iter().all(|t| numerisch(t)) {
        return false;
    }
    match pre {
        Some(p) => kennung(p, true),
        None => true,
    }
}

/// Zielort prüfen: relativ, sauber, Slash-Getrennt, ohne Ausstiege.
fn ziel_sicher(dest: &str) -> Result<()> {
    if dest.is_empty() || dest.starts_with('/') || dest.contains(':') {
        bail!("ziel nicht relativ: {dest:?}");
    }
    let p = Path::new(dest);
    if std::path::MAIN_SEPARATOR != '/' && dest.contains(std::path::MAIN_SEPARATOR) {
        bail!("ziel muss Schrägstriche benutzen: {dest:?}");
    }
    for c in p.components() {
        match c {
            Component::Normal(_) => {}
            _ => bail!("zielpfad verlässt die Auslage: {dest:?}"),
        }
    }
    Ok(())
}

/// Liest eine release.toml: flache `key = value`-Zeilen,
/// Dateieinträge als `file = quelle -> ziel`. Kommentarzeilen mit '#'.
pub fn load_release(path: &Path) -> Result<Release> {
    let text = fs::read_to_string(path).with_context(|| format!("lesen {path:?}"))?;
    let mut name = None;
    let mut version = None;
    let mut files = Vec::new();
    for (nr, roh) in text.lines().enumerate() {
        let zeile = roh.split('#').next().unwrap_or("").trim();
        if zeile.is_empty() {
            continue;
        }
        let Some((key, wert)) = zeile.split_once('=') else {
            bail!("{path:?}:{}: 'key = wert' erwartet", nr + 1);
        };
        let key = key.trim();
        let wert = wert.trim().trim_matches('"').trim().to_string();
        match key {
            "name" => name = Some(wert),
            "version" => version = Some(wert),
            "file" => {
                let Some((src, dest)) = wert.split_once("->") else {
                    bail!("{path:?}:{}: 'quelle -> ziel' erwartet", nr + 1);
                };
                let src = src.trim().trim_matches('"').to_string();
                let dest = dest.trim().trim_matches('"').to_string();
                ziel_sicher(&dest)?;
                files.push(ReleaseFile { src, dest });
            }
            other => bail!("{path:?}:{}: unbekannter schlüssel {other:?}", nr + 1),
        }
    }
    let name = name.context("release.toml: name fehlt")?;
    let version = version.context("release.toml: version fehlt")?;
    if !name_zulässig(&name) {
        bail!("release.toml: name {name:?} nicht zulässig (klein, [a-z0-9.-])");
    }
    if !semver_zulässig(&version) {
        bail!("release.toml: version {version:?} ist kein Semver 2.0");
    }
    if files.is_empty() {
        bail!("release.toml: mindestens ein file-Eintrag");
    }
    let mut seen: Vec<String> = files.iter().map(|f| f.dest.clone()).collect();
    seen.sort();
    if seen.windows(2).any(|w| w[0] == w[1]) {
        bail!("release.toml: doppeltes ziel in datei-liste");
    }
    Ok(Release {
        name,
        version,
        files,
    })
}

// ---------- Auslage bauen und ärztlich prüfen ----------

/// Baum aus einer release.toml bauen: Dateien kopieren, jedes .rpak
/// siegeln, `launcher.manifest.jsonl` über den sichtbaren Stand legen.
/// Deterministisch: dieselben Quellen ergeben dieselben Bytes.
pub fn assemble(release: &Release, root: &Path, out: &Path) -> Result<usize> {
    if out.exists() {
        bail!("auslage existiert schon: {out:?} (leer lassen, dann ist sie das Ergebnis)");
    }
    fs::create_dir_all(out)?;
    let mut records = Vec::new();
    for f in &release.files {
        let src = root.join(&f.src);
        let bytes = fs::read(&src).with_context(|| format!("lesen {src:?}"))?;
        let dest = out.join(&f.dest);
        if let Some(dir) = dest.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(&dest, &bytes)?;
        if f.dest.ends_with(".rpak") {
            seal(&dest)?;
        }
        records.push(Record {
            path: f.dest.clone(),
            sha256: hex(&sha_of(&bytes)),
            size: bytes.len() as u64,
        });
    }
    // Der Meta-Name und die Version wandern in eine winzige datei, damit
    // der Launcher beides ohne Format-Erfindung ablesen kann.
    let meta = format!("{} {}\n", release.name, release.version);
    fs::write(out.join("release.info"), &meta)?;
    let mut mit_meta = records.clone();
    mit_meta.push(Record {
        path: "release.info".to_string(),
        sha256: hex(&sha_of(meta.as_bytes())),
        size: meta.len() as u64,
    });
    write_manifest(&out.join(MANIFEST_NAME), &mit_meta)?;
    Ok(release.files.len())
}

/// Ein Delta-Angebot, das die Publikationsseite gelegt hat (M24, Kiste 5):
/// der Pfad in der Auslage, die Bytegröße des Deltas und was die ganze
/// Datei kostet. Das Delta bindet die *vorherige* Auslage als Basis —
/// wer weiter zurücksteht, fällt auf die ganze Datei zurück.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Angebot {
    pub pfad: String,
    pub delta_bytes: u64,
    pub ganze_bytes: u64,
}

/// Der Meta-Stoff einer Auslage, der nie als Delta angeboten wird:
/// das Manifest und die winzige Meta-Datei aus [`assemble`].
fn ist_meta(rel: &str) -> bool {
    rel == MANIFEST_NAME || rel == "release.info"
}

/// Die Publikationsseite des Delta-Pfads (M24, Kiste 5): legt neben
/// jede Datei in `auslage`, die es in `vorher` schon gab *und die sich
/// geändert hat*, das Angebot `<pfad>.rdif` — die Basis ist die vorige
/// Version. Unveränderte Dateien, neue Dateien, Manifest und
/// release.info bekommen keins; ebenso keine Datei, deren Basis die
/// u32-Grenze des RDIF1-Kopfs übersteigt. Deterministisch: dieselben
/// zwei Auslagen legen bitgleiche Angebote. Der Update-Lauf
/// (`update::anwende_deltas`) findet sie als side-by-side-Angebot und
/// fällt fehlend oder auf falscher Basis ehrlich auf die ganze Datei.
pub fn lege_delta_angebote(auslage: &Path, vorher: &Path) -> Result<Vec<Angebot>> {
    if !vorher.is_dir() {
        bail!("vorherige Auslage nicht gefunden: {vorher:?}");
    }
    if !auslage.is_dir() {
        bail!("Auslage nicht gefunden: {auslage:?}");
    }
    let alt: std::collections::HashMap<String, PathBuf> = collect_tree(vorher)?
        .into_iter()
        .filter(|(rel, _)| !ist_meta(rel) && !rel.ends_with(crate::update::DELTA_ENDUNG))
        .collect();
    let mut angebote = Vec::new();
    for (rel, abs) in collect_tree(auslage)? {
        if ist_meta(&rel) || rel.ends_with(crate::update::DELTA_ENDUNG) {
            continue;
        }
        let Some(alter_weg) = alt.get(&rel) else {
            continue; // neu in der Auslage — keine Basis, kein Angebot
        };
        let alte = fs::read(alter_weg).with_context(|| format!("lesen {alter_weg:?}"))?;
        let neue = fs::read(&abs).with_context(|| format!("lesen {abs:?}"))?;
        if crate::sha_of(&alte) == crate::sha_of(&neue) {
            continue; // unverändert — es wandert nichts, auch kein Delta
        }
        if alte.len() >= u32::MAX as usize {
            continue; // die Basis sprengt den RDIF1-Kopf — ganze Datei
        }
        let rdif = crate::delta::delta(&alte, &neue).with_context(|| format!("delta {rel}"))?;
        let weg = auslage.join(format!("{rel}{}", crate::update::DELTA_ENDUNG));
        fs::write(&weg, &rdif).with_context(|| format!("schreiben {weg:?}"))?;
        angebote.push(Angebot {
            pfad: rel,
            delta_bytes: rdif.len() as u64,
            ganze_bytes: neue.len() as u64,
        });
    }
    Ok(angebote)
}

/// Ein Arztbefund.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Befund {
    pub pfad: String,
    pub grund: String,
}

/// Leck-Fragmente: Buildmaschinen-Pfad-Spuren, die in einem Release
/// nichts verloren haben (Kleinschreibung, der Text wird klein
/// verglichen). Wir absichtlich fragmentiert — das Repo selbst soll
/// die vollen Muster nicht enthalten, damit der
/// Veröffentlichungs-Scan (und unseres eigene `doctor`-Logik) nicht
/// an Eigenfunden erstickt.
const LECK_FRAGMENTE: &[(&str, &str)] = &[
    ("dev-", "disk-by"), // NAS-Laufwerk
    ("nas/", "projekt"), // Projektwurzel
    ("/hom", "e/"),      // Home-Verzeichnisse
    ("c:\\u", "sers"),   // Windows-Heime
];

/// Ärztliche Prüfung der Auslage: alles UTF-8, kein Pfad-Leck.
/// `.rpak` und `.manifest.jsonl` an sich sind erlaubt (binär bzw. Hex).
pub fn doctor(dir: &Path) -> Result<Vec<Befund>> {
    let mut befunde = Vec::new();
    for (rel, abs) in collect_tree(dir)? {
        let bytes = fs::read(&abs)?;
        if rel.ends_with(".rpak") {
            // Archiv: Footer muss lesbar sein — mehr prüft der Launcher.
            match crate::Archive::open(&abs) {
                Ok(mut a) => {
                    for fund in a.verify()? {
                        befunde.push(Befund {
                            pfad: rel.clone(),
                            grund: fund,
                        });
                    }
                }
                Err(e) => befunde.push(Befund {
                    pfad: rel.clone(),
                    grund: e.to_string(),
                }),
            }
            continue;
        }
        if rel.ends_with(crate::update::DELTA_ENDUNG) {
            // Delta-Angebot (Kiste 5): binär, darf hier stehen. Der Kopf
            // trägt beide Enden — der Arzt prüft, was die Auslage beweisen
            // kann: Magie, Kopflänge und die versprochene Ziel-Summe gegen
            // die Nachbar-Datei. Die Basis liegt in der *vorherigen*
            // Auslage; ein Delta auf fremder Basis erkennt erst der Lauf.
            if bytes.len() < crate::delta::HEAD_LEN || &bytes[..8] != crate::delta::MAGIC {
                befunde.push(Befund {
                    pfad: rel.clone(),
                    grund: "kein RDIF1-Delta (Magie fehlt)".to_string(),
                });
                continue;
            }
            let nachbar = dir.join(rel.trim_end_matches(crate::update::DELTA_ENDUNG));
            match fs::read(&nachbar) {
                Ok(daten) => {
                    let soll = &bytes[64..crate::delta::HEAD_LEN];
                    if crate::sha_of(&daten)[..] != *soll {
                        befunde.push(Befund {
                            pfad: rel.clone(),
                            grund: "delta verspricht eine andere summe als die nachbar-datei"
                                .to_string(),
                        });
                    }
                }
                Err(_) => befunde.push(Befund {
                    pfad: rel.clone(),
                    grund: "delta-angebot ohne nachbar-datei".to_string(),
                }),
            }
            continue;
        }
        let Ok(text) = std::str::from_utf8(&bytes) else {
            befunde.push(Befund {
                pfad: rel,
                grund: "kein UTF-8 (nur .rpak darf binär sein)".to_string(),
            });
            continue;
        };
        if rel.ends_with(MANIFEST_NAME) || rel.ends_with(".manifest.jsonl") {
            // Manifest: Struktur prüfen, Hex ist kein Leck.
            if let Err(e) = read_manifest(&abs) {
                befunde.push(Befund {
                    pfad: rel.clone(),
                    grund: e.to_string(),
                });
            }
        }
        let lowercase = text.to_lowercase();
        for (a, b) in LECK_FRAGMENTE {
            let muster = format!("{a}{b}");
            if lowercase.contains(&muster) {
                befunde.push(Befund {
                    pfad: rel.clone(),
                    grund: format!("pfad-leck enthält Baumaschinen-Spur {a:?}"),
                });
            }
        }
    }
    Ok(befunde)
}
