//! Material-Editor (M11 Breite, Box W): Knotengraph als Dokument, der
//! zu einem WGSL-Variant-Programm kompiliert — mit CPU-Referenz-Kern
//! ueber die Naht (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Material-Panel knopft, ist als
//! `material.*`-Werkzeug adressierbar — Panel, Konsole und Agentin
//! nutzen denselben Weg durch die Registry. Strukturelle Editen
//! (Knoten anlegen/entfernen/setzen, Verketten, Ausgaenge, Demo,
//! Laden) laufen durch den Historien-Stapel und sind undo-sicher;
//! Prüfen, Auswerten und Kompilieren sind Anfragen und schreiben
//! bewusst keinen Historien-Eintrag.
//!
//! Paritaets-Doktrin: Der Interpreter (`MaterialDoc::werten`) und der
//! Codegenerator (`MaterialDoc::wgsl`) rechnen formelgleich — der Kern
//! benutzt fuer Mischung `a + (b - a) * alpha`, der Generator schreibt
//! genau diese Formel (kein WGSL-`mix`, dessen Spezifikation
//! `a*(1-t)+b*t` lautet und in Fliehkommazeigerotherm anders runden
//! koennte). Clamp gilt erst an den Ausgaengen, beide Zweige gleich.
//! Gleicher Graph, gleiches WGSL, gleiche Werte — in Test, CI und
//! Release auf jeder Plattform.
//!
//! Offen und als eigener Schritt gemerkt: die Bindung des kompilierten
//! Variants an den Viewport-Renderer (Pipeline-Varianten, Texturen als
//! Knoten). Dieser Kasten liefert den entwerfbaren, pruefbaren und
//! kompilierbaren Graphen.
//!
//! Sperr-Disziplin wie in [`crate::terrain`]: Dokument-Sperre immer
//! frei, ehe Stapel-Sperre genommen wird — die Reihenfolge bildet
//! keinen Zyklus.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::undo::{Command, CommandStack, SharedCommandStack};
use crate::workspace::Workspace;
use crate::{EditorState, SharedEditorState};

// ── Kern: Werte, Quellen, Knoten (CPU-Referenz) ─────────────────────────

/// Ein Zwischenwert des Graphen: Farbe oder Zahl.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Wert {
    Farbe([f32; 4]),
    Zahl(f32),
}

impl Wert {
    /// Typname fuer Fehlermeldungen und Schema-Pruefung.
    fn typ(&self) -> &'static str {
        match self {
            Wert::Farbe(_) => "Farbe",
            Wert::Zahl(_) => "Zahl",
        }
    }
}

/// Eingang eines Knotens: feste Konstante oder Verkettung zu einem
/// anderen Knoten.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "typ", rename_all = "snake_case")]
pub enum Quelle {
    Direkt { wert: Wert },
    Verkettet { knoten: u32 },
}

/// Ein Knoten des Materialgraphen. Konstanten tragen ihren Wert,
/// Rechen-Knoten ihre Eingangsquellen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "art", rename_all = "snake_case")]
pub enum Knoten {
    Farbe { farbe: [f32; 4] },
    Zahl { wert: f32 },
    MalFarbe { a: Quelle, b: Quelle },
    MalZahl { a: Quelle, b: Quelle },
    Mischung { a: Quelle, b: Quelle, alpha: Quelle },
}

impl Knoten {
    /// Die Eingangsliste mit festen Namen und erwarteten Typen.
    fn eingange(&self) -> Vec<(&'static str, &'static str, &Quelle)> {
        match self {
            Knoten::Farbe { .. } | Knoten::Zahl { .. } => Vec::new(),
            Knoten::MalFarbe { a, b } => {
                vec![("a", "Farbe", a), ("b", "Farbe", b)]
            }
            Knoten::MalZahl { a, b } => vec![("a", "Zahl", a), ("b", "Zahl", b)],
            Knoten::Mischung { a, b, alpha } => {
                vec![
                    ("a", "Farbe", a),
                    ("b", "Farbe", b),
                    ("alpha", "Zahl", alpha),
                ]
            }
        }
    }

    /// Kurzname der Art fuer Abfragen und Panel.
    fn art(&self) -> &'static str {
        match self {
            Knoten::Farbe { .. } => "farbe",
            Knoten::Zahl { .. } => "zahl",
            Knoten::MalFarbe { .. } => "mal_farbe",
            Knoten::MalZahl { .. } => "mal_zahl",
            Knoten::Mischung { .. } => "mischung",
        }
    }

    /// Eingangsname in eine Quellenreferenz uebersetzen (oder Fehler).
    fn eingang_mut(&mut self, name: &str) -> Option<&mut Quelle> {
        match self {
            Knoten::Farbe { .. } | Knoten::Zahl { .. } => None,
            Knoten::MalFarbe { a, b } | Knoten::MalZahl { a, b } => match name {
                "a" => Some(a),
                "b" => Some(b),
                _ => None,
            },
            Knoten::Mischung { a, b, alpha } => match name {
                "a" => Some(a),
                "b" => Some(b),
                "alpha" => Some(alpha),
                _ => None,
            },
        }
    }
}

/// Ein Knoten mit seiner festen ID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnotenEintrag {
    pub knoten: u32,
    pub graph: Knoten,
}

/// Die vier Kanalausgaenge eines Materials; unverkettet liefert der
/// Kanal seine Default-Werte (und im WGSL sein Default-Literal).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ausgaenge {
    pub basis: Option<u32>,
    pub metallisch: Option<u32>,
    pub rauh: Option<u32>,
    pub emissiv: Option<u32>,
}

/// Das ausgewertete Material: geclampte Kanalwerte.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Ausgabe {
    pub basis: [f32; 4],
    pub metallisch: f32,
    pub rauh: f32,
    pub emissiv: [f32; 4],
}

/// Obergrenze fuer Knoten — haelt Graphen (und Rekursion) klein.
pub const KNOTEN_MAX: usize = 256;

/// Die Kanalnamen in fester Reihenfolge (Prüfung, Kompilat, Ausgabe).
const KANAELE: [(&str, &str); 4] = [
    ("basis", "Farbe"),
    ("metallisch", "Zahl"),
    ("rauh", "Zahl"),
    ("emissiv", "Farbe"),
];

/// Der Materialgraph als Dokument: Knotenliste, ID-Vergabe und die
/// verknuepften Ausgaenge. Rein datenhaltig, klonbar fuer Undo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialDoc {
    pub knoten: Vec<KnotenEintrag>,
    pub naechste_id: u32,
    pub ausgaenge: Ausgaenge,
}

impl Default for MaterialDoc {
    fn default() -> Self {
        Self {
            knoten: Vec::new(),
            naechste_id: 1,
            ausgaenge: Ausgaenge::default(),
        }
    }
}

