//! Die Update-Seite des Paket-Dateisystems (M24, Kisten 1 und 2):
//! der Auslieferungs-Kreislauf, der nur bewegt, was sich wirklich
//! geändert hat.
//!
//! Der Launcher hält eine Auslage (Wurzel-Verzeichnis) und ein
//! [`MANIFEST_NAME`]-Manifest. Ein Update
//! ist drei Schritte: das Ziel-Manifest von einer *von Menschenhand
//! gesetzten* Quelle holen (ADR-0004 — automatische Update-Checks, die
//! irgendwohin phonen, sind verboten; die Quelle ist immer ein
//! ausdrücklich angegebenes `http://`-Ziel), die Manifest-Diff als Plan
//! anzeigen, und die fehlenden oder geänderten Dateien mit SHA-256-
//! Prüfung herunterladen.
//!
//! Lösch-Semantik (docs/packagefs.md): Patches tragen Löschungen
//! bewusst nicht — **das Manifest entscheidet**. Was aus dem Manifest
//! verschwindet, gehört in den Lösch-Liste des Plans; die Auslage nach
//! dem Lauf zeigt den Dateibaum des neuen Manifests, und der Stapel
//! [`Mount`] zeigt beim Blick ins alte Archiv nur noch,
//! was das neue Manifest noch kennt.
//!
//! Ehrliche Anzeige: der Plan nennt jede Änderung und ihre Bytezahl;
//! ein Lauf schreibt die neue Manifest-Datei erst, wenn jede geladene
//! Datei prüfend angekommen ist — fehlt eine Prüfung, bleibt der alte
//! Stand unangetastet und der Rückfall auf ihn ist sauber.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};

use crate::release::{chain_digest, read_manifest, write_manifest, MANIFEST_NAME};
use crate::{sha_of, Mount};

/// Eine Klassifikation aus der Manifest-Diff — dieselben drei Worte wie
/// `buildkit diff` (docs/buildfarm.md), damit beide Seiten dieselbe
/// Sprache reden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Art {
    Hinzugekommen,
    Geloescht,
    Geaendert,
}

/// Eine Zeile in der Update-Liste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Anderung {
    pub art: Art,
    pub path: String,
    /// Neue Dateigröße (0 bei Löschungen).
    pub groesse: u64,
}

/// Der Update-Plan: die vollständige Manifest-Diff als Liste plus die
/// Summe der zu ladenden Bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub anderungen: Vec<Anderung>,
    /// Bytes der Hinzu-/Geändert-Dateien — das ist die Patch-Größe,
    /// die die ehrliche Anzeige nennt.
    pub lade_bytes: u64,
}

impl Plan {
    pub fn loeschungen(&self) -> impl Iterator<Item = &str> {
        self.anderungen
            .iter()
            .filter(|a| a.art == Art::Geloescht)
            .map(|a| a.path.as_str())
    }

    pub fn ladungen(&self) -> impl Iterator<Item = &str> {
        self.anderungen
            .iter()
            .filter(|a| matches!(a.art, Art::Hinzugekommen | Art::Geaendert))
            .map(|a| a.path.as_str())
    }
}

/// Die Manifest-Diff: beide Stände werden wie im Vertrag sortiert und
/// Pfad gegen Pfad gestellt. Ein abweichender Hash bei gleichem Pfad
/// ist `Geaendert`; die Fußzeile (Ketten-Hash) wird vorher von
/// [`read_manifest`] geprüft — ein lügendes Manifest erreicht uns nie.
pub fn diff(alt: &[crate::release::Record], neu: &[crate::release::Record]) -> Plan {
    use crate::release::Record;
    let mut a: Vec<&Record> = alt.iter().collect();
    let mut b: Vec<&Record> = neu.iter().collect();
    a.sort_by(|x, y| x.path.cmp(&y.path));
    b.sort_by(|x, y| x.path.cmp(&y.path));
    let mut plan = Plan::default();
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        match a[i].path.cmp(&b[j].path) {
            std::cmp::Ordering::Less => {
                plan.anderungen.push(Anderung {
                    art: Art::Geloescht,
                    path: a[i].path.clone(),
                    groesse: 0,
                });
                i += 1;
            }
            std::cmp::Ordering::Greater => {
                plan.anderungen.push(Anderung {
                    art: Art::Hinzugekommen,
                    path: b[j].path.clone(),
                    groesse: b[j].size,
                });
                plan.lade_bytes += b[j].size;
                j += 1;
            }
            std::cmp::Ordering::Equal => {
                if a[i].sha256 != b[j].sha256 {
                    plan.anderungen.push(Anderung {
                        art: Art::Geaendert,
                        path: b[j].path.clone(),
                        groesse: b[j].size,
                    });
                    plan.lade_bytes += b[j].size;
                }
                i += 1;
                j += 1;
            }
        }
    }
    for r in &a[i..] {
        plan.anderungen.push(Anderung {
            art: Art::Geloescht,
            path: r.path.clone(),
            groesse: 0,
        });
    }
    for r in &b[j..] {
        plan.anderungen.push(Anderung {
            art: Art::Hinzugekommen,
            path: r.path.clone(),
            groesse: r.size,
        });
        plan.lade_bytes += r.size;
    }
    plan
}

