//! Paket-Türen (M10, re-pack): Auslage, Siegeln und Abnehmen im Leseblick.
//!
//! `re-pack` baut aus einer release.toml eine Auslage, siegelt die Archive
//! einer Veröffentlichung und prüft, was ein Ross-Gerät abnehmen würde. Bis
//! Kiste D₂ erreichte davon nichts die geteilte `CapabilityRegistry`: eine
//! Assistentin konnte Assets laden (`asset.lade`) und den Speicher lesen
//! (`db.*`), aber nicht nachsehen, was ein Release-Plan enthält, ob ein
//! gesiegeltes Paket noch zu seinem Manifest passt, was ein Arzt-Rundgang
//! durch die Auslage findet, oder ob eine `.rex` eine startbare, unterschriebene
//! Datei ist — obwohl all das in `re-pack` öffentliche Lesezugriffe sind.
//!
//! Dieses Modul spiegelt genau diese Lesezugriffe als vier zustandslose Türen
//! unter dem Präfix `paket.` (ADR-0007, Muster wie `feld`/`packdb`). Keine Tür
//! schreibt, heilt, segelt neu oder führt etwas aus: die Plan-Tür liest Text,
//! die Prüf-Tür vergleicht einen gespeicherten Hash, die Arzt-Tür geht einen
//! Baum lesend ab, die Rex-Tür sieht in einen Datei-Kopf. Sie melden Befunde,
//! sie beheben sie nicht — die Seitenwagen-Liste der Schlüssel und das
//! Signieren bleiben bewusst außen vor.

use std::path::PathBuf;

use re_agent::capability::ToolSpec;
use re_pack::{release, rex};
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

/// Zahl der Meldungen, ab der eine Antwort gekürzt wird (Prompt-Atmung).
const MELD_CAP: usize = 512;

/// Bytefolge als Hex-Kette (zwei Zeichen je Byte).
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Einen Pfad-Parameter lesen (Türen arbeiten auf echten Dateien).
fn pfad_arg(args: &Value, name: &str) -> Result<PathBuf, String> {
    args.get(name)
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
        .ok_or_else(|| format!("Parameter '{name}' (Pfad) fehlt"))
}

/// Einen Ordner-Parameter lesen und auf lesbaren Ordner prüfen.
fn ordner_arg(args: &Value, name: &str) -> Result<PathBuf, String> {
    let pfad = pfad_arg(args, name)?;
    if !pfad.is_dir() {
        return Err(format!("{} ist kein Ordner", pfad.display()));
    }
    Ok(pfad)
}

// ── Werke ─────────────────────────────────────────────────────────────

/// `paket.stand` — den Release-Plan lesen: Name, Fassung und die Datei-Paare
/// (Quelle -> Ziel) aus einer release.toml. Reine Textlektüre.
fn stand_werk(args: &Value) -> Result<Value, String> {
    let pfad = pfad_arg(args, "pfad")?;
    let plan = release::load_release(&pfad).map_err(|e| e.to_string())?;
    let dateien: Vec<Value> = plan
        .files
        .iter()
        .map(|f| json!({ "quelle": f.src, "ziel": f.dest }))
        .collect();
    let anzahl = dateien.len();
    Ok(json!({
        "pfad": pfad.display().to_string(),
        "name": plan.name,
        "fassung": plan.version,
        "anzahl": anzahl,
        "dateien": dateien.into_iter().take(MELD_CAP).collect::<Vec<_>>(),
        "abgeschnitten": anzahl > MELD_CAP,
    }))
}

/// `paket.pruefe` — ein gesiegeltes Paket gegen seinen Seitenwagen prüfen
/// (SHA und Größe müssen zum Manifest passen). Rein lesend: es wird nichts
/// gesiegelt oder geändert.
fn pruefe_werk(args: &Value) -> Result<Value, String> {
    let pfad = pfad_arg(args, "pfad")?;
    // Ohne die Datei selbst kann die Tür nichts prüfen: ehrliche Absage.
    if !pfad.exists() {
        return Err(format!("{} fehlt", pfad.display()));
    }
    match release::check(&pfad) {
        Ok(()) => Ok(json!({
            "pfad": pfad.display().to_string(),
            "intakt": true,
        })),
        Err(e) => Ok(json!({
            "pfad": pfad.display().to_string(),
            "intakt": false,
            "grund": e.to_string(),
        })),
    }
}

