//! Die Versions-Kette (M24, Kiste 3): welcher Patch auf welchen Stand
//! passt — als Buch, das sich ehrlich auflösen lässt.
//!
//! Ein Stand ist nicht die Versions-*Nr*: er ist der Ketten-Hash des
//! Manifests, das die Auslage beschreibt (`release::chain_digest`).
//! Zwei Auslagen können dieselbe Number tragen und doch verschiedene
//! Stände sein — deshalb hält jede Kante beide Enden fest: der
//! Basis-Hash (`from`) und der Hash, der nach dem Patch dasteht (`to`). Eine
//! Kante, deren `from` nicht zum wirklichen Stand passt, wird nicht
//! angewandt, sondern als Sackgasse gemeldet.
//!
//! Das Buch ist eine JSONL-Datei (eine Kante pro Zeile, Schlüssel in
//! fester Reihenfolge, unbekannte Schlüssel sind ein Fehler — derselbe
//! strenge Geist wie im Manifest-Vertrag):
//!
//! ```text
//! {"patch":"1.1.0","base":"1.0.0","archive":"patches/spiel-1.1.0.rpak","from":"<64 hex>","to":"<64 hex>"}
//! ```
//!
//! `base` ist die Versions-Nummer, auf der der Patch verkauft wurde;
//! `"*"` heißt „jede Nummer" — die Hash-Klammer entscheidet trotzdem.
//! Die Auflösung ist eine Suche über Kanten von `from` nach `to`:
//! sie findet jeden erreichbaren Stand und nennt jede Sackgasse beim
//! Namen. Herunterladen und Anwenden erledigt [`crate::update`]; dieses
//! Modul beantwortet nur die Frage, welche Kante überhaupt zieht.

use std::cmp::Ordering;
use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::release::semver_zulässig;

/// Eine Kante der Landkarte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kante {
    /// Version, die der Patch herstellt (Semver 2.0).
    pub patch: String,
    /// Version, für die er gemacht wurde — `"*"` für „jede".
    pub basis: String,
    /// Archiv-Relativpfad des Patches (kein Absolutpfad, kein Aufstieg).
    pub archiv: String,
    /// Ketten-Hash des Manifests, auf dem der Patch zieht.
    pub von: String,
    /// Ketten-Hash des Manifests danach.
    pub nach: String,
}

impl Kante {
    /// Zeilentext nach dem Vertrag (Schlüssel in fester Reihenfolge).
    pub fn line(&self) -> String {
        format!(
            "{{\"patch\":\"{}\",\"base\":\"{}\",\"archive\":\"{}\",\"from\":\"{}\",\"to\":\"{}\"}}",
            self.patch, self.basis, self.archiv, self.von, self.nach
        )
    }

    /// true, wenn die Kante auf diesen Stand zieht.
    pub fn zieht(&self, stand: &str) -> bool {
        self.von == stand
    }
}

fn parse_zeile(line: &str) -> Result<Kante> {
    let paarweise = kette_json(line)?;
    let mut patch = None;
    let mut basis = None;
    let mut archiv = None;
    let mut von = None;
    let mut nach = None;
    for (schluessel, wert) in paarweise {
        match schluessel.as_str() {
            "patch" => patch = Some(wert),
            "base" => basis = Some(wert),
            "archive" => archiv = Some(wert),
            "from" => von = Some(wert),
            "to" => nach = Some(wert),
            anderer => bail!("kette: unbekannter schlüssel {anderer:?} in {line}"),
        }
    }
    let (Some(p), Some(b), Some(a), Some(f), Some(t)) = (patch, basis, archiv, von, nach) else {
        bail!("kette: zeile unvollständig: {line}");
    };
    Ok(Kante {
        patch: p,
        basis: b,
        archiv: a,
        von: f,
        nach: t,
    })
}