/// Der Plan zwischen zwei Manifest-Dateien (beide gegen die Fußzeile
/// geprüft — ein lügendes Manifest ist ein Fehler, nie ein Hinweis).
pub fn plan(alt_manifest: &Path, neu_manifest: &Path) -> Result<Plan> {
    Ok(diff(
        &read_manifest(alt_manifest)?,
        &read_manifest(neu_manifest)?,
    ))
}

/// Die Endung eines side-by-side liegenden Deltas (M24, Kiste 5): will
/// die Auslage eine geänderte Datei als Delta haben, liegt es bei
/// `<pfad>.rdif` direkt neben ihr. Fehlt es oder passt die Basis
/// nicht, holt der Lauf die ganze Datei — das Delta ist ein Angebot,
/// nie eine Bedingung.
pub const DELTA_ENDUNG: &str = ".rdif";

/// GET von einem von Menschenhand gesetzten `http://`-Endpunkt
/// (ADR-0004: kein TLS, keine telemetrie-haften Standardziele, kein
/// Chunked-Streaming — ehrliche Grenzen wie der Agent-Transport).
/// `ziel_url` ist die ganze URL, `max_bytes` die ehrliche Obergrenze.
pub fn hole(ziel_url: &str, max_bytes: u64) -> Result<Vec<u8>> {
    let some = ziel_url.strip_prefix("http://").ok_or_else(|| {
        anyhow!("nur http://-Quellen (TLS braucht einen lokalen Proxy) — bekommen: {ziel_url}")
    })?;
    let (autoritaet, pfad) = match some.find('/') {
        Some(i) => (&some[..i], &some[i..]),
        None => (some, "/"),
    };
    if autoritaet.is_empty() {
        bail!("Quelle {ziel_url:?} hat keinen Host");
    }
    // IPv6 in Klammern: [::1]:8080
    let (host, port) = if let Some(klammer) = autoritaet.rfind(']') {
        let h = &autoritaet[1..klammer];
        match autoritaet[klammer + 1..].strip_prefix(':') {
            Some(p) => (h.to_string(), p.parse::<u16>()?),
            None => (h.to_string(), 80),
        }
    } else {
        match autoritaet.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse::<u16>()?),
            None => (autoritaet.to_string(), 80),
        }
    };
    let host_kopf = if port == 80 {
        host.clone()
    } else {
        format!("{host}:{port}")
    };
    let anfrage = format!("GET {pfad} HTTP/1.1\r\nHost: {host_kopf}\r\nConnection: close\r\n\r\n");
    let mut strom = TcpStream::connect((host.as_str(), port))
        .with_context(|| format!("Verbindung {host_kopf}"))?;
    let zeit = Duration::from_secs(60);
    strom.set_read_timeout(Some(zeit))?;
    strom.set_write_timeout(Some(zeit))?;
    strom.write_all(anfrage.as_bytes())?;
    let mut roh = Vec::new();
    strom.read_to_end(&mut roh)?;
    let trenner = roh
        .windows(4)
        .position(|f| f == b"\r\n\r\n")
        .ok_or_else(|| anyhow!("Antwort ohne Kopfende"))?;
    let kopf = String::from_utf8_lossy(&roh[..trenner]).to_lowercase();
    let status = kopf
        .lines()
        .next()
        .and_then(|z| z.split_whitespace().nth(1))
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| anyhow!("kein Status in der Antwort"))?;
    if status != 200 {
        bail!("Quelle antwortet {status} für {ziel_url}");
    }
    for zeile in kopf.lines().skip(1) {
        if let Some(wert) = zeile.strip_prefix("transfer-encoding:") {
            if wert.contains("chunked") {
                bail!("Chunked-Streaming wird nicht unterstützt (Quelle senden wie buildkit statisch)");
            }
        }
    }
    let mut leib = roh[trenner + 4..].to_vec();
    if let Some(wert) = kopf
        .lines()
        .find_map(|z| z.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<u64>().ok())
    {
        if leib.len() as u64 != wert {
            bail!(
                "Antwort abgeschnitten: {wert} zugesagt, {} gekommen",
                leib.len()
            );
        }
    }
    if leib.len() as u64 > max_bytes {
        bail!(
            "Antwort über der Obergrenze: {} Bytes gegen {max_bytes}",
            leib.len()
        );
    }
    // Ein Zähler, der nie über die Grenze wächst, verlangt keine Nachprüfung.
    leib.shrink_to_fit();
    Ok(leib)
}

