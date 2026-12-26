//! Wiki-Nacharbeit — API-Browser im Editor (docs/roadmap.md, Wiki):
//! der rustdoc-JSON-Auswurf speist dieselbe Registry-Idee wie die
//! Agenten-Capabilities.
//!
//! Die erste rustdoc-Ebene des Wiki ist ausgelagert (GitHub Pages,
//! `docs.yml`); diese Box holt die API ins Haus: der Docs-Workflow
//! backt nachts den `--output-format json`-Auswurf als Artefakt, und
//! vier Türen an der Naht `api.` machen ihn im Editor (und damit für
//! die Agentin) durchsuchbar — ein Katalog aus [`ApiEintrag`]e, in
//! `BTreeMap`s sortiert, also bitgleich, wenn dieselben Dateien in
//! dieselbe frische Welt geladen werden (Paritäts-Doktrin: gleiche
//! Gaben ⇒ gleiche Meldung; Tor).
//!
//! * `api.laden` — eine JSON-Datei vom Blech in den Katalog heben;
//!   dieselbe Kiste nochmal geladen ersetzt ihre alten Einträge.
//! * `api.suche` — Suche über Namen (Groß-/Kleinschreibung egal),
//!   filterbar nach Art und Kiste, kanonisch sortiert, mit Kappe;
//!   leerer oder fehlender Text zeigt alles.
//! * `api.blatt` — der Volltext eines Eintrags: Doku, Pfad, Quelle,
//!   Elternstück und die Kinder (sortiert).
//! * `api.leeren` — den Katalog von Grund auf leeren.
//!
//! Der Lader ist absichtlich tolerant gegen Schema-Drift: er liest
//! nur den Kern (`index`, `paths`, Quelle, Eltern/Kinder) und
//! verzeiht alte wie neue Feldformen (`kind` als Wort oder Objekt,
//! `begin_line` oder `line`, `crate_metadata`, `crate` oder
//! `paths`-Wurzel als Kistenname); eine Datei ohne `index`-Objekt
//! ist ehrlich kein rustdoc-JSON. Das Schema selbst gehört dem
//! Toolchain-Projekt (nightly-Auswurf) — nachgezogen wird, was der
//! Loader braucht, nichts erfunden.
//!
//! Das `api`-Panel (Plugin-Panel, im ue5-Preset angetabbt) zeigt den
//! Katalog mit der Maus: Pfad-Feld plus `api.laden`, Filterfeld mit
//! Live-Suche über `api.suche`, Trefferliste und Blattfläche über
//! `api.blatt`. Das Panel weiß selbst nichts — es speichert nur
//! Feldertexte und die Auswahl (Kiste, id) und holt alles andere
//! durch dieselben Türen wie die Agentin.

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Obergrenze Treffer je Suche (wie anderswo im Haus die Kappe).
const TREFFER_MAX: u64 = 200;
/// Obergrenze Dateigröße beim Laden (Bytes) — der Auswurf ganzer
///Workspacee wird über einzelne Crate-Dateien gefüttert, nicht über
/// Riesenbrocken.
const DATEI_MAX: u64 = 64 * 1024 * 1024;

/// Ein Katalogeintrag: alles, was der Browser über ein Element weiß.
#[derive(Clone, Debug)]
pub struct ApiEintrag {
    /// Element-Kennung im Auswurf (dezimal, sortiert als Wort).
    pub id: String,
    /// Crate-Name, unter dem die Datei geladen wurde.
    pub kiste: String,
    /// Elementname, leer, wenn der Auswurf keinen nennt.
    pub name: String,
    /// Art als Wort: `struct`, `function`, `module`, `enum`, …
    pub art: String,
    /// Vollständiger Pfad, `::`-verbunden (ohne Kistenvorsatz, wenn
    /// der Auswurf ihn nicht liefert).
    pub pfad: String,
    /// Doku-Absatz (Markdown-Roh), wenn vorhanden.
    pub docs: Option<String>,
    /// Quelldatei (crate-relativ), wenn vorhanden.
    pub quelle: Option<String>,
    /// Zeile in der Quelldatei, wenn vorhanden.
    pub linie: Option<u64>,
    /// Anzeigename des Elternstücks (Modul/Impl), wenn vorhanden.
    pub eltern: Option<String>,
    /// Kinder als `(Anzeigename, id)`, sortiert.
    pub kinder: Vec<(String, String)>,
}