/// Flaches JSON-Objekt zu Paaren (Schlüssel und Werte sind hier
/// Zeichenketten; Zahlen hätte das Ketten-Buch nicht verdient).
fn kette_json(line: &str) -> Result<Vec<(String, String)>> {
    let b = line.as_bytes();
    let mut i = 0usize;
    fn leer(b: &[u8], i: &mut usize) {
        while *i < b.len() && (b[*i] as char).is_ascii_whitespace() {
            *i += 1;
        }
    }
    fn text(b: &[u8], i: &mut usize) -> Result<String> {
        if b.get(*i) != Some(&b'"') {
            bail!("kette: zeichenkette erwartet");
        }
        *i += 1;
        let mut s = String::new();
        while *i < b.len() {
            match b[*i] {
                b'"' => {
                    *i += 1;
                    return Ok(s);
                }
                b'\\' => {
                    *i += 1;
                    match b.get(*i) {
                        Some(b'"') => s.push('"'),
                        Some(b'\\') => s.push('\\'),
                        Some(b'/') => s.push('/'),
                        Some(b'n') => s.push('\n'),
                        Some(b't') => s.push('\t'),
                        Some(b'r') => s.push('\r'),
                        anderer => bail!("kette: unzulässige flucht {anderer:?}"),
                    }
                    *i += 1;
                }
                c => {
                    s.push(c as char);
                    *i += 1;
                }
            }
        }
        bail!("kette: zeichenkette nicht geschlossen");
    }
    leer(b, &mut i);
    if b.get(i) != Some(&b'{') {
        bail!("kette: objekt erwartet");
    }
    i += 1;
    let mut out = Vec::new();
    loop {
        leer(b, &mut i);
        if b.get(i) == Some(&b'}') {
            i += 1;
            leer(b, &mut i);
            if i != b.len() {
                bail!("kette: müll nach dem objekt");
            }
            return Ok(out);
        }
        let schluessel = text(b, &mut i)?;
        leer(b, &mut i);
        if b.get(i) != Some(&b':') {
            bail!("kette: : erwartet");
        }
        i += 1;
        leer(b, &mut i);
        let wert = text(b, &mut i)?;
        out.push((schluessel, wert));
        leer(b, &mut i);
        match b.get(i) {
            Some(b',') => i += 1,
            Some(b'}') => {}
            _ => bail!("kette: , oder }} erwartet"),
        }
    }
}

fn hash_pruef(summe: &str, wo: &str) -> Result<()> {
    if summe.len() != 64 && summe.len() != 12 {
        bail!("kette: {wo} ist kein Ketten-Hash (12 oder 64 Hexstellen)");
    }
    if !summe.bytes().all(|c| c.is_ascii_hexdigit()) {
        bail!("kette: {wo} kein Hex: {summe:?}");
    }
    Ok(())
}

fn pfad_pruef(pfad: &str) -> Result<()> {
    if pfad.is_empty() || pfad.starts_with('/') || pfad.contains('\\') {
        bail!("kette: archiv-pfad {pfad:?} nicht relativ und schrägstrich-getrennt");
    }
    if pfad.split('/').any(|s| s == ".." || s.is_empty()) {
        bail!("kette: archiv-pfad {pfad:?} steigt aus oder ist hohl");
    }
    Ok(())
}

/// Das Buch prüfen: Versionen sind Semver, Hashes sind Hashes, Pfade
/// sind Pfade, und keine Kante ist ihr eigenes Echo.
pub fn pruefe(kanten: &[Kante]) -> Result<()> {
    for k in kanten {
        if !semver_zulässig(&k.patch) {
            bail!("kette: patch-version {:?} ist kein Semver", k.patch);
        }
        if k.basis != "*" && !semver_zulässig(&k.basis) {
            bail!("kette: basis-version {:?} ist kein Semver", k.basis);
        }
        hash_pruef(&k.von, "from")?;
        hash_pruef(&k.nach, "to")?;
        pfad_pruef(&k.archiv)?;
        if k.von == k.nach {
            bail!("kette: {} zieht ins eigene echo (from == to)", k.patch);
        }
    }
    let mut schlüssel: Vec<(String, String)> = kanten
        .iter()
        .map(|k| (k.von.clone(), k.patch.clone()))
        .collect();
    schlüssel.sort();
    if schlüssel.windows(2).any(|w| w[0] == w[1]) {
        bail!("kette: doppelte kante (gleicher ausgangs-stand und patch-version)");
    }
    Ok(())
}

/// Kurzer Stand-Identifier für die Anzeige.
pub fn kurz(summe: &str) -> &str {
    &summe[..summe.len().min(12)]
}

/// Buch lesen und gegen den Vertrag prüfen.
pub fn lese(pfad: &Path) -> Result<Vec<Kante>> {
    let text = fs::read_to_string(pfad).with_context(|| format!("Kette {pfad:?}"))?;
    let mut kanten = Vec::new();
    for (nr, zeile) in text.lines().enumerate() {
        if zeile.is_empty() {
            continue;
        }
        let kante = parse_zeile(zeile).with_context(|| format!("Kette {pfad:?}:{}:", nr + 1))?;
        kanten.push(kante);
    }
    pruefe(&kanten).with_context(|| format!("Kette {pfad:?}"))?;
    Ok(kanten)
}