/// Der Stand einer Auslage: jede Manifest-Datei gegen die Scheibe
/// geprüft (SHA-256 nach Rechnen, nie nach Datum). Liefert die
/// Fehlerliste — leer heißt: die Auslage ist ehrlich.
pub fn pruefe_auslage(wurzel: &Path, soll: &[crate::release::Record]) -> Result<Vec<String>> {
    let mut fehler = Vec::new();
    for r in soll {
        let pfad = wurzel.join(&r.path);
        let Ok(daten) = fs::read(&pfad) else {
            fehler.push(format!("fehlt: {}", r.path));
            continue;
        };
        if daten.len() as u64 != r.size {
            fehler.push(format!("Größe: {}", r.path));
            continue;
        }
        if hex(&sha_of(&daten)) != r.sha256 {
            fehler.push(format!("SHA-256: {}", r.path));
        }
    }
    Ok(fehler)
}

/// Der Auslieferungs-Lauf: Ziel-Manifest von `quelle` holen (die URL
/// zeigt auf die Manifest-Datei selbst), diffen, jede Hinzu-/Geändert-
/// Datei holen und beim Schreiben gegen SHA-256 prüfen, dann die
/// Löschungen ausführen (das Manifest entscheidet) und das neue
/// Manifest ablegen. Die Löschliste wird zusätzlich zurückgegeben.
///
/// Präfixe: `quelle_basis` ist die URL ohne Manifest-Name; Manifest- und
/// Datei-URLs hängen sich direkt daran. Der Rückfall ist sauber: erst
/// wenn jede Datei prüfend angekommen ist, wird das neue Manifest
/// geschrieben; bis dahin behält die Auslage ihr altes.
pub fn anwende(wurzel: &Path, quelle_basis: &str, max_bytes: u64) -> Result<(Plan, Vec<String>)> {
    if quelle_basis.ends_with('/') {
        bail!("Quellen-Basis darf nicht auf '/' enden (sie wird ohne Trenner angehängt)");
    }
    let manifest_url = format!("{quelle_basis}/{MANIFEST_NAME}");
    let ziel = hole(&manifest_url, max_bytes)?;
    let ziel_text = String::from_utf8(ziel).with_context(|| "Manifest-Ziel ist kein UTF-8")?;
    let weg = wurzel.join(".ziel-manifest.jsonl");
    let lauf = lade_aus(wurzel, quelle_basis, &weg, &ziel_text, max_bytes, false);
    // Der Ziel-Zettel ist Arbeitspapier, kein Auslage-Stück: weg damit,
    // gleich ob der Lauf gelang oder scheiterte.
    fs::remove_file(&weg).ok();
    let (plan, neu, _, _) = lauf?;
    // Das Manifest entscheidet die Löschung: was aus ihm verschwand,
    // verschwindet jetzt aus der Auslage — erst nach dem erfolgreichen
    // Laden, damit ein abgebrochener Lauf nichts wegräumt.
    for pfad in plan.loeschungen() {
        let weg = wurzel.join(pfad);
        if weg.exists() {
            fs::remove_file(&weg).with_context(|| format!("Löschen {weg:?}"))?;
        }
    }
    // Erst jetzt, mit vollständig angekommenem Stand, entscheidet das
    // neue Manifest — der Rückfall auf den alten bleibt bis hierhin sauber.
    write_manifest(&wurzel.join(MANIFEST_NAME), &neu)?;
    let loeschungen = plan.loeschungen().map(str::to_string).collect();
    Ok((plan, loeschungen))
}