/// Der Katalog hinter den vier Türen.
#[derive(Default)]
pub struct ApiKatalog {
    /// Einträge, kanonisch nach `(kiste, id)` sortiert.
    eintrage: BTreeMap<(String, String), ApiEintrag>,
    /// Je Kiste der zuletzt geladene `format_version` (0 = ohne
    /// Stempel, alte Auswürfe).
    kisten: BTreeMap<String, u32>,
}

/// Die gemeinsam hinter den Türen lebende Sammlung.
pub type SharedKatalog = Arc<Mutex<ApiKatalog>>;

/// Kennung des API-Browser-Plug-ins (Naht `api.`).
pub fn api_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-api".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "api.".into(),
        summary: "Wiki-Nacharbeit — API-Browser im Editor: laedt den \
                  rustdoc-JSON-Auswurf (Nachtbackung des Docs-Workflows) \
                  in einen kanonisch sortierten Katalog und macht ihn \
                  ueber api.laden/api.suche/api.blatt/api.leeren \
                  durchsuchbar — gleiche Dateien, frische Welt, \
                  bitgleiche Meldung"
            .into(),
    }
}

/// Das API-Browser-Plug-in: vier Türen an der Naht `api.`, dahinter
/// der gemeinsame Katalog.
pub struct ApiPlugin {
    desc: PluginDescriptor,
    katalog: SharedKatalog,
}

impl ApiPlugin {
    pub fn new() -> Self {
        Self {
            desc: api_descriptor(),
            katalog: Arc::new(Mutex::new(ApiKatalog::default())),
        }
    }
}

impl Default for ApiPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl EnginePlugin for ApiPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_api_tools(&mut seam, self.katalog.clone());
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "api".into(),
                title: "API-Browser".into(),
                capabilities: vec![
                    "api.laden".into(),
                    "api.suche".into(),
                    "api.blatt".into(),
                    "api.leeren".into(),
                ],
                default_visible: false,
            },
        )
    }
}

// ────────────────────────────── Lader ──────────────────────────────

/// id-Wert als Wort: Zahlen und Wörter sind im Auswurf beide
/// unterwegs (children als Zahlen, index-Schlüssel als Wörter).
fn id_wort(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// `kind` als Wort: neu als Zeichenkette, alt als Ein-Schlüssel-
/// Objekt (z. B. `{"struct": []}`).
fn art_wort(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(m) => m.keys().next().cloned().unwrap_or_default(),
        _ => String::new(),
    }
}

/// Zeilennummer aus der Quelle-Mappe: neu `begin_line`, alt `line`.
fn zeile(quelle: &Value) -> Option<u64> {
    quelle
        .get("begin_line")
        .or_else(|| quelle.get("line"))
        .and_then(Value::as_u64)
}