/// Buch schreiben: deterministisch sortiert, eine Kante pro Zeile.
pub fn schreibe(pfad: &Path, kanten: &[Kante]) -> Result<()> {
    pruefe(kanten)?;
    let mut sortiert = kanten.to_vec();
    sortiert.sort_by(|a, b| (&a.von, &a.nach, &a.patch).cmp(&(&b.von, &b.nach, &b.patch)));
    let mut inhalt = String::new();
    for k in &sortiert {
        inhalt.push_str(&k.line());
        inhalt.push('\n');
    }
    fs::write(pfad, inhalt).with_context(|| format!("Kette {pfad:?}"))?;
    Ok(())
}

/// Ein Schritt des Weges: die Kante und die Zahl der Bytes, die der
/// Pfad an dieser Stelle bewegt (aus dem Plan, wenn er vorliegt).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schritt {
    pub kante: Kante,
    /// Von diesem Stand …
    pub aus: String,
    /// … zu diesem Stand.
    pub an: String,
}

/// Der Weg von einem Stand zu einem Ziel: die kürzeste Kantenfolge,
/// die den Ziel-*Stand* erreicht. `ziel` ist ein Ketten-Hash — wer
/// nach einer Versions-Nummer sucht, nimmt [`weg_nach_version`].
///
/// Ehrlich: es gibt keinen stillen Rückfall. Kein Weg heißt Fehler,
/// und der Fehler nennt die Stände, die die Landkarte kennt.
pub fn weg(kanten: &[Kante], von_stand: &str, zu_stand: &str) -> Result<Vec<Schritt>> {
    if von_stand == zu_stand {
        return Ok(Vec::new());
    }
    // Knoten: (Stand, Kante hierher, Vorgänger-Knoten). Breite zuerst,
    // also ist der erste Fund der kürzeste Weg.
    let mut knoten: Vec<(&str, Option<usize>, usize)> = vec![(von_stand, None, 0)];
    let mut front = vec![0usize];
    while !front.is_empty() {
        let mut nächste = Vec::new();
        for idx in front {
            for (nr, k) in kanten.iter().enumerate() {
                if k.von != knoten[idx].0 || knoten.iter().any(|(s, _, _)| *s == k.nach) {
                    continue;
                }
                knoten.push((k.nach.as_str(), Some(nr), idx));
                let neu = knoten.len() - 1;
                if k.nach == zu_stand {
                    return ruckwaerts(kanten, &knoten, neu);
                }
                nächste.push(neu);
            }
        }
        front = nächste;
    }
    let bekannt: Vec<String> = kanten
        .iter()
        .map(|k| format!("{} -> {}", kurz(&k.von), kurz(&k.nach)))
        .collect();
    anyhow::bail!(
        "kein weg im ketten-buch von {} nach {} (die landkarte kennt: {})",
        kurz(von_stand),
        kurz(zu_stand),
        bekannt.join(", ")
    )
}

/// Den Weg aus den Vorgänger-Zeigern zusammensetzen (vom Ziel zur
/// Wurzel laufen, dann umdrehen).
fn ruckwaerts(
    kanten: &[Kante],
    knoten: &[(&str, Option<usize>, usize)],
    ende: usize,
) -> Result<Vec<Schritt>> {
    let mut pfad = Vec::new();
    let mut idx = ende;
    while let Some(nr) = knoten[idx].1 {
        let kante = &kanten[nr];
        pfad.push(Schritt {
            kante: kante.clone(),
            aus: kante.von.clone(),
            an: kante.nach.clone(),
        });
        idx = knoten[idx].2;
    }
    pfad.reverse();
    Ok(pfad)
}