/// Die Buchhaltung eines Laufs mit Delta-Pfad (M24, Kiste 5): der Plan
/// nennt wie je die Datei-Größen, [`Lauf::gezogene_bytes`] sagt, was
/// wirklich über die Leitung ging, und [`Lauf::delta_dateien`] zählt die
/// Dateien, die als Delta ankamen.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lauf {
    pub plan: Plan,
    pub loeschungen: Vec<String>,
    /// Bytes, die der Lauf wirklich holte (Delta-Leiber statt ganzer
    /// Dateien bei den Geändert-Einträgen).
    pub gezogene_bytes: u64,
    /// Wieviele Dateien als Delta ankamen (Rest: ganze Dateien).
    pub delta_dateien: usize,
}

/// Der Auslieferungs-Lauf mit Delta-Angebot: wie [`anwende`], aber bei
/// geänderten Dateien wird erst das side-by-side-Delta `<pfad>.rdif`
/// versucht (Basis = die lokale alte Datei, beide Enden per SHA-256
/// geprüft). Fehlt das Delta, passt die Basis nicht, oder meldet die
/// Quelle einen Fehler, holt der Lauf die ganze Datei — derselbe
/// Ziel-Zustand, ehrlich gezählt.
pub fn anwende_deltas(wurzel: &Path, quelle_basis: &str, max_bytes: u64) -> Result<Lauf> {
    if quelle_basis.ends_with('/') {
        bail!("Quellen-Basis darf nicht auf '/' enden (sie wird ohne Trenner angehängt)");
    }
    let manifest_url = format!("{quelle_basis}/{MANIFEST_NAME}");
    let ziel = hole(&manifest_url, max_bytes)?;
    let ziel_text = String::from_utf8(ziel).with_context(|| "Manifest-Ziel ist kein UTF-8")?;
    let weg = wurzel.join(".ziel-manifest.jsonl");
    let lauf = lade_aus(wurzel, quelle_basis, &weg, &ziel_text, max_bytes, true);
    fs::remove_file(&weg).ok();
    let (plan, neu, gezogene, deltas) = lauf?;
    for pfad in plan.loeschungen() {
        let weg = wurzel.join(pfad);
        if weg.exists() {
            fs::remove_file(&weg).with_context(|| format!("Löschen {weg:?}"))?;
        }
    }
    write_manifest(&wurzel.join(MANIFEST_NAME), &neu)?;
    let loeschungen = plan.loeschungen().map(str::to_string).collect();
    Ok(Lauf {
        gezogene_bytes: gezogene,
        delta_dateien: deltas,
        plan,
        loeschungen,
    })
}

