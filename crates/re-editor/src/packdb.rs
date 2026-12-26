//! Asset-DB-Türen (M10, re-pack): der Paket-Speicher als geteilte Lese-
//! Oberfläche.
//!
//! `re-pack` legt Assets in content-adressierten Archiven ab (`Archive`,
//! überlagert zu einem `Mount`) und prüft ihre Integrität. Bislang erreichte
//! davon nur `asset.lade` und `import.*` die geteilte `CapabilityRegistry` —
//! Auflisten, Suchen, Einzel-Fingerabdruck und Integritätsprüfung waren für
//! Assistentin und Entwickler nicht erreichbar, obwohl die Funktionen in
//! `re-pack` öffentlich sind.
//!
//! Dieses Modul spiegelt genau diese Lesezugriffe als vier zustandslose Türen
//! unter dem Präfix `db.` (ADR-0007, Muster wie `feld`/`belag`/`glanz`): jede
//! Tür bekommt die Archivpfade als Argument, öffnet sie flüchtig und meldet
//! das Ergebnis. Geschrieben wird nichts — Auspacken, Erzeugen und Signieren
//! bleiben bewusst außen vor; die Integritätstür liest nur (sie verifiziert,
//! sie heilt nicht).

use std::path::PathBuf;

use re_agent::capability::ToolSpec;
use re_pack::{Archive, Mount};
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

/// Zahl der Listeneinträge, ab der die Antwort gekürzt wird (Prompt-Atmung).
const LIST_CAP: usize = 512;

/// Vollständiger SHA-256 als Hex-Kette (64 Zeichen).
fn hex64(sha: &[u8; 32]) -> String {
    sha.iter().map(|b| format!("{b:02x}")).collect()
}

/// Archivpfade aus der Anfrage lesen: entweder `'archiven'` (Liste von
/// Pfaden, Überlagerung) oder `'archiv'` (ein einzelner Pfad).
fn pfad_liste(args: &Value) -> Result<Vec<PathBuf>, String> {
    if let Some(arr) = args.get("archiven").and_then(|v| v.as_array()) {
        let pfade: Vec<PathBuf> = arr
            .iter()
            .filter_map(|v| v.as_str())
            .map(PathBuf::from)
            .collect();
        if pfade.is_empty() {
            return Err("Parameter 'archiven' enthaelt keine Pfade".into());
        }
        return Ok(pfade);
    }
    if let Some(einzel) = args.get("archiv").and_then(|v| v.as_str()) {
        return Ok(vec![PathBuf::from(einzel)]);
    }
    Err("Parameter 'archiv' (Pfad) oder 'archiven' (Liste von Pfaden) fehlt".into())
}

/// Pfade als lesbare Zeichenketten (für die Rückgabe).
fn pfad_texte(pfade: &[PathBuf]) -> Vec<String> {
    pfade.iter().map(|p| p.display().to_string()).collect()
}

// ── Werke ─────────────────────────────────────────────────────────────

/// `db.liste` — alle Pfade in den überlagerten Archiven (oberstes gewinnt).
fn liste_werk(args: &Value) -> Result<Value, String> {
    let pfade = pfad_liste(args)?;
    let mount = Mount::open(&pfade).map_err(|e| e.to_string())?;
    let alle = mount.list();
    let anzahl = alle.len();
    let gekuerzt: Vec<String> = alle.into_iter().take(LIST_CAP).collect();
    Ok(json!({
        "archiven": pfad_texte(&pfade),
        "anzahl": anzahl,
        "pfade": gekuerzt,
        "abgeschnitten": anzahl > LIST_CAP,
    }))
}

/// `db.suche` — Pfade, die einen Suchtext (case-insensitiv) enthalten.
fn suche_werk(args: &Value) -> Result<Value, String> {
    let pfade = pfad_liste(args)?;
    let teil = args
        .get("teil")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'teil' (Suchtext) fehlt")?;
    let klein = teil.to_lowercase();
    let mount = Mount::open(&pfade).map_err(|e| e.to_string())?;
    let alle = mount.list();
    let treffer: Vec<String> = alle
        .iter()
        .filter(|p| p.to_lowercase().contains(&klein))
        .cloned()
        .collect();
    let anzahl = treffer.len();
    Ok(json!({
        "teil": teil,
        "gesamt": alle.len(),
        "anzahl": anzahl,
        "treffer": treffer.into_iter().take(LIST_CAP).collect::<Vec<_>>(),
        "abgeschnitten": anzahl > LIST_CAP,
    }))
}