/// Beispielgraph: eine angehellte Grundfarbe, glatt — der Demo-Knopf
/// und die Referenz der Kompilat-Goldprobe.
pub fn demo_doc() -> MaterialDoc {
    let weiss = Wert::Farbe([1.0, 1.0, 1.0, 1.0]);
    MaterialDoc {
        knoten: vec![
            KnotenEintrag {
                knoten: 1,
                graph: Knoten::Farbe {
                    farbe: [0.85, 0.12, 0.08, 1.0],
                },
            },
            KnotenEintrag {
                knoten: 2,
                graph: Knoten::Zahl { wert: 0.35 },
            },
            KnotenEintrag {
                knoten: 3,
                graph: Knoten::Mischung {
                    a: Quelle::Verkettet { knoten: 1 },
                    b: Quelle::Direkt { wert: weiss },
                    alpha: Quelle::Verkettet { knoten: 2 },
                },
            },
            KnotenEintrag {
                knoten: 4,
                graph: Knoten::MalZahl {
                    a: Quelle::Verkettet { knoten: 2 },
                    b: Quelle::Verkettet { knoten: 2 },
                },
            },
        ],
        naechste_id: 5,
        ausgaenge: Ausgaenge {
            basis: Some(3),
            metallisch: None,
            rauh: Some(4),
            emissiv: None,
        },
    }
}

fn typname(w: &Wert) -> &'static str {
    w.typ()
}

impl MaterialDoc {
    fn find(&self, id: u32) -> Option<&Knoten> {
        self.knoten
            .iter()
            .find(|e| e.knoten == id)
            .map(|e| &e.graph)
    }

    /// Den Wert eines Knoten auswerten (CPU-Referenz). Zyklus- und
    /// Typfehler kommen als ehrliche Meldung zurueck.
    pub fn werten(&self, id: u32) -> Result<Wert, String> {
        let mut pfad = Vec::new();
        self.werten_mit(id, &mut pfad)
    }

    fn werten_mit(&self, id: u32, pfad: &mut Vec<u32>) -> Result<Wert, String> {
        if pfad.contains(&id) {
            return Err(format!("Zyklus ueber Knoten {id}"));
        }
        let knoten = self
            .find(id)
            .ok_or_else(|| format!("Knoten {id} fehlt im Graph"))?;
        pfad.push(id);
        let wert = match knoten {
            Knoten::Farbe { farbe } => Wert::Farbe(*farbe),
            Knoten::Zahl { wert } => Wert::Zahl(*wert),
            Knoten::MalFarbe { a, b } => {
                let x = self.quellenwert(a, "a", id, pfad)?;
                let y = self.quellenwert(b, "b", id, pfad)?;
                let (Wert::Farbe(p), Wert::Farbe(q)) = (x, y) else {
                    unreachable!("quellenwert prueft Typen")
                };
                Wert::Farbe([p[0] * q[0], p[1] * q[1], p[2] * q[2], p[3] * q[3]])
            }
            Knoten::MalZahl { a, b } => {
                let x = self.quellenwert(a, "a", id, pfad)?;
                let y = self.quellenwert(b, "b", id, pfad)?;
                let (Wert::Zahl(p), Wert::Zahl(q)) = (x, y) else {
                    unreachable!("quellenwert prueft Typen")
                };
                Wert::Zahl(p * q)
            }
            Knoten::Mischung { a, b, alpha } => {
                let x = self.quellenwert(a, "a", id, pfad)?;
                let y = self.quellenwert(b, "b", id, pfad)?;
                let t = self.quellenwert(alpha, "alpha", id, pfad)?;
                let (Wert::Farbe(p), Wert::Farbe(q), Wert::Zahl(f)) = (x, y, t) else {
                    unreachable!("quellenwert prueft Typen")
                };
                // Formelgleich mit dem Generator — kein mix().
                Wert::Farbe([
                    p[0] + (q[0] - p[0]) * f,
                    p[1] + (q[1] - p[1]) * f,
                    p[2] + (q[2] - p[2]) * f,
                    p[3] + (q[3] - p[3]) * f,
                ])
            }
        };
        pfad.pop();
        Ok(wert)
    }

    fn quellenwert(
        &self,
        quelle: &Quelle,
        eingang: &str,
        id: u32,
        pfad: &mut Vec<u32>,
    ) -> Result<Wert, String> {
        match quelle {
            Quelle::Direkt { wert } => Ok(*wert),
            Quelle::Verkettet { knoten: ziel } => {
                let erwartet = match self.find(id) {
                    Some(k) => k
                        .eingange()
                        .into_iter()
                        .find(|(name, _, _)| *name == eingang)
                        .map(|(_, typ, _)| typ)
                        .unwrap_or("?"),
                    None => "?",
                };
                let wert = self.werten_mit(*ziel, pfad)?;
                if wert.typ() != erwartet {
                    return Err(format!(
                        "Knoten {id}: Eingang '{eingang}' braucht {erwartet}, aber \
                         Knoten {ziel} liefert {}",
                        typname(&wert)
                    ));
                }
                Ok(wert)
            }
        }
    }

    /// Alle vier Kanäle auswerten; Clamp gilt erst hier (und nur hier).
    pub fn auswerten(&self) -> Result<Ausgabe, String> {
        let basis = self.kanal("basis")?;
        let metallisch = self.kanal("metallisch")?;
        let rauh = self.kanal("rauh")?;
        let emissiv = self.kanal("emissiv")?;
        let (Wert::Farbe(b), Wert::Zahl(m), Wert::Zahl(r), Wert::Farbe(e)) =
            (basis, metallisch, rauh, emissiv)
        else {
            unreachable!("kanal prueft die Kanaltypen")
        };
        Ok(Ausgabe {
            basis: [
                b[0].clamp(0.0, 1.0),
                b[1].clamp(0.0, 1.0),
                b[2].clamp(0.0, 1.0),
                b[3].clamp(0.0, 1.0),
            ],
            metallisch: m.clamp(0.0, 1.0),
            rauh: r.clamp(0.0, 1.0),
            emissiv: [
                e[0].clamp(0.0, 1.0),
                e[1].clamp(0.0, 1.0),
                e[2].clamp(0.0, 1.0),
                e[3].clamp(0.0, 1.0),
            ],
        })
    }

    fn kanal(&self, kanal: &str) -> Result<Wert, String> {
        let (id, erwartet) = KANAELE
            .iter()
            .find(|(name, _)| *name == kanal)
            .map(|(name, typ)| (self.ausgang_id(name), *typ))
            .ok_or_else(|| format!("unbekannter Kanal '{kanal}'"))?;
        let Some(id) = id else {
            return Ok(default_wert(kanal));
        };
        let wert = self.werten(id)?;
        if wert.typ() != erwartet {
            return Err(format!(
                "Ausgang '{kanal}' braucht {erwartet}, aber Knoten {id} liefert {}",
                typname(&wert)
            ));
        }
        Ok(wert)
    }