/// Ein rustdoc-JSON-Dokument in Einträge verwandeln: `(kiste,
/// format_version, Einträge)`. Tolerant gegen Schema-Drift (siehe
/// Modul-Kopf); ohne `index`-Objekt ist die Datei ehrlich keine
/// rustdoc-Auswurf.
pub fn lese_auswurf(text: &str) -> Result<(String, u32, Vec<ApiEintrag>), String> {
    let doc: Value = serde_json::from_str(text).map_err(|e| format!("api: kein JSON: {e}"))?;
    let index = doc
        .get("index")
        .and_then(Value::as_object)
        .ok_or("api: kein rustdoc-JSON (es fehlt das index-Objekt)")?;
    let version = doc
        .get("format_version")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let paths = doc.get("paths").cloned().unwrap_or(json!({}));

    // Kistenname: crate_metadata (alt), crate (neu), sonst die
    // paths-Wurzel, zuletzt das Wurzel-Element selbst.
    let root = doc.get("root").map(id_wort).unwrap_or_default();
    let wurzel_pfad = paths
        .get(&root)
        .and_then(|p| p.get("crate_name"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let mut kiste = String::new();
    if let Some(liste) = doc.get("crate_metadata").and_then(Value::as_array) {
        for e in liste {
            if e.get("root_id").map(id_wort) == Some(root.clone()) {
                if let Some(n) = e.get("name").and_then(Value::as_str) {
                    kiste = n.replace('-', "_");
                }
            }
        }
    }
    if kiste.is_empty() {
        if let Some(c) = doc.get("crate").and_then(Value::as_object) {
            if let Some(n) = c.get("name").and_then(Value::as_str) {
                kiste = n.replace('-', "_");
            }
        }
    }
    if kiste.is_empty() {
        kiste = wurzel_pfad.unwrap_or_else(|| {
            index
                .get(&root)
                .and_then(|i| i.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("unbekannt")
                .to_string()
        });
    }

    // Erster Durchgang: Anzeigenamen je id für Eltern und Kinder.
    let zeiger = |id: &str| -> String {
        let item = match index.get(id) {
            Some(i) => i,
            None => return format!("#{id}"),
        };
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("<ohnenamen>")
            .to_string();
        let art = art_wort(item.get("kind").unwrap_or(&Value::Null));
        if art.is_empty() {
            name
        } else {
            format!("{name} ({art})")
        }
    };

    let mut eintrage = Vec::with_capacity(index.len());
    for (id, item) in index {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let art = art_wort(item.get("kind").unwrap_or(&Value::Null));
        let pfad = paths
            .get(id)
            .and_then(|p| p.get("path"))
            .and_then(Value::as_array)
            .map(|t| {
                t.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("::")
            })
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| name.clone());
        let quelle_mappe = item.get("source");
        let quelle = quelle_mappe
            .and_then(|q| q.get("filename"))
            .and_then(Value::as_str)
            .map(str::to_string);
        let linie = quelle_mappe.and_then(zeile);
        let eltern = item
            .get("parent")
            .map(id_wort)
            .filter(|p| !p.is_empty())
            .map(|p| zeiger(&p));
        let mut kinder: Vec<(String, String)> = item
            .get("children")
            .and_then(Value::as_array)
            .map(|k| {
                k.iter()
                    .map(id_wort)
                    .filter(|c| !c.is_empty())
                    .map(|c| (zeiger(&c), c))
                    .collect()
            })
            .unwrap_or_default();
        kinder.sort();
        eintrage.push(ApiEintrag {
            id: id.clone(),
            kiste: kiste.clone(),
            name,
            art,
            pfad,
            docs: item.get("docs").and_then(Value::as_str).map(str::to_string),
            quelle,
            linie,
            eltern,
            kinder,
        });
    }
    Ok((kiste, version, eintrage))
}

// ────────────────────────────── Türen ──────────────────────────────

fn text_aus(args: &Value, feld: &str) -> Result<String, String> {
    args.get(feld)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("api: Parameter '{feld}' fehlt (leere Zeichenkette hilft nicht)"))
}

fn register_api_tools(seam: &mut Seam, katalog: SharedKatalog) {
    // ── api.laden — eine rustdoc-JSON-Datei in den Katalog ─────────
    let laden_katalog = katalog.clone();
    seam.register(
        ToolSpec::new(
            "api.laden",
            "Hebt einen rustdoc-JSON-Auswurf (`cargo rustdoc -- -Z unstable-options \
             --output-format json`, im Haus die Nachtbackung des Docs-Workflows) aus \
             einer Datei in den API-Katalog. Parameter: 'pfad' (Datei, bis 64 MiB). \
             Dieselbe Kiste nochmal geladen ersetzt ihre alten Einträge; verschiedene \
             Kisten sammeln sich. Meldet kiste, version (format_version, 0 = ohne \
             Stempel), eintraege der Datei, geladene_kisten und eintraege_total im \
             Katalog sowie 'ersetzt' (true, wenn die Kiste schon drin stand). Ohne \
             index-Objekt ist die Datei ehrlich kein rustdoc-JSON",
            json!({ "typ": "object", "felder": {
                "pfad": { "typ": "string" }
            } }),
        ),
        move |args| {
            let pfad = text_aus(&args, "pfad")?;
            let meta = std::fs::metadata(&pfad).map_err(|e| format!("api: lesen: {e}"))?;
            if meta.len() > DATEI_MAX {
                return Err(format!(
                    "api: Datei uebersteigt die Kappe von {DATEI_MAX} Bytes"
                ));
            }
            let text = std::fs::read_to_string(&pfad).map_err(|e| format!("api: lesen: {e}"))?;
            let (kiste, version, eintrage) = lese_auswurf(&text)?;
            let anzahl = eintrage.len();
            let mut k = laden_katalog.lock().expect("katalog-schloss");
            let ersetzt = k.kisten.contains_key(&kiste);
            if ersetzt {
                k.eintrage.retain(|(k2, _), _| k2 != &kiste);
            }
            for e in eintrage {
                k.eintrage.insert((kiste.clone(), e.id.clone()), e);
            }
            k.kisten.insert(kiste.clone(), version);
            Ok(json!({
                "kiste": kiste,
                "version": version,
                "eintraege": anzahl,
                "ersetzt": ersetzt,
                "geladene_kisten": k.kisten.len(),
                "eintraege_total": k.eintrage.len(),
            }))
        },
    );

    // ── api.suche — der Name, quer durch alle geladenen Kisten ─────
    let suche_katalog = katalog.clone();
    seam.register(
        ToolSpec::new(
            "api.suche",
            "Sucht im API-Katalog (aus api.laden) nach Elementen: 'text' wird als \
             Teilzeichenkette GroSS-/kleingeschrieben im Namen gesucht; leerer oder \
             fehlender Text zeigt alles. Optional filtert 'art' exakt (z. B. struct, \
             function, enum, module, trait) und 'kiste' exakt nach Crate-Name. \
             'grenze' (1..=200, Vorgabe 40) kappt die \
             Liste. Meldet treffer (alle), gezeigt und die liste kanonisch nach \
             (kiste, id) sortiert — je Feld id, kiste, name, art, pfad, quelle, \
             linie; dieselben Gaben melden bitgleich",
            json!({ "typ": "object", "felder": {
                "text": { "typ": "string" },
                "art": { "typ": "string" },
                "kiste": { "typ": "string" },
                "grenze": { "typ": "number" }
            } }),
        ),
        move |args| {
            let text = match args.get("text") {
                None => String::new(),
                Some(v) => v
                    .as_str()
                    .ok_or("api: Parameter 'text' keine Zeichenkette")?
                    .to_lowercase(),
            };
            let art = args.get("art").and_then(Value::as_str).map(str::to_string);
            let kiste = args
                .get("kiste")
                .and_then(Value::as_str)
                .map(str::to_string);
            let grenze = match args.get("grenze") {
                None => 40u64,
                Some(v) => {
                    let g = v.as_u64().ok_or("api: Parameter 'grenze' keine Zahl")?;
                    if g == 0 || g > TREFFER_MAX {
                        return Err(format!("api: grenze ausserhalb 1..={TREFFER_MAX}"));
                    }
                    g
                }
            };
            let suche_k = suche_katalog.lock().expect("katalog-schloss");
            let mut treffer = 0u64;
            let mut liste = Vec::new();
            for ((_, _), e) in &suche_k.eintrage {
                if !e.name.to_lowercase().contains(&text) {
                    continue;
                }
                if let Some(a) = &art {
                    if &e.art != a {
                        continue;
                    }
                }
                if let Some(k2) = &kiste {
                    if &e.kiste != k2 {
                        continue;
                    }
                }
                treffer += 1;
                if (liste.len() as u64) < grenze {
                    liste.push(json!({
                        "id": e.id,
                        "kiste": e.kiste,
                        "name": e.name,
                        "art": e.art,
                        "pfad": e.pfad,
                        "quelle": e.quelle,
                        "linie": e.linie,
                    }));
                }
            }
            Ok(json!({
                "treffer": treffer,
                "gezeigt": liste.len(),
                "liste": liste,
            }))
        },
    );

    // ── api.blatt — der Volltext eines Eintrags ─────────────────────
    let blatt_katalog = katalog.clone();
    seam.register(
        ToolSpec::new(
            "api.blatt",
            "Zeigt das volle Blatt eines Katalogeintrags: 'id' (aus api.suche) und \
             optional 'kiste', wenn dasselbe Element in mehreren Kisten steht (dann \
             gewinnt die erste in kanonischer Ordnung). Meldet id, kiste, name, art, \
             pfad, docs (Rohtext), quelle, linie, eltern und die kinder als \
             sortierte Liste aus (name, id)",
            json!({ "typ": "object", "felder": {
                "id": { "typ": "string" },
                "kiste": { "typ": "string" }
            } }),
        ),
        move |args| {
            let id = text_aus(&args, "id")?;
            let kiste = args
                .get("kiste")
                .and_then(Value::as_str)
                .map(str::to_string);
            let k = blatt_katalog.lock().expect("katalog-schloss");
            let fund = k
                .eintrage
                .iter()
                .find(|((k2, i2), _)| i2 == &id && kiste.as_deref().is_none_or(|x| k2 == x));
            let (_, e) = fund.ok_or_else(|| format!("api: kein Eintrag mit id '{id}'"))?;
            let kinder: Vec<Value> = e
                .kinder
                .iter()
                .map(|(n, i)| json!({ "id": i, "name": n }))
                .collect();
            Ok(json!({
                "id": e.id,
                "kiste": e.kiste,
                "name": e.name,
                "art": e.art,
                "pfad": e.pfad,
                "docs": e.docs,
                "quelle": e.quelle,
                "linie": e.linie,
                "eltern": e.eltern,
                "kinder": kinder,
            }))
        },
    );

    // ── api.leeren — von Grund auf neu ──────────────────────────────
    let leeren_katalog = katalog.clone();
    seam.register(
        ToolSpec::new(
            "api.leeren",
            "Leert den API-Katalog von Grund auf: keine Gaben, meldet geloescht \
             (Anzahl verworfener Eintraege) und geladene_kisten danach",
            json!({ "typ": "object", "felder": {} }),
        ),
        move |_args| {
            let mut k = leeren_katalog.lock().expect("katalog-schloss");
            let geloescht = k.eintrage.len();
            k.eintrage.clear();
            k.kisten.clear();
            Ok(json!({
                "geloescht": geloescht,
                "geladene_kisten": 0,
                "eintraege_total": 0,
            }))
        },
    );
}

// ────────────────────────────── Tore ──────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn welt(name: &str) -> crate::EditorContext {
        let ordner = std::env::temp_dir().join(format!("re-api-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&ordner);
        std::fs::create_dir_all(&ordner).unwrap();
        crate::EditorContext::new_gebootet_mit_workspace(
            glam::Vec3::ZERO,
            crate::settings::EngineBoot::default(),
            None,
            std::sync::Arc::new(crate::workspace::Workspace::new(&ordner)),
        )
    }

    /// Ein handgemachter Auswurf im echten Feldschema: id-Schlüssel
    /// als Wörter, children/parent als Zahlen, `kind` einmal als
    /// Wort und einmal als Objekt, Quelle einmal neu (`begin_line`)
    /// — der Lader muss alle Feldformen verzeihen.
    fn auswurf(kiste: &str) -> String {
        format!(
            r#"{{
  "root": 0,
  "format_version": 42,
  "crate": {{ "name": "{kiste}", "root_id": 0 }},
  "index": {{
    "0": {{ "name": "{kiste}", "kind": "module", "docs": "Wurzelmodul.",
            "source": {{ "filename": "src/lib.rs", "begin_line": 1 }},
            "children": [1, 2, 3] }},
    "1": {{ "name": "Host", "kind": {{ "struct": [] }}, "docs": "Der Gastgeber.",
            "source": {{ "filename": "src/host.rs", "begin_line": 10 }},
            "parent": 0, "children": [4] }},
    "2": {{ "name": "neu", "kind": "function", "docs": "Erzeugt einen Gastgeber.",
            "source": {{ "filename": "src/host.rs", "line": 14 }},
            "parent": 1, "children": [] }},
    "3": {{ "name": "Luege", "kind": "enum", "parent": 0, "children": [] }}
  }},
  "paths": {{
    "0": {{ "crate_name": "{kiste}", "path": ["{kiste}"] }},
    "1": {{ "crate_name": "{kiste}", "path": ["{kiste}", "Host"] }},
    "2": {{ "crate_name": "{kiste}", "path": ["{kiste}", "Host", "neu"] }}
  }}
}}"#
        )
    }

    fn datei(name: &str, text: &str) -> String {
        let pfad =
            std::env::temp_dir().join(format!("re-api-fix-{name}-{}.json", std::process::id()));
        std::fs::write(&pfad, text).unwrap();
        pfad.to_str().unwrap().to_string()
    }

    #[test]
    fn der_lader_liest_den_auswurf_und_die_tueren_dienen() {
        let ctx = welt("dienst");
        let pfad = datei("dienst", &auswurf("probe_kiste"));
        let r = ctx.call("api.laden", json!({ "pfad": pfad })).unwrap();
        assert_eq!(r["kiste"], json!("probe_kiste"));
        assert_eq!(r["version"], json!(42));
        assert_eq!(r["eintraege"], json!(4));
        assert_eq!(r["ersetzt"], json!(false));
        assert_eq!(r["eintraege_total"], json!(4));

        // Suche: Groessenwahn egal, art-Filter wirkt, Sortierung steht.
        let s = ctx.call("api.suche", json!({ "text": "HOST" })).unwrap();
        assert_eq!(s["treffer"], json!(1), "{s}");
        assert_eq!(s["liste"][0]["name"], json!("Host"));
        assert_eq!(
            s["liste"][0]["art"],
            json!("struct"),
            "Objekt-form normalisiert"
        );
        assert_eq!(s["liste"][0]["pfad"], json!("probe_kiste::Host"));
        let f = ctx
            .call("api.suche", json!({ "text": "u", "art": "function" }))
            .unwrap();
        assert_eq!(f["treffer"], json!(1));
        assert_eq!(f["liste"][0]["name"], json!("neu"));

        // Blatt: Doku, Quelle (beide Zeilenformen), Eltern, Kinder.
        let b = ctx.call("api.blatt", json!({ "id": "2" })).unwrap();
        assert_eq!(b["name"], json!("neu"));
        assert_eq!(b["docs"], json!("Erzeugt einen Gastgeber."));
        assert_eq!(b["quelle"], json!("src/host.rs"));
        assert_eq!(b["linie"], json!(14), "altes line-Feld verziehen");
        assert_eq!(b["eltern"], json!("Host (struct)"));
        let wurzel = ctx.call("api.blatt", json!({ "id": "0" })).unwrap();
        assert_eq!(wurzel["kinder"].as_array().unwrap().len(), 3);
        assert_eq!(
            wurzel["kinder"][0]["id"],
            json!("1"),
            "sortiert nach Anzeige-Name"
        );
    }

    #[test]
    fn zweimal_laden_ersetzt_die_kiste_frisch() {
        let ctx = welt("ersetzt");
        let pfad = datei("ersetzt", &auswurf("probe_kiste"));
        ctx.call("api.laden", json!({ "pfad": pfad.clone() }))
            .unwrap();
        let r = ctx.call("api.laden", json!({ "pfad": pfad })).unwrap();
        assert_eq!(r["ersetzt"], json!(true));
        assert_eq!(
            r["eintraege_total"],
            json!(4),
            "kein Doppel aus dem Nachladen"
        );
        // Zwei Kisten sammeln sich.
        let p2 = datei("ersetzt2", &auswurf("zweite_kiste"));
        let r = ctx.call("api.laden", json!({ "pfad": p2 })).unwrap();
        assert_eq!(r["ersetzt"], json!(false));
        assert_eq!(r["geladene_kisten"], json!(2));
        assert_eq!(r["eintraege_total"], json!(8));
        let k = ctx
            .call(
                "api.suche",
                json!({ "text": "host", "kiste": "zweite_kiste" }),
            )
            .unwrap();
        assert_eq!(k["treffer"], json!(1));
        let a = ctx
            .call("api.suche", json!({ "text": "host", "grenze": 1 }))
            .unwrap();
        assert_eq!(a["treffer"], json!(2), "beide Kisten treffen");
        assert_eq!(a["gezeigt"], json!(1), "die Kappe kappt die Liste");
    }

    #[test]
    fn fremde_dateien_werden_ehrlich_abgewiesen() {
        let ctx = welt("abweis");
        let muell = datei("abweis-muell", "{\"index\": [1,2,3]}");
        let e = ctx.call("api.laden", json!({ "pfad": muell })).unwrap_err();
        assert!(e.to_string().contains("index"), "{e}");
        let keins = datei("abweis-keins", "kein json, kein nichts");
        let e = ctx.call("api.laden", json!({ "pfad": keins })).unwrap_err();
        assert!(e.to_string().contains("kein JSON"), "{e}");
        let e = ctx
            .call("api.laden", json!({ "pfad": "/gibt/es/nicht.json" }))
            .unwrap_err();
        assert!(e.to_string().contains("lesen"), "{e}");
        // Türen ohne Katalog antworten, statt zu paniken.
        let s = ctx.call("api.suche", json!({ "text": "host" })).unwrap();
        assert_eq!(s["treffer"], json!(0));
        let e = ctx.call("api.blatt", json!({ "id": "9" })).unwrap_err();
        assert!(e.to_string().contains("kein Eintrag"), "{e}");
        // Und die Kappe der Suche steht.
        let e = ctx
            .call("api.suche", json!({ "text": "a", "grenze": 999 }))
            .unwrap_err();
        assert!(e.to_string().contains("grenze"), "{e}");
    }

    #[test]
    fn dieselben_dateien_melden_bitgleich() {
        // Determinismus-Doktrin: derselbe Auswurf, zwei frische
        // Welten — laden, suchen und blättern melden zeichengleich.
        let pfad = datei("gleich", &auswurf("probe_kiste"));
        let lauf = || -> Vec<Value> {
            let ctx = welt("gleich");
            let a = ctx
                .call("api.laden", json!({ "pfad": pfad.clone() }))
                .unwrap();
            let b = ctx.call("api.suche", json!({ "text": "e" })).unwrap();
            let c = ctx.call("api.blatt", json!({ "id": "1" })).unwrap();
            vec![a, b, c]
        };
        assert_eq!(lauf(), lauf(), "der Katalog kennt kein Datum und keine Uhr");
    }

    #[test]
    fn das_leeren_kappt_alle_faeden() {
        let ctx = welt("leer");
        let pfad = datei("leer", &auswurf("probe_kiste"));
        ctx.call("api.laden", json!({ "pfad": pfad })).unwrap();
        let r = ctx.call("api.leeren", json!({})).unwrap();
        assert_eq!(r["geloescht"], json!(4));
        assert_eq!(r["geladene_kisten"], json!(0));
        let s = ctx.call("api.suche", json!({ "text": "host" })).unwrap();
        assert_eq!(s["treffer"], json!(0));
    }

    #[test]
    fn leere_suche_zeigt_alles() {
        // Das Panel braucht einen Ruhezustand: kein Filter heißt ganzer
        // Katalog, nicht Fehlermeldung.
        let ctx = welt("alles");
        let pfad = datei("alles", &auswurf("probe_kiste"));
        ctx.call("api.laden", json!({ "pfad": pfad })).unwrap();
        let a = ctx.call("api.suche", json!({ "text": "" })).unwrap();
        assert_eq!(a["treffer"], json!(4));
        let b = ctx.call("api.suche", json!({})).unwrap();
        assert_eq!(b, a, "fehlendes Feld verzeiht wie leeres");
        // Nicht-Zeichenketten bleiben ehrlich abgewiesen.
        assert!(ctx.call("api.suche", json!({ "text": 7 })).is_err());
    }

    #[test]
    fn das_browser_panel_sitzt_im_katalog() {
        // Der API-Browser meldet sich als Plugin-Panel an; das Audit
        // prüft, daß er nur lebende Türen bindet.
        let ctx = welt("panel");
        let spec = {
            let specs = ctx.panels.lock().unwrap();
            specs.iter().find(|p| p.id == "api").cloned()
        };
        let spec = spec.expect("das api-Panel im Katalog");
        for tuer in ["api.laden", "api.suche", "api.blatt", "api.leeren"] {
            assert!(
                spec.capabilities.contains(&tuer.to_string()),
                "{tuer} nicht gebunden"
            );
        }
        assert!(
            !spec.default_visible,
            "der Browser drängt nicht ins Default-Layout"
        );
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "probleme: {report}");
        assert!(report["panels"].as_array().unwrap().contains(&json!("api")));
    }
}