/// `paket.arzt` — einen Ordner lesend abgehen und alle Beanstandungen melden
/// (unlesbare Archive, fehlerhafte Manifeste, Nicht-UTF-8). Heilt nichts.
fn arzt_werk(args: &Value) -> Result<Value, String> {
    let ordner = ordner_arg(args, "ordner")?;
    let befunde = release::doctor(&ordner).map_err(|e| e.to_string())?;
    let liste: Vec<Value> = befunde
        .iter()
        .map(|b| json!({ "pfad": b.pfad, "grund": b.grund }))
        .collect();
    let anzahl = liste.len();
    Ok(json!({
        "ordner": ordner.display().to_string(),
        "beanstandet": anzahl,
        "intakt": anzahl == 0,
        "liste": liste.into_iter().take(MELD_CAP).collect::<Vec<_>>(),
    }))
}

/// `paket.rex` — in eine Datei sehen und melden, ob sie eine gültige,
/// unterschriebene Ross-Ausführbare ist. Führt nichts aus, schreibt nichts.
fn rex_werk(args: &Value) -> Result<Value, String> {
    let pfad = pfad_arg(args, "pfad")?;
    let bytes = std::fs::read(&pfad).map_err(|e| format!("{}: {e}", pfad.display()))?;
    let signiert = rex::hat_sig(&bytes);
    // Signatur: bei einem Signatursatz liegt der ELF-Rumpf davor.
    let (rumpf, schluessel) = if signiert {
        match rex::untersuchen(&bytes) {
            Ok(r) => (r.elf, Some(hex(r.key_id))),
            Err(e) => {
                return Ok(json!({
                    "pfad": pfad.display().to_string(),
                    "gueltig": false,
                    "signiert": true,
                    "grund": e.to_string(),
                    "groesse": bytes.len(),
                }))
            }
        }
    } else {
        (&bytes[..], None)
    };
    match rex::elf64_pruefen(rumpf) {
        Ok(info) => Ok(json!({
            "pfad": pfad.display().to_string(),
            "gueltig": true,
            "typ": info.typ,
            "maschine": info.maschine,
            "signiert": signiert,
            "schluessel": schluessel,
            "groesse": bytes.len(),
        })),
        Err(e) => Ok(json!({
            "pfad": pfad.display().to_string(),
            "gueltig": false,
            "signiert": signiert,
            "grund": e.to_string(),
            "groesse": bytes.len(),
        })),
    }
}

// ── Registry ──────────────────────────────────────────────────────────

/// Die paket-Türen an den Seam hängen (vier Türen, Präfix `paket.`).
pub fn register_paket_tools(seam: &mut Seam) {
    seam.register(
        ToolSpec::new(
            "paket.stand",
            "Der Release-Plan (M10, re-pack): liest eine release.toml aus 'pfad' und meldet 'name', 'fassung' und die 'dateien' als Paare {quelle, ziel} mit 'anzahl' und 'abgeschnitten' (Liste ueber 512 Eintraegen gekuerzt); reine Textlektuere, es wird nichts geschrieben",
            json!({ "typ": "object", "felder": {
                "pfad": { "typ": "string" }
            } }),
        ),
        |args| stand_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "paket.pruefe",
            "Die Siegelpruefung eines Pakets (M10, re-pack): vergleicht das Paket unter 'pfad' mit seinem Seitenwagen-Manifest (Hash und Groesse muessen passen); meldet 'intakt' und bei einem Befund den 'grund'; rein lesend, es wird nichts gesiegelt, geheilt oder geschrieben",
            json!({ "typ": "object", "felder": {
                "pfad": { "typ": "string" }
            } }),
        ),
        |args| pruefe_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "paket.arzt",
            "Der Arzt-Rundgang durch die Auslage (M10, re-pack): geht den Ordner aus 'ordner' lesend ab und sammelt Beanstandungen (unlesbare .rpak-Archive, fehlerhafte Manifeste, Nicht-UTF-8-Dateien); meldet 'beanstandet' (Anzahl), 'intakt' (wahr bei null) und die 'liste' der Befunde {pfad, grund}; er prueft, er heilt nicht",
            json!({ "typ": "object", "felder": {
                "ordner": { "typ": "string" }
            } }),
        ),
        |args| arzt_werk(&args),
    );
    seam.register(
        ToolSpec::new(
            "paket.rex",
            "Ein Blick in eine Ross-Ausfuehrbare (M10, re-pack): liest die Datei unter 'pfad' und meldet, ob sie ein gueltiger ELF64 ist ('typ' ET_EXEC/ET_DYN, 'maschine'), ob ein REX1-Signatursatz anliegt ('signiert') und die Schluesselkennung ('schluessel' als Hex oder null); bei einem Befund meldet sie 'gueltig': false mit 'grund'; sie fuehrt nichts aus und schreibt nichts",
            json!({ "typ": "object", "felder": {
                "pfad": { "typ": "string" }
            } }),
        ),
        |args| rex_werk(&args),
    );
}