    fn ausgang_id(&self, kanal: &str) -> Option<u32> {
        match kanal {
            "basis" => self.ausgaenge.basis,
            "metallisch" => self.ausgaenge.metallisch,
            "rauh" => self.ausgaenge.rauh,
            "emissiv" => self.ausgaenge.emissiv,
            _ => None,
        }
    }

    /// Vollstaendige Fehlerliste: fehlende Verkettungen, Zyklen,
    /// Typfehler — an Knoten und Ausgaengen, in fester Reihenfolge,
    /// ohne Wiederholungen. Leere Liste heißt: der Graph ist gueltig.
    pub fn fehler(&self) -> Vec<String> {
        let mut liste: Vec<String> = Vec::new();
        let merke = |liste: &mut Vec<String>, f: String| {
            if !liste.contains(&f) {
                liste.push(f);
            }
        };
        for eintrag in &self.knoten {
            for (name, erwartet, quelle) in eintrag.graph.eingange() {
                if let Quelle::Verkettet { knoten: ziel } = quelle {
                    if self.find(*ziel).is_none() {
                        merke(
                            &mut liste,
                            format!(
                                "Knoten {}: Eingang '{name}' zeigt auf fehlenden Knoten {ziel}",
                                eintrag.knoten
                            ),
                        );
                        continue;
                    }
                    match self.werten(*ziel) {
                        Ok(w) if w.typ() == erwartet => {}
                        Ok(w) => merke(
                            &mut liste,
                            format!(
                                "Knoten {}: Eingang '{name}' braucht {erwartet}, aber Knoten \
                                 {ziel} liefert {}",
                                eintrag.knoten,
                                typname(&w)
                            ),
                        ),
                        Err(f) => merke(&mut liste, f),
                    }
                }
            }
        }
        for (kanal, erwartet) in KANAELE {
            let Some(id) = self.ausgang_id(kanal) else {
                continue;
            };
            if self.find(id).is_none() {
                merke(
                    &mut liste,
                    format!("Ausgang '{kanal}' zeigt auf fehlenden Knoten {id}"),
                );
                continue;
            }
            match self.werten(id) {
                Ok(w) if w.typ() == erwartet => {}
                Ok(w) => merke(
                    &mut liste,
                    format!(
                        "Ausgang '{kanal}' braucht {erwartet}, aber Knoten {id} liefert {}",
                        typname(&w)
                    ),
                ),
                Err(f) => merke(&mut liste, f),
            }
        }
        liste
    }

    /// Das Kompilat: ein WGSL-Programm mit dem ausgewaehlten Graphen.
    /// Deterministischer Text — gleicher Graph, Byte fuer Byte gleiches
    /// Kompilat. Ungueltige Graphen kompilieren nicht (ehrlicher
    /// Fehler mit der ersten Beanstandung).
    pub fn wgsl(&self) -> Result<String, String> {
        let fehler = self.fehler();
        if !fehler.is_empty() {
            return Err(format!("Graph ungueltig: {}", fehler[0]));
        }
        let mut generator = Generator {
            doc: self,
            var: BTreeMap::new(),
            zeilen: Vec::new(),
            pfad: Vec::new(),
        };
        let mut rueck = Vec::new();
        for (kanal, _) in KANAELE {
            let code = match self.ausgang_id(kanal) {
                Some(id) => generator.emittiere(id)?,
                None => default_literal(kanal).to_string(),
            };
            let geklemmt = if kanal == "metallisch" || kanal == "rauh" {
                format!("clamp({code}, 0.0, 1.0)")
            } else {
                format!(
                    "clamp({code}, vec4<f32>(0.0, 0.0, 0.0, 0.0), vec4<f32>(1.0, 1.0, 1.0, 1.0))"
                )
            };
            rueck.push(geklemmt);
        }
        let mut text = String::from(WGSL_KOPF);
        for zeile in &generator.zeilen {
            text.push_str("    ");
            text.push_str(zeile);
            text.push('\n');
        }
        text.push_str(&format!(
            "    return MaterialAus({}, {}, {}, {});\n}}\n",
            rueck[0], rueck[1], rueck[2], rueck[3]
        ));
        Ok(text)
    }
}

/// Ausgabe-Clamp eines Einzelwerts auf [0, 1] — Kanal wie Ganzes.
fn klemme(w: Wert) -> Wert {
    match w {
        Wert::Farbe(f) => Wert::Farbe([
            f[0].clamp(0.0, 1.0),
            f[1].clamp(0.0, 1.0),
            f[2].clamp(0.0, 1.0),
            f[3].clamp(0.0, 1.0),
        ]),
        Wert::Zahl(v) => Wert::Zahl(v.clamp(0.0, 1.0)),
    }
}

/// Default-Wert eines unverketteten Kanals (CPU-Sicht).
fn default_wert(kanal: &str) -> Wert {
    match kanal {
        "basis" => Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
        "metallisch" => Wert::Zahl(0.0),
        "rauh" => Wert::Zahl(0.5),
        _ => Wert::Farbe([0.0, 0.0, 0.0, 1.0]),
    }
}

/// Default-Literal desselben Kanals (Generator-Sicht) — paritaetsgleich
/// zu [`default_wert`].
fn default_literal(kanal: &str) -> &'static str {
    match kanal {
        "basis" => "vec4<f32>(1.0, 1.0, 1.0, 1.0)",
        "metallisch" => "0.0",
        "rauh" => "0.5",
        _ => "vec4<f32>(0.0, 0.0, 0.0, 1.0)",
    }
}

const WGSL_KOPF: &str = concat!(
    "struct MaterialAus {\n",
    "    basis: vec4<f32>,\n",
    "    metallisch: f32,\n",
    "    rauh: f32,\n",
    "    emissiv: vec4<f32>,\n",
    "}\n",
    "\n",
    "fn material_graph() -> MaterialAus {\n",
);

/// Zahl als WGSL-Literal: Rost-Anzeige ist kurz-repraesentativ und
/// plattformstabil; ganze Zahlen brauchen den Dezimalpunkt.
fn wgsl_zahl(v: f32) -> String {
    let text = format!("{v}");
    if text.contains('.') || text.contains('e') || text.contains('E') {
        text
    } else {
        format!("{text}.0")
    }
}

fn wgsl_vec4(f: &[f32; 4]) -> String {
    format!(
        "vec4<f32>({}, {}, {}, {})",
        wgsl_zahl(f[0]),
        wgsl_zahl(f[1]),
        wgsl_zahl(f[2]),
        wgsl_zahl(f[3])
    )
}