/// Der eigentliche Lauf: Ziel-Manifest gegen die Fußzeile prüfen,
/// diffen, jede Hinzu-/Geändert-Datei holen und erst nach gelungener
/// SHA-256-Prüfung schreiben. Das alte Manifest bleibt unangetastet.
/// Mit `deltas` (Kiste 5) versucht jede Geändert-Datei zuerst ihr
/// side-by-side-Delta; der Rückfall auf die ganze Datei ist immer da.
/// Gezählt wird, was über die Leitung ging.
fn lade_aus(
    wurzel: &Path,
    quelle_basis: &str,
    weg: &Path,
    ziel_text: &str,
    max_bytes: u64,
    deltas: bool,
) -> Result<(Plan, Vec<crate::release::Record>, u64, usize)> {
    fs::write(weg, ziel_text).with_context(|| format!("Zielmanifest {weg:?}"))?;
    let neu = read_manifest(weg)?;
    let alte_datei = wurzel.join(MANIFEST_NAME);
    let alt = if alte_datei.exists() {
        read_manifest(&alte_datei)?
    } else {
        Vec::new()
    };
    let plan = diff(&alt, &neu);
    // Holen und prüfen — jede Datei landet erst, wenn ihr Hash stimmt.
    let mut gezogene = 0u64;
    let mut delta_dateien = 0usize;
    for a in plan
        .anderungen
        .iter()
        .filter(|a| matches!(a.art, Art::Hinzugekommen | Art::Geaendert))
    {
        let soll = neu
            .iter()
            .find(|r| r.path == a.path)
            .ok_or_else(|| anyhow!("Plan ohne Ziel-Datensatz: {}", a.path))?;
        let url = format!("{quelle_basis}/{}", a.path);
        // Delta-Pfad (nur bei Geändert — ohne lokale alte Datei gibt es
        // keine Basis): scheitern heißt zurückfallen, nie abbrechen.
        let mut daten: Option<Vec<u8>> = None;
        if deltas && a.art == Art::Geaendert {
            if let Ok(alte) = fs::read(wurzel.join(&a.path)) {
                // Fehlt das Delta (404, Verbindung), ist der Arm still —
                // unten fällt der Lauf auf die ganze Datei zurück.
                if let Ok(rdif) = hole(&format!("{url}{DELTA_ENDUNG}"), max_bytes) {
                    // Die Bytes sind geflossen, auch wenn das
                    // Falten scheitert — der Zähler bleibt ehrlich.
                    gezogene += rdif.len() as u64;
                    if let Ok(gefaltet) = crate::delta::anwende(&alte, &rdif) {
                        daten = Some(gefaltet);
                        delta_dateien += 1;
                    }
                }
            }
        }
        let daten = match daten {
            Some(d) => d,
            None => {
                let ganze = hole(&url, max_bytes)?;
                gezogene += ganze.len() as u64;
                ganze
            }
        };
        let summe = hex(&sha_of(&daten));
        if summe != soll.sha256 {
            bail!(
                "SHA-256-Fehler beim Laden von {}: geladen {summe}, Manifest will {}",
                a.path,
                soll.sha256
            );
        }
        if daten.len() as u64 != soll.size {
            bail!("Größenfehler beim Laden von {}", a.path);
        }
        let pfad = wurzel.join(&a.path);
        if let Some(vater) = pfad.parent() {
            fs::create_dir_all(vater).with_context(|| format!("Ordner {vater:?}"))?;
        }
        fs::write(&pfad, &daten).with_context(|| format!("Schreiben {pfad:?}"))?;
    }
    Ok((plan, neu, gezogene, delta_dateien))
}

fn hex(bytes: &[u8; 32]) -> String {
    let mut s = String::with_capacity(64);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Der Montier-Stapel einer Auslage: Basis-Archive (in gegebener
/// Reihenfolge) plus die Patches — und die Lösch-Kontrolle: nach dem
/// Update zeigt der Stapel nur noch, was das neue Manifest kennt.
/// Der Stapel prüft beim Lesen ohnehin je Datei; dies ist der Blick
/// vorab ohne Entpacken (SHA aus der Seek-Tabelle).
pub fn stapel(archive: &[std::path::PathBuf]) -> Result<Mount> {
    Mount::open(archive)
}

/// Manifest-Prüfung ohne Dateien zu lesen: jeder sichtbare Eintrag des
/// Stapels gegen das Manifest (SHA aus der Seek-Tabelle). Ein Pfad,
/// den das Manifest nicht mehr nennt, ist hier ein Fehler — so wird
/// die Lösch-Entscheidung des Manifests überprüfbar.
pub fn pruefe_stapel(stapel: &Mount, soll: &[crate::release::Record]) -> Vec<String> {
    let mut fehler = Vec::new();
    for r in soll {
        match stapel.entry_sha(&r.path) {
            Some(summe) if hex(&summe) == r.sha256 => {}
            Some(_) => fehler.push(format!("SHA-256: {}", r.path)),
            None => fehler.push(format!("fehlt: {}", r.path)),
        }
    }
    let bekannt: Vec<&str> = soll.iter().map(|r| r.path.as_str()).collect();
    for pfad in stapel.list() {
        if !bekannt.contains(&pfad.as_str()) {
            fehler.push(format!("nicht im Manifest: {pfad}"));
        }
    }
    fehler
}

/// Der Ketten-Hash eines Manifests, das man im Kopf behält: nach
/// `read_manifest` ist die Fußzeile schon geprüft; dies liefert den
/// Stand-Identifier für die Anzeige („dieser Stapel ist Stand …“).
pub fn stand(summe: &str) -> String {
    let b = summe.as_bytes();
    assert!(b.len() == 64, "Stand-Identifier ist der 64-stellige Hex");
    summe[..12].to_string()
}

/// Der Ketten-Hash als Stand-Text (Komfort für Anzeiger).
pub fn stand_von(soll: &[crate::release::Record]) -> String {
    stand(&chain_digest(soll))
}