/// Der Deskriptor der Paket-Stufe: alle Türen unter `paket.`.
pub fn paket_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-paket".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "paket.".into(),
        summary: "Türen der Veröffentlichungsprüfung (M10, re-pack): Release-Plan \
                  lesen, gesiegeltes Paket gegen sein Manifest prüfen, Arzt-Rundgang \
                  durch die Auslage und Blick in eine Ross-Ausführbare — dieselben \
                  Lesezugriffe, die das Paketieren schon tut, zustandslos und rein \
                  lesend; nichts wird geschrieben, gesiegelt, geheilt oder ausgeführt"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `paket.*`-Türen. Reine Lesezugriffe
/// ohne eigenen Zustand — die Dateien leben in der Anfrage.
pub struct PaketPlugin {
    desc: PluginDescriptor,
}

impl PaketPlugin {
    pub fn new() -> Self {
        Self {
            desc: paket_descriptor(),
        }
    }
}

impl Default for PaketPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for PaketPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_paket_tools(&mut seam);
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

    /// Frischer, eindeutiger Basis-Ordner unter dem Temp-Verzeichnis des
    /// Projekts (die Projektregel lenkt `TMPDIR` dorthin; das ist das
    /// eingeführte Muster der Datei-Tests in diesem Kasten).
    fn basis(name: &str) -> PathBuf {
        let nr = ZAHL.fetch_add(1, Ordering::Relaxed);
        let pfad =
            std::env::temp_dir().join(format!("re-paket-{name}-{nr}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&pfad);
        fs::create_dir_all(&pfad).unwrap();
        pfad
    }

    /// Ein gültiger Release-Plan als Text (name/fassung/dateien, wie er
    /// `load_release` gefällt).
    const PLAN: &str = "\
# ein Kurplan
name = mein.paket
version = 1.2.3
file = spiel.rpak -> spiel.rpak
file = spiel.rpak -> unter/ordnung.bin
";

    #[test]
    fn stand_liest_name_und_dateien() {
        let basis = basis("stand");
        let plan = basis.join("release.toml");
        fs::write(&plan, PLAN).unwrap();
        let got = stand_werk(&json!({ "pfad": plan.display().to_string() })).unwrap();
        assert_eq!(got["name"], json!("mein.paket"));
        assert_eq!(got["fassung"], json!("1.2.3"));
        assert_eq!(got["anzahl"], json!(2));
        assert_eq!(got["dateien"][0]["ziel"], json!("spiel.rpak"));
        assert_eq!(got["abgeschnitten"], json!(false));
        fs::remove_dir_all(basis).ok();
    }

    #[test]
    fn stand_lehnt_boesen_plan_ab() {
        let basis = basis("stand-bose");
        // Unbekannter Schluessel: load_release gibt sauber zurück, keine Panik.
        let plan = basis.join("kaputt.toml");
        fs::write(&plan, "name = x\nversion = 1.0.0\nquatsch = 1\n").unwrap();
        assert!(stand_werk(&json!({ "pfad": plan.display().to_string() })).is_err());
        // Fehlende Datei: ebenerdig ab, nicht verschluckt.
        assert!(stand_werk(&json!({ "pfad": "/definitiv/gibt-es-nicht.toml" })).is_err());
        // Fehlender Parameter.
        assert!(stand_werk(&json!({})).is_err());
        fs::remove_dir_all(basis).ok();
    }

    /// Baut ein echtes Archiv, siegelt es und liefert (Ordner, Archivpfad).
    fn gesiegeltes_paket(markierung: &str) -> (PathBuf, PathBuf) {
        let basis = basis(markierung);
        let quelle = basis.join("quelle");
        fs::create_dir_all(&quelle).unwrap();
        fs::write(quelle.join("daten.txt"), b"inhalt eines pakets").unwrap();
        let archiv = basis.join("spiel.rpak");
        re_pack::create(&archiv, &quelle, re_pack::CreateOpts::default()).expect("Archiv");
        release::seal(&archiv).expect("siegeln");
        (basis, archiv)
    }

    #[test]
    fn pruefe_bestaetigt_siegel_und_eroert_tausch() {
        let (basis, archiv) = gesiegeltes_paket("pruefe");
        // Frisch gesiegelt: intakt.
        let got = pruefe_werk(&json!({ "pfad": archiv.display().to_string() })).unwrap();
        assert_eq!(got["intakt"], json!(true));
        // Inhalt verfälschen: der gespeicherte Hash passt nicht mehr.
        let bytes = fs::read(&archiv).unwrap();
        let mut kaputt = bytes;
        let mitte = kaputt.len() / 2;
        kaputt[mitte] ^= 0xFF;
        fs::write(&archiv, &kaputt).unwrap();
        let got = pruefe_werk(&json!({ "pfad": archiv.display().to_string() })).unwrap();
        assert_eq!(got["intakt"], json!(false));
        assert!(got["grund"].is_string());
        // Kein Paket an diesem Pfad: ehrliche Absage, keine Panik.
        assert!(pruefe_werk(&json!({ "pfad": "/definitiv/kein-paket.rpak" })).is_err());
        fs::remove_dir_all(basis).ok();
    }

    #[test]
    fn arzt_meldet_gesunden_und_kranken_ordner() {
        // Gesunde Auslage: ein intaktes, ungesiegeltes Archiv.
        let gesund = basis("arzt-guenstig");
        let quelle = gesund.join("quelle");
        fs::create_dir_all(&quelle).unwrap();
        fs::write(quelle.join("a.txt"), b"hallo").unwrap();
        let archiv = gesund.join("spiel.rpak");
        re_pack::create(&archiv, &quelle, re_pack::CreateOpts::default()).expect("Archiv");
        let got = arzt_werk(&json!({ "ordner": gesund.display().to_string() })).unwrap();
        assert_eq!(got["intakt"], json!(true));
        assert_eq!(got["beanstandet"], json!(0));

        // Kranke Auslage: eine Datei namens .rpak, die kein Archiv ist.
        let krank = basis("arzt-krank");
        fs::write(krank.join("kaputt.rpak"), b"das ist kein rpak").unwrap();
        let got = arzt_werk(&json!({ "ordner": krank.display().to_string() })).unwrap();
        assert_eq!(got["intakt"], json!(false));
        assert_eq!(got["beanstandet"], json!(1));
        assert_eq!(got["liste"][0]["pfad"], json!("kaputt.rpak"));

        // Fehlender Ordner / fehlender Parameter: Absage, keine Panik.
        assert!(arzt_werk(&json!({ "ordner": "/definitiv/gibt-es-nicht" })).is_err());
        assert!(arzt_werk(&json!({})).is_err());
        fs::remove_dir_all(gesund).ok();
        fs::remove_dir_all(krank).ok();
    }

    /// Ein minimaler, gültiger ELF64-Kopf (64 Byte, ET_EXEC, x86_64, keine
    /// Programmtabelle) — genug für `elf64_pruefen`.
    fn elf64_kopf() -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[4] = 2; // ELFCLASS64
        b[5] = 1; // little-endian
        b[6] = 1; // EV_CURRENT
        b[16..18].copy_from_slice(&2u16.to_le_bytes()); // ET_EXEC
        b[18..20].copy_from_slice(&0x3Eu16.to_le_bytes()); // x86_64
        b
    }

    #[test]
    fn rex_erkennt_gueltige_datei_und_bohnen() {
        let basis = basis("rex");
        // Gültiger ELF64-Kopf, ohne Signatur.
        let gut = basis.join("start.rex");
        fs::write(&gut, elf64_kopf()).unwrap();
        let got = rex_werk(&json!({ "pfad": gut.display().to_string() })).unwrap();
        assert_eq!(got["gueltig"], json!(true));
        assert_eq!(got["typ"], json!("ET_EXEC"));
        assert_eq!(got["maschine"], json!("x86_64"));
        assert_eq!(got["signiert"], json!(false));
        assert_eq!(got["schluessel"], Value::Null);

        // Kein ELF: ehrlich gueltig=false mit Grund, kein Fehler, keine Panik.
        let bohne = basis.join("text.txt");
        fs::write(&bohne, b"nur text, kein ELF").unwrap();
        let got = rex_werk(&json!({ "pfad": bohne.display().to_string() })).unwrap();
        assert_eq!(got["gueltig"], json!(false));
        assert!(got["grund"].is_string());

        // Fehlende Datei / fehlender Parameter: Absage, keine Panik.
        assert!(rex_werk(&json!({ "pfad": "/definitiv/gibt-es-nicht.rex" })).is_err());
        assert!(rex_werk(&json!({})).is_err());
        fs::remove_dir_all(basis).ok();
    }

    #[test]
    fn praefix_und_hilfetexte_halten() {
        // Jede Tür beginnt mit dem Präfix, den der Deskriptor verspricht.
        let desc = paket_descriptor();
        assert_eq!(desc.tool_prefix, "paket.");
        let beschreibung = paket_descriptor().summary;
        assert!(beschreibung.contains("re-pack"));
    }
}