/// Top-down-Generator: jeder Knoten wird genau einmal uebersetzt,
/// Besuchsreihenfolge ist die feste Eingangsreihenfolge der Ausgaenge.
struct Generator<'a> {
    doc: &'a MaterialDoc,
    var: BTreeMap<u32, String>,
    zeilen: Vec<String>,
    pfad: Vec<u32>,
}

impl Generator<'_> {
    fn emittiere(&mut self, id: u32) -> Result<String, String> {
        if let Some(var) = self.var.get(&id) {
            return Ok(var.clone());
        }
        if self.pfad.contains(&id) {
            return Err(format!("Zyklus ueber Knoten {id}"));
        }
        let knoten = self
            .doc
            .find(id)
            .ok_or_else(|| format!("Knoten {id} fehlt im Graph"))?;
        self.pfad.push(id);
        let zeile = match knoten {
            Knoten::Farbe { farbe } => {
                format!("let wgsl{id}: vec4<f32> = {};", wgsl_vec4(farbe))
            }
            Knoten::Zahl { wert } => format!("let wgsl{id}: f32 = {};", wgsl_zahl(*wert)),
            Knoten::MalFarbe { a, b } => {
                let av = self.quellcode(a)?;
                let bv = self.quellcode(b)?;
                format!("let wgsl{id}: vec4<f32> = {av} * {bv};")
            }
            Knoten::MalZahl { a, b } => {
                let av = self.quellcode(a)?;
                let bv = self.quellcode(b)?;
                format!("let wgsl{id}: f32 = {av} * {bv};")
            }
            Knoten::Mischung { a, b, alpha } => {
                let av = self.quellcode(a)?;
                let bv = self.quellcode(b)?;
                let tv = self.quellcode(alpha)?;
                // Exakt die Interpreter-Formel — paritaetsfest.
                format!("let wgsl{id}: vec4<f32> = {av} + ({bv} - {av}) * {tv};")
            }
        };
        self.pfad.pop();
        self.var.insert(id, format!("wgsl{id}"));
        self.zeilen.push(zeile);
        Ok(format!("wgsl{id}"))
    }

    fn quellcode(&mut self, quelle: &Quelle) -> Result<String, String> {
        match quelle {
            Quelle::Direkt {
                wert: Wert::Farbe(f),
            } => Ok(wgsl_vec4(f)),
            Quelle::Direkt {
                wert: Wert::Zahl(v),
            } => Ok(wgsl_zahl(*v)),
            Quelle::Verkettet { knoten } => self.emittiere(*knoten),
        }
    }
}

// ── Shared-Handle und Sperre ─────────────────────────────────────────────

/// Shared-Handle fuer Panel, Werkzeuge und Workspace.
pub type SharedMaterialDoc = Arc<Mutex<MaterialDoc>>;

fn lock_doc(d: &SharedMaterialDoc) -> Result<MutexGuard<'_, MaterialDoc>, String> {
    d.lock()
        .map_err(|_| "Material-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

// ── Undo-Befehl ──────────────────────────────────────────────────────────

/// Dokument von `vorher` auf `nachher` setzen (und zurueck).
pub struct MaterialEditCommand {
    doc: SharedMaterialDoc,
    vorher: Box<MaterialDoc>,
    nachher: Box<MaterialDoc>,
    beschreibung: String,
}

impl Command<EditorState> for MaterialEditCommand {
    fn apply(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_doc(&self.doc)? = (*self.nachher).clone();
        Ok(())
    }
    fn undo(&mut self, _t: &mut EditorState) -> Result<(), String> {
        *lock_doc(&self.doc)? = (*self.vorher).clone();
        Ok(())
    }
    fn description(&self) -> &str {
        &self.beschreibung
    }
}

// ── Plugin und Werkzeuge ─────────────────────────────────────────────────

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn material_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-material-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "material.".into(),
        summary: "Material-Editor: Knotengraph mit CPU-Auswertung und \
                  WGSL-Kompilat"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `material.*`-Werkzeuge und das
/// Material-Panel ueber die Naht.
pub struct MaterialPlugin {
    desc: PluginDescriptor,
    doc: SharedMaterialDoc,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
}

impl MaterialPlugin {
    pub fn new(
        doc: SharedMaterialDoc,
        workspace: Arc<Workspace>,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: material_descriptor(),
            doc,
            workspace,
            state,
            stack,
        }
    }
}

impl EnginePlugin for MaterialPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_material_tools(
            &mut seam,
            self.doc.clone(),
            self.workspace.clone(),
            self.state.clone(),
            self.stack.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "material".into(),
                title: "Material".into(),
                capabilities: vec![
                    "material.get".into(),
                    "material.demo".into(),
                    "material.eval".into(),
                ],
                default_visible: true,
            },
        )
    }
}

/// Befehl ausfuehren und in die Historie eintragen.
fn execute(
    stack: &SharedCommandStack<EditorState>,
    state: &SharedEditorState,
    cmd: impl Command<EditorState> + 'static,
) -> Result<(), String> {
    let mut k = lock_stack(stack)?;
    let mut st = crate::lock(state)?;
    k.execute(Box::new(cmd), &mut st)
}

/// Strukturelles Edit: Vorher-Stand klonen, Aenderung auf dem
/// Nachbau anwenden, beide Stände als Historien-Befehl ausfuehren.
fn edit(
    doc: &SharedMaterialDoc,
    state: &SharedEditorState,
    stack: &SharedCommandStack<EditorState>,
    beschreibung: &str,
    was: impl FnOnce(&mut MaterialDoc) -> Result<Value, String>,
) -> Result<Value, String> {
    let vorher = lock_doc(doc)?.clone();
    let mut nachher = vorher.clone();
    let ergebnis = was(&mut nachher)?;
    execute(
        stack,
        state,
        MaterialEditCommand {
            doc: doc.clone(),
            vorher: Box::new(vorher),
            nachher: Box::new(nachher),
            beschreibung: beschreibung.into(),
        },
    )?;
    Ok(ergebnis)
}

/// Eine Konstante aus Werkzeug-Argumenten: {"typ": "farbe"|"zahl",
/// "wert": [r,g,b,a] | zahl}. Endlich und betragmaessig begrenzt.
fn konstante_aus(args: &Value) -> Result<Wert, String> {
    let typ = args.get("typ").and_then(|v| v.as_str()).unwrap_or("");
    let wert = args.get("wert").ok_or("'konstante.wert' fehlt")?;
    match typ {
        "farbe" => {
            let a = wert
                .as_array()
                .filter(|a| a.len() == 4)
                .ok_or("farbe braucht 4 Zahlen [r, g, b, a]")?;
            let mut f = [0.0f32; 4];
            for (slot, teil) in f.iter_mut().zip(a) {
                let v = teil.as_f64().ok_or("farbteil keine Zahl")? as f32;
                if !v.is_finite() || v.abs() > 16.0 {
                    return Err("farbteile müssen in [-16, 16] liegen".into());
                }
                *slot = v;
            }
            Ok(Wert::Farbe(f))
        }
        "zahl" => {
            let v = wert.as_f64().ok_or("zahl keine Zahl")? as f32;
            if !v.is_finite() || v.abs() > 16.0 {
                return Err("zahl muss in [-16, 16] liegen".into());
            }
            Ok(Wert::Zahl(v))
        }
        _ => Err("'konstante.typ' muss \"farbe\" oder \"zahl\" sein".into()),
    }
}