/// `db.eintrag` — Fingerabdruck und Größe eines einzelnen Pfads.
fn eintrag_werk(args: &Value) -> Result<Value, String> {
    let pfade = pfad_liste(args)?;
    let schluessel = args
        .get("pfad")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'pfad' (Eintrag im Archiv) fehlt")?;
    let mount = Mount::open(&pfade).map_err(|e| e.to_string())?;
    Ok(json!({
        "pfad": schluessel,
        "vorhanden": mount.contains(schluessel),
        "sha256": mount.entry_sha(schluessel).map(|s| hex64(&s)),
        "groesse": mount.size(schluessel),
    }))
}

/// `db.pruefe` — Integrität der Archive: liest jeden Eintrag und meldet die,
/// deren Inhalt nicht zum gespeicherten Hash passt. Rein lesend.
fn pruefe_werk(args: &Value) -> Result<Value, String> {
    let pfade = pfad_liste(args)?;
    let gesamt = Mount::open(&pfade)
        .map(|m| m.list().len())
        .map_err(|e| e.to_string())?;
    let mut defekt = Vec::new();
    for p in &pfade {
        let mut archiv = Archive::open(p).map_err(|e| format!("{}: {e}", p.display()))?;
        for kaputt in archiv.verify().map_err(|e| e.to_string())? {
            defekt.push(format!("{}: {kaputt}", p.display()));
        }
    }
    let anzahl = defekt.len();
    Ok(json!({
        "archiven": pfad_texte(&pfade),
        "eintraege": gesamt,
        "fehlerhaft": anzahl,
        "intakt": anzahl == 0,
        "liste": defekt.into_iter().take(LIST_CAP).collect::<Vec<_>>(),
    }))
}

// ── Registry ──────────────────────────────────────────────────────────

/// Die db-Türen an den Seam hängen (vier Türen, Präfix `db.`).
pub fn register_packdb_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "db.liste",
            "Der Inhalt des Asset-Speichers (M10, re-pack): alle Pfade in den Archiv(en) aus 'archiv' (ein Pfad) oder 'archiven' (Liste, Ueberlagerung — oberstes Archiv gewinnt); meldet 'anzahl', die sortierten 'pfade' und 'abgeschnitten' (Liste ueber 512 Eintraegen gekuerzt); reine Lektuere, es wird nichts geschrieben",
            json!({ "typ": "object", "felder": {
                "archiv": { "typ": "string" },
                "archiven": { "typ": "array" }
            } }),
        ),
        |args| liste_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "db.suche",
            "Suche im Asset-Speicher (M10, re-pack): wie 'db.liste', aber nur die Pfade, die 'teil' (Groess-/Kleinschreibung gleichgueltig) enthalten; meldet 'teil', 'gesamt' (alle Eintraege), 'anzahl' der Treffer, die 'treffer' und 'abgeschnitten'",
            json!({ "typ": "object", "felder": {
                "archiv": { "typ": "string" },
                "archiven": { "typ": "array" },
                "teil": { "typ": "string" }
            } }),
        ),
        |args| suche_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "db.eintrag",
            "Ein Eintrag des Asset-Speichers (M10, re-pack): fuer 'pfad' innerhalb der Archiv(e) meldet die Tuer 'vorhanden', den 'sha256'-Inhaltsfingerabdruck (64 Hex-Zeichen oder null) und die 'groesse' in Bytes; sie liest nur den Seek-Table, nie den Inhalt",
            json!({ "typ": "object", "felder": {
                "archiv": { "typ": "string" },
                "archiven": { "typ": "array" },
                "pfad": { "typ": "string" }
            } }),
        ),
        |args| eintrag_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "db.pruefe",
            "Die Integritaetspruefung des Asset-Speichers (M10, re-pack): liest in jedem Archiv ('archiv' oder 'archiven') jeden Eintrag und vergleicht ihn mit dem gespeicherten Hash; meldet 'eintraege', 'fehlerhaft', 'intakt' (wahr, wenn keiner passt) und die 'liste' der Beanstandungen; rein lesend — sie prueft, sie heilt nicht",
            json!({ "typ": "object", "felder": {
                "archiv": { "typ": "string" },
                "archiven": { "typ": "array" }
            } }),
        ),
        |args| pruefe_werk(&args),
    );
}