/// Der Weg zu einer *Version*: Ziel ist der Stand, den eine Kante mit
/// dieser Patch-Version herstellt. Mehrere Kandidaten (verschiedene
/// Äste) sind erlaubt — der kürzeste Weg gewinnt, bei Gleichstand der
/// lexikografisch kleinere Ziel-Stand, damit die Antwort fest ist.
pub fn weg_nach_version(
    kanten: &[Kante],
    von_stand: &str,
    ziel_version: &str,
) -> Result<Vec<Schritt>> {
    anyhow::ensure!(
        semver_zulässig(ziel_version),
        "ziel-version {ziel_version:?} ist kein Semver"
    );
    let ziele: Vec<&str> = {
        let mut z: Vec<&str> = kanten
            .iter()
            .filter(|k| k.patch == ziel_version)
            .map(|k| k.nach.as_str())
            .collect();
        z.sort_unstable();
        z.dedup();
        z
    };
    anyhow::ensure!(
        !ziele.is_empty(),
        "die landkarte kennt keinen patch auf version {ziel_version}"
    );
    let mut bester: Option<Vec<Schritt>> = None;
    for ziel in ziele {
        let Ok(pfad) = weg(kanten, von_stand, ziel) else {
            continue;
        };
        let besser = match &bester {
            None => true,
            Some(b) => {
                pfad.len() < b.len() || (pfad.len() == b.len() && pfad_ende(&pfad) < pfad_ende(b))
            }
        };
        if besser {
            bester = Some(pfad);
        }
    }
    bester.ok_or_else(|| {
        anyhow::anyhow!(
            "von {} aus ist version {ziel_version} nicht erreichbar (kein anschluss an diesen stand)",
            kurz(von_stand)
        )
    })
}

/// Der Ziel-Stand eines Weges (für die feste Reihenfolge bei Gleichstand).
fn pfad_ende(pfad: &[Schritt]) -> String {
    pfad.last().map(|s| s.an.clone()).unwrap_or_default()
}

/// Semver-Folge zweier Versionen (numerischer Teil, dann Vorab-
/// Anteile; Build-Metadaten sind, wie im Semver-Vertrag, gleichgültig).
/// Nutzt dasselbe Tor wie die `release.toml`: unmögliche Nummern gibt
/// die Funktion als Fehler zurück.
pub fn folge(a: &str, b: &str) -> Result<Ordering> {
    let x = teile(a)?;
    let y = teile(b)?;
    Ok(x.cmp(&y))
}

fn teile(version: &str) -> Result<(u64, u64, u64, Stufe)> {
    anyhow::ensure!(
        semver_zulässig(version),
        "version {version:?} ist kein Semver"
    );
    let kern = version.split(['-', '+']).next().unwrap_or(version);
    let anteile: Vec<u64> = kern
        .split('.')
        .map(|t| t.parse::<u64>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("version {version:?}"))?;
    anyhow::ensure!(
        anteile.len() == 3,
        "version {version:?} hat drei Anteile nötig"
    );
    let vorab = match version.find('-') {
        Some(i) => {
            let ende = version[i..]
                .find('+')
                .map(|e| i + e)
                .unwrap_or(version.len());
            Stufe::Vorab(
                version[i + 1..ende]
                    .split('.')
                    .map(str::to_string)
                    .collect(),
            )
        }
        None => Stufe::Veröffentlichung,
    };
    Ok((anteile[0], anteile[1], anteile[2], vorab))
}

/// Der Vorab-Anteil, mit Semver-Regel: eine Veröffentlichung ist
/// *größer* als jede Vorab-Ausgabe desselben Kerns; zwei
/// Veröffentlichungen sind gleich.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stufe {
    Veröffentlichung,
    Vorab(Vec<String>),
}

impl Ord for Stufe {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Stufe::Veröffentlichung, Stufe::Veröffentlichung) => Ordering::Equal,
            (Stufe::Veröffentlichung, Stufe::Vorab(_)) => Ordering::Greater,
            (Stufe::Vorab(_), Stufe::Veröffentlichung) => Ordering::Less,
            (Stufe::Vorab(x), Stufe::Vorab(y)) => {
                // Von links nach rechts: numerische Kennungen werden
                // numerisch verglichen, sonst als Zeichenkette; eine
                // kürzere Folge gewinnt, wenn alle Anteile gleich sind.
                for (a, b) in x.iter().zip(y.iter()) {
                    let o = match (a.parse::<u64>(), b.parse::<u64>()) {
                        (Ok(x), Ok(y)) => x.cmp(&y),
                        (Ok(_), Err(_)) => Ordering::Less,
                        (Err(_), Ok(_)) => Ordering::Greater,
                        (Err(_), Err(_)) => a.cmp(b),
                    };
                    if o != Ordering::Equal {
                        return o;
                    }
                }
                x.len().cmp(&y.len())
            }
        }
    }
}

impl PartialOrd for Stufe {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Die Landkarte als Text (Anzeige, nicht Vertrag).
pub fn karte(kanten: &[Kante]) -> String {
    let mut text = String::new();
    for k in kanten {
        text.push_str(&format!(
            "{} --[{} {}]--> {}\n",
            kurz(&k.von),
            k.patch,
            k.archiv,
            kurz(&k.nach)
        ));
    }
    text
}