/// Kurzbeschreibung eines Knotens fuer Abfragen und Panel.
fn kurzinfo(k: &Knoten) -> String {
    match k {
        Knoten::Farbe { farbe } => {
            let f = farbe
                .iter()
                .map(|v| format!("{v}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{f}]")
        }
        Knoten::Zahl { wert } => format!("{wert}"),
        Knoten::MalFarbe { a, b } | Knoten::MalZahl { a, b } => {
            format!("{} · {}", quellekurz(a), quellekurz(b))
        }
        Knoten::Mischung { a, b, alpha } => {
            format!(
                "{} · {} · α {}",
                quellekurz(a),
                quellekurz(b),
                quellekurz(alpha)
            )
        }
    }
}

fn quellekurz(q: &Quelle) -> String {
    match q {
        Quelle::Direkt { .. } => "konstant".into(),
        Quelle::Verkettet { knoten } => format!("#{knoten}"),
    }
}

/// Haengt die Material-Werkzeuge an die Naht.
pub fn register_material_tools(
    seam: &mut Seam,
    doc: SharedMaterialDoc,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
) {
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "material.get",
                "Knotenliste (ID, Art, Kurzinfo), Ausgaenge und naechste \
                 Knoten-ID",
            ),
            move |_| {
                let doc = lock_doc(&d)?;
                let knoten: Vec<Value> = doc
                    .knoten
                    .iter()
                    .map(|e| {
                        json!({
                            "knoten": e.knoten,
                            "art": e.graph.art(),
                            "info": kurzinfo(&e.graph),
                        })
                    })
                    .collect();
                Ok(json!({
                    "knoten": knoten,
                    "naechste_id": doc.naechste_id,
                    "ausgaenge": {
                        "basis": doc.ausgaenge.basis,
                        "metallisch": doc.ausgaenge.metallisch,
                        "rauh": doc.ausgaenge.rauh,
                        "emissiv": doc.ausgaenge.emissiv,
                    },
                }))
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple("material.new", "Leeren Graph anlegen (undo-sicher)"),
            move |_| {
                edit(&d, &s, &k, "Materialgraph anlegen", |doc| {
                    *doc = MaterialDoc::default();
                    Ok(json!({ "leer": true }))
                })
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple(
                "material.demo",
                "Beispielgraph einsetzen (Demo-Knopf): angehellte Basis, \
                 zweifach genutzte Glaette",
            ),
            move |_| {
                let neuer = demo_doc();
                let knoten = neuer.knoten.len();
                edit(&d, &s, &k, "Demo-Graph einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "knoten": knoten }))
                })
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "material.validate",
                "Graph pruefen: fehlende Verkettungen, Zyklen, Typfehler",
            ),
            move |_| {
                let liste = lock_doc(&d)?.fehler();
                Ok(json!({ "ok": liste.is_empty(), "fehler": liste }))
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.node.add",
                "Knoten anlegen (undo-sicher): 'art' = farbe|zahl|mal_farbe| \
                 mal_zahl|mischung, optional 'farbe' [r,g,b,a] bzw. 'wert'. \
                 Rechen-Knoten starten mit sinnvollen Konstanten.",
                json!({ "typ": "object", "felder": {
                    "art": { "typ": "string" },
                    "farbe": { "typ": "array" },
                    "wert": { "typ": "number" }
                } }),
            ),
            move |args| {
                let art = args.get("art").and_then(|v| v.as_str()).unwrap_or("");
                let neu = match art {
                    "farbe" => {
                        let farbe = match args.get("farbe") {
                            Some(g) => {
                                let Wert::Farbe(f) = konstante_aus(&json!({
                                    "typ": "farbe", "wert": g
                                }))?
                                else {
                                    unreachable!()
                                };
                                f
                            }
                            None => [1.0, 1.0, 1.0, 1.0],
                        };
                        Knoten::Farbe { farbe }
                    }
                    "zahl" => {
                        let wert = match args.get("wert") {
                            Some(g) => {
                                let Wert::Zahl(v) = konstante_aus(&json!({
                                    "typ": "zahl", "wert": g
                                }))?
                                else {
                                    unreachable!()
                                };
                                v
                            }
                            None => 0.5,
                        };
                        Knoten::Zahl { wert }
                    }
                    "mal_farbe" => Knoten::MalFarbe {
                        a: Quelle::Direkt {
                            wert: Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
                        },
                        b: Quelle::Direkt {
                            wert: Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
                        },
                    },
                    "mal_zahl" => Knoten::MalZahl {
                        a: Quelle::Direkt {
                            wert: Wert::Zahl(1.0),
                        },
                        b: Quelle::Direkt {
                            wert: Wert::Zahl(1.0),
                        },
                    },
                    "mischung" => Knoten::Mischung {
                        a: Quelle::Direkt {
                            wert: Wert::Farbe([1.0, 1.0, 1.0, 1.0]),
                        },
                        b: Quelle::Direkt {
                            wert: Wert::Farbe([0.0, 0.0, 0.0, 1.0]),
                        },
                        alpha: Quelle::Direkt {
                            wert: Wert::Zahl(0.5),
                        },
                    },
                    other => {
                        return Err(format!(
                        "unbekannte Knotenart '{other}' (farbe|zahl|mal_farbe|mal_zahl|mischung)"
                    ))
                    }
                };
                let id = lock_doc(&d)?.naechste_id;
                let anzahl = lock_doc(&d)?.knoten.len();
                if anzahl >= KNOTEN_MAX {
                    return Err(format!("Hoechstzahl von {KNOTEN_MAX} Knoten erreicht"));
                }
                edit(&d, &s, &k, "Knoten anlegen", move |doc| {
                    doc.knoten.push(KnotenEintrag {
                        knoten: doc.naechste_id,
                        graph: neu.clone(),
                    });
                    doc.naechste_id += 1;
                    Ok(json!({ "anzahl": doc.knoten.len() }))
                })?;
                Ok(json!({ "knoten_id": id, "art": art }))
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.node.remove",
                "Knoten entfernen (undo-sicher). Ein Knoten, den noch Eingangs- \
             verketungen oder Ausgaenge referenzieren, wird ehrlich \
             abgewiesen; erst laesen, dann entfernen.",
                json!({ "typ": "object", "felder": { "knoten": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = args
                    .get("knoten")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'knoten' fehlt")? as u32;
                // Referenzpruefung am aktuellen Stand — vor dem Edit.
                let doc = lock_doc(&d)?;
                let mut referenten: Vec<String> = Vec::new();
                for e in &doc.knoten {
                    for (name, _, quelle) in e.graph.eingange() {
                        if matches!(quelle, Quelle::Verkettet { knoten } if *knoten == id) {
                            referenten.push(format!("Knoten {}·{name}", e.knoten));
                        }
                    }
                }
                for (kanal, _) in KANAELE {
                    if doc.ausgang_id(kanal) == Some(id) {
                        referenten.push(format!("Ausgang '{kanal}'"));
                    }
                }
                if !referenten.is_empty() {
                    return Err(format!(
                        "Knoten {id} wird noch referenziert: {}",
                        referenten.join(", ")
                    ));
                }
                drop(doc);
                edit(&d, &s, &k, "Knoten entfernen", move |doc| {
                    let vor = doc.knoten.len();
                    doc.knoten.retain(|e| e.knoten != id);
                    if doc.knoten.len() == vor {
                        return Err(format!("Knoten {id} fehlt im Graph"));
                    }
                    Ok(json!({ "entfernt": id, "knoten": doc.knoten.len() }))
                })
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.node.set",
                "Konstanten-Knoten umschreiben (undo-sicher): 'knoten', \
                 dazu 'farbe' [r,g,b,a] oder 'wert' — je nach Knotenart.",
                json!({ "typ": "object", "felder": {
                    "knoten": { "typ": "integer" },
                    "farbe": { "typ": "array" },
                    "wert": { "typ": "number" }
                } }),
            ),
            move |args| {
                let id = args
                    .get("knoten")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'knoten' fehlt")? as u32;
                let farbe = match args.get("farbe") {
                    Some(g) => Some({
                        let Wert::Farbe(f) = konstante_aus(&json!({ "typ": "farbe", "wert": g }))?
                        else {
                            unreachable!()
                        };
                        f
                    }),
                    None => None,
                };
                let zahl = match args.get("wert") {
                    Some(g) => Some({
                        let Wert::Zahl(v) = konstante_aus(&json!({ "typ": "zahl", "wert": g }))?
                        else {
                            unreachable!()
                        };
                        v
                    }),
                    None => None,
                };
                if farbe.is_none() == zahl.is_none() {
                    return Err("genau einer von 'farbe'/'wert' ist noetig".into());
                }
                edit(&d, &s, &k, "Konstante setzen", move |doc| {
                    let e = doc
                        .knoten
                        .iter_mut()
                        .find(|e| e.knoten == id)
                        .ok_or(format!("Knoten {id} fehlt im Graph"))?;
                    match (&mut e.graph, farbe, zahl) {
                        (Knoten::Farbe { farbe: alt }, Some(neu), None) => {
                            *alt = neu;
                        }
                        (Knoten::Zahl { wert: alt }, None, Some(neu)) => {
                            *alt = neu;
                        }
                        (andere, _, _) => {
                            return Err(format!(
                                "Knoten {id} ({}) ist kein Konstanten-Knoten",
                                andere.art()
                            ))
                        }
                    }
                    Ok(json!({ "gesetzt": id, "info": kurzinfo(&e.graph) }))
                })
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.link",
                "Eingang verketten oder entketten (undo-sicher): 'knoten', \
                 'eingang' = a|b|alpha, dazu 'quelle' (Knoten-ID) oder \
                 'konstante' {\"typ\": \"farbe\"|\"zahl\", \"wert\": …} \
                 (Konstante hat Vorrang); fehlt beides oder ist 'quelle' \
                 null, setzt der Eingangs-Default.",
                json!({ "typ": "object", "felder": {
                    "knoten": { "typ": "integer" },
                    "eingang": { "typ": "string" },
                    "quelle": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let id = args
                    .get("knoten")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'knoten' fehlt")? as u32;
                let eingang = args.get("eingang").and_then(|v| v.as_str()).unwrap_or("");
                let quelle_arg = args.get("quelle");
                let konstante_arg = args.get("konstante");
                let neue_quelle = match (quelle_arg, konstante_arg) {
                    (_, Some(c)) => Quelle::Direkt {
                        wert: konstante_aus(c)?,
                    },
                    (Some(q), None) if !q.is_null() => {
                        let ziel = q.as_u64().ok_or("'quelle' muss eine Knoten-ID sein")? as u32;
                        Quelle::Verkettet { knoten: ziel }
                    }
                    // quelle fehlt oder ist null: Eingangs-Default der
                    // Knotenart (weiss bzw. 0,5).
                    (_, None) => {
                        let doc = lock_doc(&d)?;
                        let knoten = doc.find(id).ok_or(format!("Knoten {id} fehlt im Graph"))?;
                        let erwartet = knoten
                            .eingange()
                            .into_iter()
                            .find(|(name, _, _)| *name == eingang)
                            .map(|(_, typ, _)| typ)
                            .ok_or_else(|| format!("Knoten {id} hat keinen Eingang '{eingang}'"))?;
                        let wert = if erwartet == "Zahl" {
                            Wert::Zahl(0.5)
                        } else {
                            Wert::Farbe([1.0, 1.0, 1.0, 1.0])
                        };
                        Quelle::Direkt { wert }
                    }
                };
                // Typ-Treuepruefung gegen die Knotenart — vor dem Edit.
                {
                    let doc = lock_doc(&d)?;
                    let knoten = doc.find(id).ok_or(format!("Knoten {id} fehlt im Graph"))?;
                    let erwartet = knoten
                        .eingange()
                        .into_iter()
                        .find(|(name, _, _)| *name == eingang)
                        .map(|(_, typ, _)| typ)
                        .ok_or_else(|| format!("Knoten {id} hat keinen Eingang '{eingang}'"))?;
                    if let Quelle::Direkt { wert } = &neue_quelle {
                        if wert.typ() != erwartet {
                            return Err(format!(
                                "Eingang '{eingang}' von Knoten {id} braucht {erwartet}, \
                                 die Konstante ist {}",
                                typname(wert)
                            ));
                        }
                    }
                    if let Quelle::Verkettet { knoten: ziel } = &neue_quelle {
                        if doc.find(*ziel).is_none() {
                            return Err(format!("Knoten {ziel} fehlt im Graph"));
                        }
                    }
                }
                let id2 = id;
                edit(&d, &s, &k, "Eingang verketten", move |doc| {
                    let e = doc
                        .knoten
                        .iter_mut()
                        .find(|e| e.knoten == id2)
                        .ok_or(format!("Knoten {id2} fehlt im Graph"))?;
                    let slot = e
                        .graph
                        .eingang_mut(eingang)
                        .ok_or_else(|| format!("Knoten {id2} hat keinen Eingang '{eingang}'"))?;
                    *slot = neue_quelle.clone();
                    Ok(json!({ "knoten": id2, "eingang": eingang }))
                })
            },
        );
    }
    {
        let (d, s, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.out",
                "Kanal-Ausgang verketten (undo-sicher): 'kanal' = basis| \
                 metallisch|rauh|emissiv, 'knoten' (ID) oder null zum \
                 Loesen; Typ des Knoten muss zum Kanal passen.",
                json!({ "typ": "object", "felder": {
                    "kanal": { "typ": "string" },
                    "knoten": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let kanal = args.get("kanal").and_then(|v| v.as_str()).unwrap_or("");
                let erwartet = KANAELE
                    .iter()
                    .find(|(name, _)| *name == kanal)
                    .map(|(_, typ)| *typ)
                    .ok_or("kanal muss basis|metallisch|rauh|emissiv sein")?;
                let id = match args.get("knoten") {
                    None | Some(Value::Null) => None,
                    Some(g) => {
                        Some(g.as_u64().ok_or("'knoten' muss eine ID oder null sein")? as u32)
                    }
                };
                if let Some(id) = id {
                    let doc = lock_doc(&d)?;
                    let knoten = doc.find(id).ok_or(format!("Knoten {id} fehlt im Graph"))?;
                    let liefert = match knoten {
                        Knoten::Farbe { .. }
                        | Knoten::MalFarbe { .. }
                        | Knoten::Mischung { .. } => "Farbe",
                        Knoten::Zahl { .. } | Knoten::MalZahl { .. } => "Zahl",
                    };
                    if liefert != erwartet {
                        return Err(format!(
                            "Ausgang '{kanal}' braucht {erwartet}, Knoten {id} liefert {liefert}"
                        ));
                    }
                }
                let id2 = id;
                edit(&d, &s, &k, "Ausgang setzen", move |doc| {
                    match kanal {
                        "basis" => doc.ausgaenge.basis = id2,
                        "metallisch" => doc.ausgaenge.metallisch = id2,
                        "rauh" => doc.ausgaenge.rauh = id2,
                        "emissiv" => doc.ausgaenge.emissiv = id2,
                        _ => unreachable!("Kanal wurde geprueft"),
                    }
                    Ok(json!({ "kanal": kanal, "knoten": id2 }))
                })
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::new(
                "material.eval",
                "Auswerten (Anfrage): 'kanal' basis|metallisch|rauh|emissiv \
                 oder weglassen — dann alle vier, geclamped auf [0, 1].",
                json!({ "typ": "object", "felder": { "kanal": { "typ": "string" } } }),
            ),
            move |args| {
                let doc = lock_doc(&d)?;
                match args.get("kanal").and_then(|v| v.as_str()) {
                    Some(kanal) => {
                        let wert = klemme(doc.kanal(kanal)?);
                        Ok(json!({ "kanal": kanal, "wert": wert }))
                    }
                    None => {
                        let a = doc.auswerten()?;
                        Ok(json!({
                            "basis": a.basis,
                            "metallisch": a.metallisch,
                            "rauh": a.rauh,
                            "emissiv": a.emissiv,
                        }))
                    }
                }
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "material.compile",
                "Zum WGSL-Variant kompilieren (Anfrage): deterministischer \
                 Programmtext; formelgleich zum CPU-Kern",
            ),
            move |_| {
                let text = lock_doc(&d)?.wgsl()?;
                let zeilen = text.lines().count();
                Ok(json!({ "wgsl": text, "zeilen": zeilen }))
            },
        );
    }
    {
        let (d, ws) = (doc.clone(), workspace.clone());
        seam.register(
            ToolSpec::new(
                "material.save",
                "Graph als JSON in den Workspace schreiben: 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = serde_json::to_string(&*lock_doc(&d)?)
                    .map_err(|err| format!("serialisieren: {err}"))?;
                std::fs::write(&pfad, text).map_err(|err| format!("schreiben: {err}"))?;
                Ok(json!({ "ok": true, "pfad": raw }))
            },
        );
    }
    {
        let (d, ws, s, k) = (doc.clone(), workspace.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "material.load",
                "Graph aus dem Workspace laden (ersetzt den Stand, undo-sicher): 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|err| format!("lesen: {err}"))?;
                let neuer: MaterialDoc =
                    serde_json::from_str(&text).map_err(|err| format!("Materialgraph: {err}"))?;
                let knoten = neuer.knoten.len();
                edit(&d, &s, &k, "Materialgraph laden", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "knoten": knoten }))
                })
            },
        );
    }
}

// ── Tests ────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    #[test]
    fn material_werkzeuge_sind_alle_da_und_audit_gruen() {
        let ctx = ctx();
        for name in [
            "material.get",
            "material.new",
            "material.demo",
            "material.validate",
            "material.node.add",
            "material.node.remove",
            "material.node.set",
            "material.link",
            "material.out",
            "material.eval",
            "material.compile",
            "material.save",
            "material.load",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("material")));
    }

    #[test]
    fn demo_rechnet_und_kompiliert_deterministisch() {
        let ctx = ctx();
        ctx.call("material.demo", json!({})).unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
        // CPU-Kern: mischung 0.85 + (1.0 - 0.85) * 0.35, exakt so gerechnet.
        let e = ctx.call("material.eval", json!({})).unwrap();
        let erwart = 0.85f32 + (1.0f32 - 0.85f32) * 0.35f32;
        assert_eq!(e["basis"][0], json!(erwart));
        // Glatt = 0.35 * 0.35 (MalZahl aus zweimal derselben Zahl).
        assert_eq!(e["rauh"], json!(0.35f32 * 0.35f32));
        // Unverknuepfte Ausgaenge liefern Defaults.
        assert_eq!(e["metallisch"], json!(0.0));
        assert_eq!(e["emissiv"], json!([0.0, 0.0, 0.0, 1.0]));
        // Kompilat: Goldzeilen, formelgleich, kein mix().
        let c = ctx.call("material.compile", json!({})).unwrap();
        let text = c["wgsl"].as_str().unwrap();
        assert!(
            text.contains(
                "let wgsl3: vec4<f32> = wgsl1 + (vec4<f32>(1.0, 1.0, 1.0, 1.0) - wgsl1) * wgsl2;"
            ),
            "{text}"
        );
        assert!(text.contains("let wgsl4: f32 = wgsl2 * wgsl2;"), "{text}");
        assert!(!text.contains("mix("), "Generator darf kein mix() nutzen");
        assert!(
            text.contains("fn material_graph() -> MaterialAus {"),
            "{text}"
        );
        // Determinismus: zweites Kompilat ist bytegleich.
        let c2 = ctx.call("material.compile", json!({})).unwrap();
        assert_eq!(c["wgsl"], c2["wgsl"]);
    }

    #[test]
    fn ausgabe_clamp_und_konstanten_edits() {
        let ctx = ctx();
        ctx.call("material.demo", json!({})).unwrap();
        // Ueberhohte Grundfarbe: ausgabe-seitig geclamped.
        ctx.call(
            "material.node.set",
            json!({ "knoten": 1, "farbe": [1.5, -0.2, 0.5, 1.0] }),
        )
        .unwrap();
        let e = ctx
            .call("material.eval", json!({ "kanal": "basis" }))
            .unwrap();
        // 1.5 + (1 - 1.5)*0.35 = 1.325 -> 1.0; -0.2 + 1.2*0.35 = 0.22.
        let wert = e["wert"].as_array().unwrap();
        assert_eq!(wert[0], json!(1.0));
        assert!((wert[1].as_f64().unwrap() - 0.22).abs() < 1e-5, "{e}");
        assert_eq!(wert[2], json!(0.5f32 + 0.5f32 * 0.35f32));
        // Kein Konstanten-Knoten: ehrliche Schranke.
        assert!(ctx
            .call("material.node.set", json!({ "knoten": 3, "wert": 1.0 }))
            .is_err());
    }

    #[test]
    fn pruefung_findet_zyklus_und_typfehler_ehrlich() {
        let ctx = ctx();
        ctx.call("material.new", json!({})).unwrap();
        let m1 = ctx
            .call("material.node.add", json!({ "art": "mischung" }))
            .unwrap();
        let m2 = ctx
            .call("material.node.add", json!({ "art": "mischung" }))
            .unwrap();
        let (a, b) = (&m1["knoten_id"], &m2["knoten_id"]);
        // Zyklus: m1.a <- m2, m2.a <- m1.
        ctx.call(
            "material.link",
            json!({ "knoten": a, "eingang": "a", "quelle": b }),
        )
        .unwrap();
        ctx.call(
            "material.link",
            json!({ "knoten": b, "eingang": "a", "quelle": a }),
        )
        .unwrap();
        ctx.call("material.out", json!({ "kanal": "basis", "knoten": a }))
            .unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(
            v["fehler"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f.as_str().unwrap().contains("Zyklus")),
            "{v}"
        );
        assert!(ctx.call("material.compile", json!({})).is_err());
        assert!(ctx
            .call("material.eval", json!({ "kanal": "basis" }))
            .is_err());
        // Typfehler: zahl in Farb-Eingang.
        ctx.call("material.link", json!({ "knoten": b, "eingang": "a" }))
            .unwrap();
        let z = ctx
            .call("material.node.add", json!({ "art": "zahl", "wert": 0.25 }))
            .unwrap();
        ctx.call(
            "material.link",
            json!({ "knoten": a, "eingang": "a", "quelle": z["knoten_id"] }),
        )
        .unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false), "{v}");
        assert!(
            v["fehler"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f.as_str().unwrap().contains("braucht Farbe")),
            "{v}"
        );
        // Direkte Typ-Abweisung beim Verketten (konstante: zahl in a).
        assert!(ctx
            .call(
                "material.link",
                json!({ "knoten": a, "eingang": "a",
                        "konstante": { "typ": "zahl", "wert": 0.5 } })
            )
            .is_err());
        // Reparieren: weisse Konstante in a -> Graph wird gueltig.
        ctx.call(
            "material.link",
            json!({ "knoten": a, "eingang": "a",
                    "konstante": { "typ": "farbe", "wert": [1.0, 1.0, 1.0, 1.0] } }),
        )
        .unwrap();
        let v = ctx.call("material.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
        assert!(ctx.call("material.compile", json!({})).is_ok());
    }

    #[test]
    fn graph_edits_sind_undo_sicher() {
        let ctx = ctx();
        ctx.call("material.demo", json!({})).unwrap();
        let h = |ctx: &EditorContext| {
            ctx.call("editor.history", json!({})).unwrap()["anzahl"]
                .as_u64()
                .unwrap()
        };
        let vorher = h(&ctx);
        let neu = ctx
            .call(
                "material.node.add",
                json!({ "art": "farbe", "farbe": [0.1, 0.2, 0.3, 1.0] }),
            )
            .unwrap();
        let id = &neu["knoten_id"];
        ctx.call(
            "material.link",
            json!({ "knoten": 3, "eingang": "b", "quelle": id }),
        )
        .unwrap();
        ctx.call("material.node.remove", json!({ "knoten": id }))
            .unwrap_err(); // noch verketet -> ehrliche Abweisung
        ctx.call(
            "material.link",
            json!({ "knoten": 3, "eingang": "b",
                    "konstante": { "typ": "farbe", "wert": [1.0, 1.0, 1.0, 1.0] } }),
        )
        .unwrap();
        ctx.call("material.node.remove", json!({ "knoten": id }))
            .unwrap();
        assert_eq!(h(&ctx), vorher + 4, "vier Historien-Schritte");
        // Anfrage und Pruefung schreiben keine Historie.
        ctx.call("material.validate", json!({})).unwrap();
        ctx.call("material.eval", json!({})).unwrap();
        ctx.call("material.compile", json!({})).unwrap();
        assert_eq!(h(&ctx), vorher + 4, "Anfragen bleiben sauber");
        // Undo ueberspringt zurueck bis unters Demo.
        for _ in 0..4 {
            ctx.call("editor.undo", json!({})).unwrap();
        }
        let g = ctx.call("material.get", json!({})).unwrap();
        assert_eq!(g["knoten"].as_array().unwrap().len(), 4);
    }

    #[test]
    fn speichern_und_laden_ist_verlustfrei() {
        let ctx = ctx();
        ctx.call("material.demo", json!({})).unwrap();
        ctx.call("material.node.add", json!({ "art": "mal_farbe" }))
            .unwrap();
        let vor = ctx.call("material.compile", json!({})).unwrap();
        let name = format!("material-test-{}.json", std::process::id());
        ctx.call("material.save", json!({ "path": &name })).unwrap();
        ctx.call("material.new", json!({})).unwrap();
        assert!(
            ctx.call("material.eval", json!({})).is_ok(),
            "Defaults bleiben auswertbar"
        );
        let out = ctx.call("material.load", json!({ "path": &name })).unwrap();
        assert_eq!(out["knoten"], json!(5));
        let nach = ctx.call("material.compile", json!({})).unwrap();
        assert_eq!(vor["wgsl"], nach["wgsl"], "verlustfreier Roundtrip");
        let pfad = ctx.workspace.resolve(&name).unwrap();
        let _ = std::fs::remove_file(&pfad);
    }
}