/// Der Deskriptor der Asset-DB-Stufe: alle Türen unter `db.`.
pub fn packdb_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-packdb".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "db.".into(),
        summary: "Türen des Asset-Speichers (M10, re-pack): Auflisten, Suchen, \
                  Einzel-Fingerabdruck und Integritätsprüfung der \
                  content-adressierten Archive über dieselbe Leseoberfläche, \
                  die das Laden und Importieren schon anzapfen — zustandslos, \
                  rein lesend, nichts wird geschrieben oder ausgepackt"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `db.*`-Türen. Reine Lesezugriffe
/// ohne eigenen Zustand — die Archive leben in der Anfrage.
pub struct PackDbPlugin {
    desc: PluginDescriptor,
}

impl PackDbPlugin {
    pub fn new() -> Self {
        Self {
            desc: packdb_descriptor(),
        }
    }
}

impl Default for PackDbPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for PackDbPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_packdb_tools(&mut seam);
        Ok(())
    }
}

// ── Beweise ───────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static ZAHL: AtomicU64 = AtomicU64::new(0);

    /// Baut ein kleines Archiv mit zwei Dateien in einem eigenen
    /// Temp-Ordner und liefert den Archivpfad zurück.
    fn testarchiv() -> PathBuf {
        let nr = ZAHL.fetch_add(1, Ordering::Relaxed);
        let basis =
            std::env::temp_dir().join(format!("re-packdb-test-{nr}-{}", std::process::id()));
        let quelle = basis.join("quelle");
        fs::create_dir_all(quelle.join("texturen")).unwrap();
        fs::write(quelle.join("texturen/stein.txt"), b"fels").unwrap();
        fs::write(quelle.join("lesetext.txt"), b"hallo welt").unwrap();
        let archiv = basis.join("paket.rax");
        re_pack::create(&archiv, &quelle, re_pack::CreateOpts::default()).expect("Archiv erzeugen");
        archiv
    }

    fn aufraumen(pfad: &PathBuf) {
        if let Some(vater) = pfad.parent() {
            let _ = fs::remove_dir_all(vater);
        }
    }

    #[test]
    fn liste_zaehlt_und_ist_sortiert() {
        let archiv = testarchiv();
        let got = liste_werk(&json!({ "archiv": archiv.display().to_string() })).unwrap();
        assert_eq!(got["anzahl"], json!(2));
        let pfade: Vec<String> = got["pfade"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert!(pfade.windows(2).all(|w| w[0] <= w[1]), "sortiert");
        assert_eq!(got["abgeschnitten"], json!(false));
        aufraumen(&archiv);
    }

    #[test]
    fn suche_filtert_treffer() {
        let archiv = testarchiv();
        let a = archiv.display().to_string();
        let got = suche_werk(&json!({ "archiv": a.clone(), "teil": "TEXTUREN" })).unwrap();
        assert_eq!(got["gesamt"], json!(2));
        assert_eq!(got["anzahl"], json!(1));
        assert_eq!(got["treffer"][0], json!("texturen/stein.txt"));
        // Kein Treffer ist eine ehrliche Null, kein Fehler.
        let keins = suche_werk(&json!({ "archiv": a, "teil": "gips" })).unwrap();
        assert_eq!(keins["anzahl"], json!(0));
        aufraumen(&archiv);
    }

    #[test]
    fn eintrag_fingerabdruck_und_fehlen() {
        let archiv = testarchiv();
        let a = archiv.display().to_string();
        let got = eintrag_werk(&json!({ "archiv": a.clone(), "pfad": "lesetext.txt" })).unwrap();
        assert_eq!(got["vorhanden"], json!(true));
        assert_eq!(got["groesse"], json!(10));
        let sha = got["sha256"].as_str().unwrap();
        assert_eq!(sha.len(), 64);
        // Derselbe Inhalt hat denselben Fingerabdruck (Determinismus).
        let nochmal = eintrag_werk(&json!({ "archiv": a, "pfad": "lesetext.txt" })).unwrap();
        assert_eq!(nochmal["sha256"], json!(sha));
        // Fehlender Pfad: vorhanden=false, null-Werte, kein Fehler.
        let fehlt = eintrag_werk(&json!({ "archiv": a, "pfad": "nirgends" })).unwrap();
        assert_eq!(fehlt["vorhanden"], json!(false));
        assert_eq!(fehlt["sha256"], Value::Null);
        assert_eq!(fehlt["groesse"], Value::Null);
        aufraumen(&archiv);
    }

    #[test]
    fn pruefe_bestaetigt_intaktheit() {
        let archiv = testarchiv();
        let got = pruefe_werk(&json!({ "archiv": archiv.display().to_string() })).unwrap();
        assert_eq!(got["eintraege"], json!(2));
        assert_eq!(got["fehlerhaft"], json!(0));
        assert_eq!(got["intakt"], json!(true));
        aufraumen(&archiv);
    }

    #[test]
    fn pruefe_eroert_beschaeigung() {
        // Unkomprimiert angelegt, damit der Klartext wörtlich in der Datei
        // steht und ein gezielt verfälschtes Byte den Inhalts-Hash bricht.
        let nr = ZAHL.fetch_add(1, Ordering::Relaxed);
        let basis =
            std::env::temp_dir().join(format!("re-packdb-corrupt-{nr}-{}", std::process::id()));
        let quelle = basis.join("quelle");
        fs::create_dir_all(quelle.join("texturen")).unwrap();
        fs::write(quelle.join("texturen/stein.txt"), b"fels").unwrap();
        fs::write(quelle.join("lesetext.txt"), b"hallo welt").unwrap();
        let archiv = basis.join("paket.rax");
        re_pack::create(
            &archiv,
            &quelle,
            re_pack::CreateOpts {
                method: re_pack::Method::Stored,
                block_size: 1 << 20,
            },
        )
        .expect("Archiv erzeugen");

        let mut bytes = fs::read(&archiv).unwrap();
        let pos = bytes
            .windows(b"hallo welt".len())
            .position(|w| w == b"hallo welt")
            .expect("Klartext im unkomprimierten Archiv gefunden");
        bytes[pos] ^= 0xFF; // 'h' -> anderes Byte: gelesener Inhalt passt nicht mehr
        fs::write(&archiv, &bytes).unwrap();

        let got = pruefe_werk(&json!({ "archiv": archiv.display().to_string() })).unwrap();
        assert_eq!(got["eintraege"], json!(2));
        assert_eq!(got["fehlerhaft"], json!(1));
        assert_eq!(got["intakt"], json!(false));
        aufraumen(&archiv);
    }

    #[test]
    fn fehlende_und_boese_argumente_paniken_nicht() {
        // Kein Parameter, leere Liste, unbekannter Pfad, Nicht-Zahl — überall
        // saubere Absage, nie eine Panik (Fuzz-Türen laufen über diese Werke).
        assert!(liste_werk(&json!({})).is_err());
        assert!(liste_werk(&json!({ "archiven": [] })).is_err());
        // 'teil' fehlt.
        assert!(suche_werk(&json!({ "archiv": "x.rax" })).is_err());
        // 'pfad' fehlt.
        assert!(eintrag_werk(&json!({ "archiv": "x.rax" })).is_err());
        // Nicht existierendes Archiv: Fehler der Bücherei, sauber durchgereicht.
        assert!(liste_werk(&json!({ "archiv": "/definitiv/gibt-es-nicht.rax" })).is_err());
    }
}
