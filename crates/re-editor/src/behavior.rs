//! Verhaltensgraph-Editor (M11 Breite, Box R): Endliche
//! Zustandsmaschinen als Dokument, ein deterministischer CPU-Auswerter
//! und Simulations-Werkzeuge ueber die Naht (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Verhalten-Panel knopft, ist als
//! `behavior.*`-Werkzeug adressierbar — Panel, Konsole und Agentin
//! nutzen denselben Weg durch die Registry. Strukturelle Editen
//! (Zustand/Uebergang/Aktion setzen, entfernen, Demo, Laden) laufen
//! durch den Historien-Stapel und sind undo-sicher; Zuruecksetzen,
//! Schreiten und Laufen sind Simulation und schreiben bewusst keinen
//! Historien-Eintrag.
//!
//! Der Auswerter ist reine CPU-Referenz (Paritaets-Doktrin): gleiche
//! Zahlen in Test, CI und Release-Bau, ohne Geraet oder Zufall. Die
//! Weltanbindung (Box U): `behavior.bind` heftet die Maschine an eine
//! reale Entity, `behavior.go` plant einen Pfad ueber das
//! Navigations-Raster, und `behavior.tick` schreitet die Maschine und
//! laeuft das naechste Pfadstueck — alles Simulation, nie Historie.
//! Ein Zustand kann die Laufrichtung auch selbst setzen: stehen die
//! Blackboard-Werte `ziel_x` und `ziel_z`, plant der Tick den Pfad von
//! allein.
//!
//! Sperr-Disziplin wie in [`crate::audio`] und [`crate::seq`]:
//! Dokument-Sperre immer frei, ehe Sim- oder Stapel-Sperre genommen
//! wird — die Reihenfolge bildet keinen Zyklus.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::nav::SharedNavDoc;
use crate::outliner::SharedWorld;
use crate::undo::{Command, CommandStack, SharedCommandStack};
use crate::workspace::Workspace;
use crate::{EditorState, SharedEditorState};
use re_core::transform::Transform;

/// Vergleich eines Blackboard-Werts gegen eine Konstante.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cmp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

impl Cmp {
    fn parse(s: &str) -> Result<Self, String> {
        match s {
            "lt" => Ok(Self::Lt),
            "le" => Ok(Self::Le),
            "gt" => Ok(Self::Gt),
            "ge" => Ok(Self::Ge),
            "eq" => Ok(Self::Eq),
            other => Err(format!("unbekannter Operator '{other}' (lt|le|gt|ge|eq)")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Lt => "lt",
            Self::Le => "le",
            Self::Gt => "gt",
            Self::Ge => "ge",
            Self::Eq => "eq",
        }
    }

    fn gilt(self, links: f64, rechts: f64) -> bool {
        match self {
            Self::Lt => links < rechts,
            Self::Le => links <= rechts,
            Self::Gt => links > rechts,
            Self::Ge => links >= rechts,
            Self::Eq => (links - rechts).abs() < f64::EPSILON,
        }
    }
}

/// Eine Wacht: liest einen Blackboard-Wert und vergleicht ihn.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bedingung {
    pub variable: String,
    pub op: Cmp,
    pub wert: f64,
}

/// Eine Wirkung beim Betreten eines Zustands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "aktion", rename_all = "lowercase")]
pub enum Wirkung {
    /// Blackboard-Wert fest setzen.
    Set { variable: String, wert: f64 },
    /// Blackboard-Wert erhoehen (Delta, darf negativ sein).
    Add { variable: String, delta: f64 },
    /// Token in die Spur schreiben (sichtbares Ereignis, kein Zustand).
    Emit { token: String },
}

/// Ein Uebergang: erste erfuellte Wacht schaltet um.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Uebergang {
    pub nach: String,
    pub bedingung: Bedingung,
}

/// Ein Zustand mit Wirkungen beim Betreten und Uebergaengen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zustand {
    pub name: String,
    pub beim_eintritt: Vec<Wirkung>,
    pub uebergaenge: Vec<Uebergang>,
}

/// Das Verhaltens-Dokument: rein datenhaltig, klonbar fuer Undo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BehaviorDoc {
    pub anfang: String,
    /// Deklarierte Blackboard-Werte mit ihren Anfangszahlen.
    pub variablen: BTreeMap<String, f64>,
    pub zustaende: Vec<Zustand>,
}

impl BehaviorDoc {
    fn find(&self, name: &str) -> Option<&Zustand> {
        self.zustaende.iter().find(|z| z.name == name)
    }

    fn find_mut(&mut self, name: &str) -> Option<&mut Zustand> {
        self.zustaende.iter_mut().find(|z| z.name == name)
    }

    /// Liste aller Zustandsnamen (Reihenfolge wie im Dokument).
    pub fn zustandsnamen(&self) -> Vec<String> {
        self.zustaende.iter().map(|z| z.name.clone()).collect()
    }

    /// Prüfbericht ohne zu aendern: anfang existiert, jedes Uebergangs-
    /// ziel existiert, jede gelesene Variable ist deklariert, keine
    /// doppelten Namen.
    pub fn pruefe(&self) -> Vec<String> {
        let mut probleme = Vec::new();
        let namen: Vec<&str> = self.zustaende.iter().map(|z| z.name.as_str()).collect();
        let mut gesehen: Vec<&str> = Vec::new();
        for n in &namen {
            if gesehen.contains(n) {
                probleme.push(format!("doppelter Zustandsname '{n}'"));
            }
            gesehen.push(n);
        }
        if self.anfang.is_empty() {
            probleme.push("kein Anfangszustand gesetzt".into());
        } else if self.find(&self.anfang).is_none() {
            probleme.push(format!("Anfangszustand '{}' existiert nicht", self.anfang));
        }
        for z in &self.zustaende {
            for ue in &z.uebergaenge {
                if self.find(&ue.nach).is_none() {
                    probleme.push(format!(
                        "Uebergang '{z}' -> '{}' zeigt auf fehlenden Zustand",
                        ue.nach,
                        z = z.name
                    ));
                }
                if !self.variablen.contains_key(&ue.bedingung.variable) {
                    probleme.push(format!(
                        "Wacht in '{z}' liest undeklarierte Variable '{}'",
                        ue.bedingung.variable,
                        z = z.name
                    ));
                }
            }
            for w in &z.beim_eintritt {
                let variable = match w {
                    Wirkung::Set { variable, .. } | Wirkung::Add { variable, .. } => {
                        Some(variable.clone())
                    }
                    Wirkung::Emit { .. } => None,
                };
                if let Some(v) = variable {
                    if !self.variablen.contains_key(&v) {
                        probleme.push(format!(
                            "Wirkung in '{z}' schreibt undeklarierte Variable '{v}'",
                            z = z.name
                        ));
                    }
                }
            }
        }
        probleme
    }
}

/// Der lebende Simulator: aktuelle Position, Blackboard, Spur, Takt —
/// und die Weltanbindung (Bounde Entity, Tempo, Restpfad). Das
/// Dokument bleibt davon unberuehrt — Simulation aendert nie Historie.
#[derive(Clone, Debug, Default)]
pub struct BehaviorSim {
    pub aktuell: Option<String>,
    pub werte: BTreeMap<String, f64>,
    pub spur: Vec<String>,
    pub takt: u64,
    /// Gebundene Welt-Entity (ihre ID); None = Maschine ohne Koerper.
    pub gebunden: Option<u32>,
    /// Laufgeschwindigkeit in Welteinheiten pro Sekunde (Tempo des
    /// gebundenen Koerpers).
    pub geschwindigkeit: f32,
    /// Verbleibender Pfad in Weltkoordinaten [x, z]; wird von vorn
    /// abgelaufen.
    pub pfad: Vec<[f32; 2]>,
}

/// Shared-Handles fuer Panel und Werkzeuge.
pub type SharedBehaviorDoc = Arc<Mutex<BehaviorDoc>>;
pub type SharedBehaviorSim = Arc<Mutex<BehaviorSim>>;

fn lock_doc(d: &SharedBehaviorDoc) -> Result<MutexGuard<'_, BehaviorDoc>, String> {
    d.lock()
        .map_err(|_| "Verhaltens-Sperre vergiftet".to_string())
}

fn lock_sim(s: &SharedBehaviorSim) -> Result<MutexGuard<'_, BehaviorSim>, String> {
    s.lock()
        .map_err(|_| "Simulator-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

// ── Auswerter (CPU-Referenz) ───────────────────────────────────────────

impl BehaviorSim {
    /// Dokument auf Anfang stellen: Position = anfang, Blackboard =
    /// deklarierte Werte, Eintrittswirkungen des Anfangs anwenden.
    fn setze_anfang(doc: &BehaviorDoc) -> BehaviorSim {
        let mut sim = BehaviorSim {
            aktuell: if doc.anfang.is_empty() {
                None
            } else {
                Some(doc.anfang.clone())
            },
            werte: doc.variablen.clone(),
            spur: Vec::new(),
            takt: 0,
            gebunden: None,
            geschwindigkeit: 0.0,
            pfad: Vec::new(),
        };
        if let Some(aktuell) = sim.aktuell.clone() {
            if let Some(z) = doc.find(&aktuell) {
                wirke(z.beim_eintritt.iter(), &mut sim);
            }
        }
        sim
    }

    /// Einen Takt schreiten: erste erfuellte Wacht des aktuellen
    /// Zustands schaltet um (und wendet dessen Eintrittswirkungen an).
    /// Ohne Treffer bleibt die Position stehen. Liefert (von, nach).
    fn schreite(doc: &BehaviorDoc, sim: &mut BehaviorSim) -> (Option<String>, String) {
        let von = sim.aktuell.clone();
        let nach_name = match &sim.aktuell {
            Some(aktuell) => match doc.find(aktuell) {
                Some(z) => z
                    .uebergaenge
                    .iter()
                    .find(|ue| {
                        let links = sim
                            .werte
                            .get(&ue.bedingung.variable)
                            .copied()
                            .unwrap_or(0.0);
                        ue.bedingung.op.gilt(links, ue.bedingung.wert)
                    })
                    .map(|ue| ue.nach.clone()),
                None => None,
            },
            None => None,
        };
        match nach_name {
            Some(nach) => {
                if let Some(z) = doc.find(&nach) {
                    wirke(z.beim_eintritt.iter(), sim);
                }
                sim.aktuell = Some(nach.clone());
                sim.takt += 1;
                sim.spur
                    .push(format!("{} -> {}", von.clone().unwrap_or_default(), nach));
                (von, nach)
            }
            None => {
                sim.takt += 1;
                (von.clone(), von.unwrap_or_default())
            }
        }
    }
}

// ── Weltanbindung (Box U) ──────────────────────────────────────────────

/// Position einer Entity in der XZ-Ebene; `None` wenn sie fehlt oder
/// keine Transform hat.
fn welt_position(welt: &SharedWorld, id: u32) -> Option<[f32; 2]> {
    let w = welt.lock().ok()?;
    let e = w.entities().into_iter().find(|e| e.index() == id)?;
    let tf = w.get::<Transform>(e)?;
    Some([tf.translation[0], tf.translation[2]])
}

/// Eine gebundene Entity um `weg` Welteinheiten auf dem Pfad
/// vorwaerts bewegen und die neue XZ-Position in ihre Transform
/// schreiben. Liefert die neue Position oder `None` (Entity fehlt).
fn vorwaertslaufen(welt: &SharedWorld, sim: &mut BehaviorSim, strecke: f32) -> Option<[f32; 2]> {
    let id = sim.gebunden?;
    let start = welt_position(welt, id)?;
    let mut pos = start;
    let mut rest = strecke.max(0.0);
    while rest > 0.0 {
        let Some(&ziel) = sim.pfad.first() else {
            break;
        };
        let dx = ziel[0] - pos[0];
        let dz = ziel[1] - pos[1];
        let d = (dx * dx + dz * dz).sqrt();
        if d <= rest || d <= 1e-6 {
            pos = ziel;
            rest -= d;
            sim.pfad.remove(0);
        } else {
            pos = [pos[0] + dx / d * rest, pos[1] + dz / d * rest];
            rest = 0.0;
        }
    }
    {
        let mut w = welt.lock().ok()?;
        let e = w.entities().into_iter().find(|e| e.index() == id)?;
        let tf = w.get_mut::<Transform>(e)?;
        tf.translation[0] = pos[0];
        tf.translation[2] = pos[1];
    }
    Some(pos)
}

/// Eintrittswirkungen auf das Blackboard/Spur anwenden.
fn wirke<'a, I: Iterator<Item = &'a Wirkung>>(wirkungen: I, sim: &mut BehaviorSim) {
    for w in wirkungen {
        match w {
            Wirkung::Set { variable, wert } => {
                sim.werte.insert(variable.clone(), *wert);
            }
            Wirkung::Add { variable, delta } => {
                let alt = sim.werte.get(variable).copied().unwrap_or(0.0);
                sim.werte.insert(variable.clone(), alt + delta);
            }
            Wirkung::Emit { token } => {
                sim.spur.push(format!("emit {token}"));
            }
        }
    }
}

// ── Undo-Befehl ────────────────────────────────────────────────────────

/// Dokument von `vorher` auf `nachher` setzen (und zurueck).
pub struct BehaviorEditCommand {
    doc: SharedBehaviorDoc,
    vorher: Box<BehaviorDoc>,
    nachher: Box<BehaviorDoc>,
    beschreibung: String,
}

impl Command<EditorState> for BehaviorEditCommand {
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

// ── Plugin und Werkzeuge ───────────────────────────────────────────────

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn behavior_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-behavior-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "behavior.".into(),
        summary: "Verhaltensgraph-Editor: Zustandsmaschinen, Blackboard, \
                  deterministischer CPU-Simulator"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `behavior.*`-Werkzeuge und das
/// Verhalten-Panel ueber die Naht.
pub struct BehaviorPlugin {
    desc: PluginDescriptor,
    doc: SharedBehaviorDoc,
    sim: SharedBehaviorSim,
    workspace: Arc<Workspace>,
    world: SharedWorld,
    nav: SharedNavDoc,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
}

impl BehaviorPlugin {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        doc: SharedBehaviorDoc,
        sim: SharedBehaviorSim,
        workspace: Arc<Workspace>,
        world: SharedWorld,
        nav: SharedNavDoc,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: behavior_descriptor(),
            doc,
            sim,
            workspace,
            world,
            nav,
            state,
            stack,
        }
    }
}

impl EnginePlugin for BehaviorPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_behavior_tools(
            &mut seam,
            self.doc.clone(),
            self.sim.clone(),
            self.workspace.clone(),
            self.world.clone(),
            self.nav.clone(),
            self.state.clone(),
            self.stack.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "behavior".into(),
                title: "Verhalten".into(),
                capabilities: vec![
                    "behavior.get".into(),
                    "behavior.demo".into(),
                    "behavior.step".into(),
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
    doc: &SharedBehaviorDoc,
    state: &SharedEditorState,
    stack: &SharedCommandStack<EditorState>,
    beschreibung: &str,
    was: impl FnOnce(&mut BehaviorDoc) -> Result<Value, String>,
) -> Result<Value, String> {
    let vorher = lock_doc(doc)?.clone();
    let mut nachher = vorher.clone();
    let ergebnis = was(&mut nachher)?;
    execute(
        stack,
        state,
        BehaviorEditCommand {
            doc: doc.clone(),
            vorher: Box::new(vorher),
            nachher: Box::new(nachher),
            beschreibung: beschreibung.into(),
        },
    )?;
    Ok(ergebnis)
}

/// Demo-Dokument fuer Panel-Knopf und Tests: eine Wache, die zwischen
/// Ruh'n und Alarm haengt und zaehlt.
fn demo_doc() -> BehaviorDoc {
    let mut variablen = BTreeMap::new();
    variablen.insert("laerm".to_string(), 0.0);
    BehaviorDoc {
        anfang: "ruhig".into(),
        variablen,
        zustaende: vec![
            Zustand {
                name: "ruhig".into(),
                beim_eintritt: vec![Wirkung::Emit {
                    token: "huschen".into(),
                }],
                uebergaenge: vec![Uebergang {
                    nach: "alarm".into(),
                    bedingung: Bedingung {
                        variable: "laerm".into(),
                        op: Cmp::Ge,
                        wert: 3.0,
                    },
                }],
            },
            Zustand {
                name: "alarm".into(),
                beim_eintritt: vec![Wirkung::Emit {
                    token: "aCHtung".into(),
                }],
                uebergaenge: vec![Uebergang {
                    nach: "ruhig".into(),
                    bedingung: Bedingung {
                        variable: "laerm".into(),
                        op: Cmp::Le,
                        wert: 0.5,
                    },
                }],
            },
        ],
    }
}

/// Haengt die Verhaltens-Werkzeuge an die Naht.
#[allow(clippy::too_many_arguments)]
pub fn register_behavior_tools(
    seam: &mut Seam,
    doc: SharedBehaviorDoc,
    sim: SharedBehaviorSim,
    workspace: Arc<Workspace>,
    world: SharedWorld,
    nav: SharedNavDoc,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
) {
    {
        let (d, s, w) = (doc.clone(), sim.clone(), world.clone());
        seam.register(
            ToolSpec::simple(
                "behavior.get",
                "Zustaende, Uebergaege, Blackboard, Position, Simulation und Weltanbindung",
            ),
            move |_| {
                let zusammenfassung = {
                    let doc = lock_doc(&d)?;
                    json!({
                        "anfang": doc.anfang,
                        "variablen": doc.variablen,
                        "zustaende": doc.zustaende.iter().map(|z| json!({
                            "name": z.name,
                            "eintritt": z.beim_eintritt.iter().map(wirkung_text).collect::<Vec<_>>(),
                            "uebergaenge": z.uebergaenge.iter().map(|ue| json!({
                                "nach": ue.nach,
                                "wacht": format!("{} {} {}", ue.bedingung.variable, ue.bedingung.op.as_str(), ue.bedingung.wert),
                            })).collect::<Vec<_>>(),
                        })).collect::<Vec<_>>(),
                    })
                };
                let sim = lock_sim(&s)?;
                let position = sim.gebunden.and_then(|id| welt_position(&w, id));
                Ok(json!({
                    "anfang": zusammenfassung["anfang"],
                    "variablen": zusammenfassung["variablen"],
                    "zustaende": zusammenfassung["zustaende"],
                    "aktuell": sim.aktuell,
                    "werte": sim.werte,
                    "takt": sim.takt,
                    "gebunden": sim.gebunden,
                    "geschwindigkeit": sim.geschwindigkeit,
                    "pfad_punkte": sim.pfad.len(),
                    "position": position,
                    "spur": sim.spur.iter().rev().take(6).rev().cloned().collect::<Vec<_>>(),
                }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "behavior.state.add",
                "Zustand anlegen: 'name' ('anfang': true setzt ihn als Start)",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "anfang": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let name = zustand_name(&args)?;
                let anfang = args
                    .get("anfang")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let innen = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Zustand '{name}' anlegen"),
                    move |doc| {
                        if doc.find(&innen).is_some() {
                            return Err(format!("Zustand '{innen}' existiert schon"));
                        }
                        doc.zustaende.push(Zustand {
                            name: innen.clone(),
                            beim_eintritt: Vec::new(),
                            uebergaenge: Vec::new(),
                        });
                        if anfang || doc.anfang.is_empty() {
                            doc.anfang = innen.clone();
                        }
                        Ok(json!({ "zustand": innen, "anfang": doc.anfang }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "behavior.state.remove",
                "Zustand entfernen (auch eingehende Uebergaege)",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = zustand_name(&args)?;
                let innen = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Zustand '{name}' entfernen"),
                    move |doc| {
                        let i = doc
                            .zustaende
                            .iter()
                            .position(|z| z.name == innen)
                            .ok_or_else(|| format!("Zustand '{innen}' existiert nicht"))?;
                        doc.zustaende.remove(i);
                        for z in &mut doc.zustaende {
                            z.uebergaenge.retain(|ue| ue.nach != innen);
                        }
                        if doc.anfang == innen {
                            doc.anfang = String::new();
                        }
                        Ok(json!({ "entfernt": innen }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "behavior.action.add",
                "Eintrittswirkung an 'zustand': 'aktion' (set|add|emit) plus 'variable'/'wert'|'delta' oder 'token'",
                json!({ "typ": "object", "felder": {
                    "zustand": { "typ": "string" },
                    "aktion": { "typ": "string" },
                    "variable": { "typ": "string" },
                    "wert": { "typ": "number" },
                    "delta": { "typ": "number" },
                    "token": { "typ": "string" }
                } }),
            ),
            move |args| {
                let zustand = zustand_name_field(&args, "zustand")?;
                let aktion = args
                    .get("aktion")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'aktion' fehlt")?;
                let wirkung = match aktion {
                    "set" => Wirkung::Set {
                        variable: feld_string(&args, "variable")?,
                        wert: args.get("wert").and_then(|v| v.as_f64()).ok_or("Parameter 'wert' fehlt")?,
                    },
                    "add" => Wirkung::Add {
                        variable: feld_string(&args, "variable")?,
                        delta: args.get("delta").and_then(|v| v.as_f64()).ok_or("Parameter 'delta' fehlt")?,
                    },
                    "emit" => Wirkung::Emit {
                        token: feld_string(&args, "token")?,
                    },
                    other => {
                        return Err(format!("unbekannte Aktion '{other}' (set|add|emit)"));
                    }
                };
                let text = wirkung_text(&wirkung);
                let innen = zustand.clone();
                edit(&d, &st, &k, &format!("Wirkung in '{zustand}'"), move |doc| {
                    let z = doc
                        .find_mut(&innen)
                        .ok_or_else(|| format!("Zustand '{innen}' existiert nicht"))?;
                    z.beim_eintritt.push(wirkung);
                    Ok(json!({ "zustand": innen, "wirkung": text }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "behavior.transition.add",
                "Uebergang von 'von' nach 'nach', Wacht: 'variable' 'op' (lt|le|gt|ge|eq) 'wert'",
                json!({ "typ": "object", "felder": {
                    "von": { "typ": "string" },
                    "nach": { "typ": "string" },
                    "variable": { "typ": "string" },
                    "op": { "typ": "string" },
                    "wert": { "typ": "number" }
                } }),
            ),
            move |args| {
                let von = zustand_name_field(&args, "von")?;
                let nach = zustand_name_field(&args, "nach")?;
                let variable = feld_string(&args, "variable")?;
                let op = Cmp::parse(
                    args.get("op")
                        .and_then(|v| v.as_str())
                        .ok_or("Parameter 'op' fehlt")?,
                )?;
                let wert = args
                    .get("wert")
                    .and_then(|v| v.as_f64())
                    .ok_or("Parameter 'wert' fehlt")?;
                let ue = Uebergang {
                    nach: nach.clone(),
                    bedingung: Bedingung { variable, op, wert },
                };
                let innen_v = von.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Uebergang '{von}' -> '{nach}'"),
                    move |doc| {
                        let z = doc
                            .find_mut(&innen_v)
                            .ok_or_else(|| format!("Zustand '{innen_v}' existiert nicht"))?;
                        z.uebergaenge.push(ue);
                        Ok(json!({ "von": innen_v, "nach": nach }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "behavior.transition.remove",
                "Uebergang von 'von' nach 'nach' entfernen (erster Treffer)",
                json!({ "typ": "object", "felder": {
                    "von": { "typ": "string" },
                    "nach": { "typ": "string" }
                } }),
            ),
            move |args| {
                let von = zustand_name_field(&args, "von")?;
                let nach = zustand_name_field(&args, "nach")?;
                let innen_v = von.clone();
                let innen_n = nach.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Uebergang '{von}' -> '{nach}'"),
                    move |doc| {
                        let z = doc
                            .find_mut(&innen_v)
                            .ok_or_else(|| format!("Zustand '{innen_v}' existiert nicht"))?;
                        let i = z
                            .uebergaenge
                            .iter()
                            .position(|ue| ue.nach == innen_n)
                            .ok_or_else(|| format!("kein Uebergang '{innen_v}' -> '{innen_n}'"))?;
                        z.uebergaenge.remove(i);
                        Ok(json!({ "von": innen_v, "nach": innen_n, "entfernt": true }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "behavior.var.set",
                "Blackboard-Wert deklarieren: 'name', 'wert'",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "wert": { "typ": "number" }
                } }),
            ),
            move |args| {
                let name = feld_string(&args, "name")?;
                let wert = args
                    .get("wert")
                    .and_then(|v| v.as_f64())
                    .ok_or("Parameter 'wert' fehlt")?;
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Variable '{name}' deklarieren"),
                    move |doc| {
                        doc.variablen.insert(name.clone(), wert);
                        Ok(json!({ "variable": name, "wert": wert }))
                    },
                )
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "behavior.validate",
                "Dokument pruefen (Anfang, Uebergaenge, Variablen) — aendert nichts",
            ),
            move |_| {
                let probleme = lock_doc(&d)?.pruefe();
                Ok(json!({ "ok": probleme.is_empty(), "probleme": probleme }))
            },
        );
    }
    {
        let (d, s) = (doc.clone(), sim.clone());
        seam.register(
            ToolSpec::simple(
                "behavior.reset",
                "Simulation auf Anfang stellen (kein Historien-Eintrag)",
            ),
            move |_| {
                let doc = lock_doc(&d)?;
                let neu = BehaviorSim::setze_anfang(&doc);
                let aktuell = neu.aktuell.clone();
                drop(doc);
                *lock_sim(&s)? = neu;
                Ok(json!({ "aktuell": aktuell, "takt": 0 }))
            },
        );
    }
    {
        let (d, s) = (doc.clone(), sim.clone());
        seam.register(
            ToolSpec::simple(
                "behavior.step",
                "Einen Takt schreiten (Simulation, kein Historien-Eintrag)",
            ),
            move |_| {
                // Regeln klonen und Dokument-Sperre frei geben, ehe die
                // Simulator-Sperre genommen wird (feste Sperrreihenfolge).
                let regeln = lock_doc(&d)?.clone();
                let mut sim = lock_sim(&s)?;
                if sim.aktuell.is_none() {
                    *sim = BehaviorSim::setze_anfang(&regeln);
                }
                let (von, nach) = BehaviorSim::schreite(&regeln, &mut sim);
                Ok(json!({ "von": von, "nach": nach, "takt": sim.takt }))
            },
        );
    }
    {
        let (d, s) = (doc.clone(), sim.clone());
        seam.register(
            ToolSpec::new(
                "behavior.run",
                "Simulation 'ticks' (1..=1000) Takte laufen lassen (kein Historien-Eintrag)",
                json!({ "typ": "object", "felder": { "ticks": { "typ": "integer" } } }),
            ),
            move |args| {
                let ticks = args
                    .get("ticks")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'ticks' fehlt")?;
                let ticks = ticks.clamp(1, 1000);
                let regeln = lock_doc(&d)?.clone();
                let mut sim = lock_sim(&s)?;
                if sim.aktuell.is_none() {
                    *sim = BehaviorSim::setze_anfang(&regeln);
                }
                for _ in 0..ticks {
                    let (_, nach) = BehaviorSim::schreite(&regeln, &mut sim);
                    // Endlos-Schutz: bleibender Stillstand frueh melden.
                    if nach.is_empty() {
                        break;
                    }
                }
                Ok(json!({
                    "aktuell": sim.aktuell,
                    "takt": sim.takt,
                    "werte": sim.werte,
                    "spur": sim.spur.iter().rev().take(8).rev().cloned().collect::<Vec<_>>(),
                }))
            },
        );
    }
    // ── Weltanbindung (Box U): bind / go / tick ────────────────────────
    {
        let (s, w) = (sim.clone(), world.clone());
        seam.register(
            ToolSpec::new(
                "behavior.bind",
                "Maschine an eine Welt-Entity heften: 'entity' (ID, sonst die erste mit \
                 Transform), 'geschwindigkeit' (Einheiten/Sekunde, Standard 2). Kein \
                 Historien-Eintrag.",
                json!({ "typ": "object", "felder": {
                    "entity": { "typ": "integer" },
                    "geschwindigkeit": { "typ": "number" }
                } }),
            ),
            move |args| {
                let tempo = args
                    .get("geschwindigkeit")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(2.0) as f32;
                if !(tempo.is_finite() && tempo > 0.0 && tempo <= 1000.0) {
                    return Err("geschwindigkeit muss in (0, 1000] liegen".into());
                }
                let id = match args.get("entity").and_then(|v| v.as_u64()) {
                    Some(g) => g as u32,
                    None => {
                        let welt = w.lock().map_err(|_| "Welt-Sperre vergiftet".to_string())?;
                        welt.entities()
                            .into_iter()
                            .find_map(|e| welt.get::<Transform>(e).map(|_| e.index()))
                            .ok_or("keine Entity mit Transform in der Welt")?
                    }
                };
                let position = welt_position(&w, id).ok_or("Entity fehlt oder ohne Transform")?;
                let mut sim = lock_sim(&s)?;
                sim.gebunden = Some(id);
                sim.geschwindigkeit = tempo;
                sim.pfad.clear();
                Ok(json!({ "gebunden": id, "geschwindigkeit": tempo, "position": position }))
            },
        );
    }
    {
        let (s, w, nv) = (sim.clone(), world.clone(), nav.clone());
        seam.register(
            ToolSpec::new(
                "behavior.go",
                "Pfad zum Ziel planen: 'ziel' [x, z]. Braucht ein Navigations-Raster \
                 (nav.demo o. a.) und eine gebundene Entity. Kein Historien-Eintrag.",
                json!({ "typ": "object", "felder": { "ziel": { "typ": "array" } } }),
            ),
            move |args| {
                let arr = args
                    .get("ziel")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 2)
                    .ok_or("Parameter 'ziel' fehlt (erwartet [x, z])")?;
                let zx = arr[0].as_f64().ok_or("'ziel'[0] keine Zahl")? as f32;
                let zz = arr[1].as_f64().ok_or("'ziel'[1] keine Zahl")? as f32;
                let (id, start) = {
                    let sim = lock_sim(&s)?;
                    let id = sim
                        .gebunden
                        .ok_or("keine Entity gebunden (erst behavior.bind)")?;
                    let pos = welt_position(&w, id).ok_or("gebundene Entity fehlt")?;
                    (id, pos)
                };
                let grid = {
                    let n = nv.lock().map_err(|_| "Nav-Sperre vergiftet".to_string())?;
                    n.grid()
                };
                if grid.columns == 0 || grid.rows == 0 {
                    return Err("kein Navigations-Raster — erst nav.new oder nav.demo".into());
                }
                let pfad = grid
                    .find_path(start, [zx, zz])
                    .ok_or("kein Pfad zum Ziel (blockiert oder ausserhalb)")?;
                let n = pfad.len();
                lock_sim(&s)?.pfad = pfad;
                Ok(json!({ "gebunden": id, "pfad_punkte": n, "von": start, "ziel": [zx, zz] }))
            },
        );
    }
    {
        let (d, s, w, nv) = (doc.clone(), sim.clone(), world.clone(), nav.clone());
        seam.register(
            ToolSpec::new(
                "behavior.tick",
                "Ein Simulationsschritt: Zustandsschritt (wie step) plus den gebundenen \
                 Koerper ein Stueck entlang des Pfads bewegen. 'dt' Sekunden (Standard \
                 0,1). Stehen 'ziel_x'/'ziel_z' im Blackboard und ist der Pfad leer, wird \
                 neu geplant. Kein Historien-Eintrag.",
                json!({ "typ": "object", "felder": { "dt": { "typ": "number" } } }),
            ),
            move |args| {
                let dt = args.get("dt").and_then(|v| v.as_f64()).unwrap_or(0.1) as f32;
                if !(dt.is_finite() && dt > 0.0 && dt <= 10.0) {
                    return Err("dt muss in (0, 10] liegen".into());
                }
                let regeln = lock_doc(&d)?.clone();
                // 1) Zustandsschritt (wie step).
                {
                    let mut sim = lock_sim(&s)?;
                    if sim.aktuell.is_none() {
                        *sim = BehaviorSim::setze_anfang(&regeln);
                    }
                    BehaviorSim::schreite(&regeln, &mut sim);
                }
                // 2) Ziel aus dem Blackboard: neu planen, wenn Pfad leer.
                let plan = {
                    let sim = lock_sim(&s)?;
                    match (
                        sim.gebunden,
                        sim.pfad.is_empty(),
                        sim.werte.get("ziel_x"),
                        sim.werte.get("ziel_z"),
                    ) {
                        (Some(id), true, Some(x), Some(z)) => Some((id, [*x as f32, *z as f32])),
                        _ => None,
                    }
                };
                if let Some((id, ziel)) = plan {
                    if let Some(start) = welt_position(&w, id) {
                        let grid = {
                            let n = nv.lock().map_err(|_| "Nav-Sperre vergiftet".to_string())?;
                            n.grid()
                        };
                        if let Some(pfad) = grid.find_path(start, ziel) {
                            lock_sim(&s)?.pfad = pfad;
                        }
                    }
                }
                // 3) Koerper entlang des Pfads bewegen.
                let mut position = None;
                {
                    let mut sim = lock_sim(&s)?;
                    if sim.gebunden.is_some() {
                        let strecke = sim.geschwindigkeit * dt;
                        position = vorwaertslaufen(&w, &mut sim, strecke);
                    }
                }
                let sim = lock_sim(&s)?;
                Ok(json!({
                    "aktuell": sim.aktuell,
                    "takt": sim.takt,
                    "gebunden": sim.gebunden,
                    "pfad_punkte": sim.pfad.len(),
                    "position": position,
                }))
            },
        );
    }
    {
        let (d, s, st, k) = (doc.clone(), sim.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple(
                "behavior.demo",
                "Beispiel-Zustandsmaschine einsetzen (Demo-Knopf)",
            ),
            move |_| {
                let neuer = demo_doc();
                let zustaende = neuer.zustaende.len();
                edit(&d, &st, &k, "Demo-Verhalten einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                let sim = BehaviorSim::setze_anfang(&*lock_doc(&d)?);
                *lock_sim(&s)? = sim;
                Ok(json!({ "zustaende": zustaende }))
            },
        );
    }
    {
        let d = doc.clone();
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "behavior.save",
                "Verhaltens-Dokument als JSON in den Workspace schreiben: 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = serde_json::to_string_pretty(&*lock_doc(&d)?)
                    .map_err(|err| format!("serialisieren: {err}"))?;
                std::fs::write(&pfad, text).map_err(|err| format!("schreiben: {err}"))?;
                Ok(json!({ "ok": true, "pfad": raw }))
            },
        );
    }
    {
        let (d, s, st, k) = (doc.clone(), sim.clone(), state.clone(), stack.clone());
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "behavior.load",
                "Verhaltens-Dokument aus dem Workspace laden (ersetzt den Stand, undo-sicher): 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|err| format!("lesen: {err}"))?;
                let neuer: BehaviorDoc =
                    serde_json::from_str(&text).map_err(|err| format!("parsen: {err}"))?;
                let zustaende = neuer.zustaende.len();
                edit(&d, &st, &k, "Verhaltens-Dokument laden", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                let sim = BehaviorSim::setze_anfang(&*lock_doc(&d)?);
                *lock_sim(&s)? = sim;
                Ok(json!({ "zustaende": zustaende }))
            },
        );
    }
}

// ── kleine Helfer ──────────────────────────────────────────────────────

fn wirkung_text(w: &Wirkung) -> String {
    match w {
        Wirkung::Set { variable, wert } => format!("set {variable} = {wert}"),
        Wirkung::Add { variable, delta } => format!("add {variable} += {delta}"),
        Wirkung::Emit { token } => format!("emit {token}"),
    }
}

fn feld_string(args: &Value, feld: &str) -> Result<String, String> {
    args.get(feld)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .ok_or_else(|| format!("Parameter '{feld}' fehlt"))
}

fn zustand_name(args: &Value) -> Result<String, String> {
    feld_string(args, "name")
}

fn zustand_name_field(args: &Value, feld: &str) -> Result<String, String> {
    feld_string(args, feld)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    fn zustaende(ctx: &EditorContext) -> usize {
        ctx.call("behavior.get", json!({})).unwrap()["zustaende"]
            .as_array()
            .unwrap()
            .len()
    }

    #[test]
    fn behavior_werkzeuge_sind_alle_da_und_audit_gruen() {
        let ctx = ctx();
        for name in [
            "behavior.get",
            "behavior.state.add",
            "behavior.state.remove",
            "behavior.action.add",
            "behavior.transition.add",
            "behavior.transition.remove",
            "behavior.var.set",
            "behavior.validate",
            "behavior.reset",
            "behavior.step",
            "behavior.run",
            "behavior.demo",
            "behavior.save",
            "behavior.load",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("behavior")));
    }

    #[test]
    fn validierung_fehlt_nach_anfang_und_ziel() {
        let ctx = ctx();
        // Leeres Dokument: kein Anfang.
        let v = ctx.call("behavior.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(v["probleme"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap().contains("Anfang")));
        // Anfang + Zustand mit Uebergang ins Leere.
        ctx.call("behavior.state.add", json!({ "name": "a", "anfang": true }))
            .unwrap();
        ctx.call(
            "behavior.transition.add",
            json!({ "von": "a", "nach": "geist", "variable": "x", "op": "gt", "wert": 0.0 }),
        )
        .unwrap();
        ctx.call("behavior.var.set", json!({ "name": "x", "wert": 1.0 }))
            .unwrap();
        let v = ctx.call("behavior.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(v["probleme"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap().contains("fehlenden Zustand")));
        // Validierung selbst schrieb keine Historie: zaehle nur die Edits.
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(3), "{hist}");
    }

    #[test]
    fn editen_ist_undo_sicher() {
        let ctx = ctx();
        ctx.call("behavior.demo", json!({})).unwrap();
        assert_eq!(zustaende(&ctx), 2);
        ctx.call("behavior.state.add", json!({ "name": "wachen" }))
            .unwrap();
        assert_eq!(zustaende(&ctx), 3);
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(zustaende(&ctx), 2);
        ctx.call("editor.redo", json!({})).unwrap();
        assert_eq!(zustaende(&ctx), 3);
        // Zweimal zurueck: erst state.add (->2), dann demo (->leeres Dokument).
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(zustaende(&ctx), 2);
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(zustaende(&ctx), 0);
    }

    #[test]
    fn simulation_haengt_deterministisch_zwischen_zustaenden() {
        let ctx = ctx();
        ctx.call("behavior.demo", json!({})).unwrap();
        // Start: ruhig (Laerm 0). Ein Schritt ohne erfuellte Wacht bleibt.
        ctx.call("behavior.reset", json!({})).unwrap();
        let s = ctx.call("behavior.step", json!({})).unwrap();
        assert_eq!(s["nach"], json!("ruhig"));
        // Eintrittswirkung erhoellt Laerm fest auf 5 -> schaltet auf alarm.
        ctx.call(
            "behavior.action.add",
            json!({ "zustand": "ruhig", "aktion": "set", "variable": "laerm", "wert": 5.0 }),
        )
        .unwrap();
        ctx.call("behavior.reset", json!({})).unwrap();
        let s = ctx.call("behavior.step", json!({})).unwrap();
        assert_eq!(s["nach"], json!("alarm"), "{s}");
        // Determinismus: zwei gleich vorbereitete Laeufe sind identisch.
        ctx.call("behavior.reset", json!({})).unwrap();
        let a = ctx.call("behavior.run", json!({ "ticks": 6 })).unwrap();
        ctx.call("behavior.reset", json!({})).unwrap();
        let b = ctx.call("behavior.run", json!({ "ticks": 6 })).unwrap();
        assert_eq!(a["takt"], b["takt"]);
        assert_eq!(a["aktuell"], b["aktuell"]);
        assert_eq!(a["spur"], b["spur"]);
        assert_eq!(a["takt"], json!(6), "{a}");
        // Simulation schrieb nie Historie (nur demo + action.add = 2).
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(2), "{hist}");
    }

    #[test]
    fn entfernen_ueberschneidet_eingehende_uebergaenge() {
        let ctx = ctx();
        ctx.call("behavior.demo", json!({})).unwrap();
        ctx.call("behavior.state.remove", json!({ "name": "alarm" }))
            .unwrap();
        let get = ctx.call("behavior.get", json!({})).unwrap();
        let ruhig = get["zustaende"]
            .as_array()
            .unwrap()
            .iter()
            .find(|z| z["name"] == json!("ruhig"))
            .unwrap();
        assert!(ruhig["uebergaenge"].as_array().unwrap().is_empty(), "{get}");
    }

    #[test]
    fn speichern_und_laden_ist_verlustfrei() {
        let ctx = ctx();
        ctx.call("behavior.demo", json!({})).unwrap();
        let name = format!("behavior-test-{}.json", std::process::id());
        ctx.call("behavior.save", json!({ "path": &name })).unwrap();
        ctx.call("behavior.state.remove", json!({ "name": "ruhig" }))
            .unwrap();
        assert_eq!(zustaende(&ctx), 1);
        let out = ctx.call("behavior.load", json!({ "path": &name })).unwrap();
        assert_eq!(out["zustaende"], json!(2));
        // Nach dem Laden ist der Simulator am Anfang.
        let get = ctx.call("behavior.get", json!({})).unwrap();
        assert_eq!(get["aktuell"], json!("ruhig"));
        let pfad = ctx.workspace.resolve(&name).unwrap();
        let _ = std::fs::remove_file(&pfad);
    }

    fn weltmit(ctx: &EditorContext, x: f32, z: f32) -> u32 {
        let mut w = ctx.world.lock().unwrap();
        let e = w.spawn();
        w.insert(
            e,
            Transform {
                translation: [x, 0.0, z],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [1.0, 1.0, 1.0],
            },
        );
        e.index()
    }

    #[test]
    fn bind_go_tick_bewegt_entity_durch_die_welt() {
        let ctx = ctx();
        let id = weltmit(&ctx, 2.0, 2.0);
        ctx.call("behavior.demo", json!({})).unwrap();
        ctx.call("nav.demo", json!({})).unwrap();
        let b = ctx
            .call(
                "behavior.bind",
                json!({ "entity": id, "geschwindigkeit": 100.0 }),
            )
            .unwrap();
        assert_eq!(b["gebunden"], json!(id));
        assert_eq!(b["position"], json!([2.0, 2.0]));
        let g = ctx
            .call("behavior.go", json!({ "ziel": [20.0, 20.0] }))
            .unwrap();
        assert!(g["pfad_punkte"].as_u64().unwrap() > 0, "{g}");
        // Ein grosser Takt laeuft den ganzen Pfad ab (Weegl < 100).
        let t = ctx.call("behavior.tick", json!({ "dt": 1.0 })).unwrap();
        assert_eq!(t["pfad_punkte"], json!(0), "{t}");
        let pos = t["position"].as_array().unwrap();
        assert!(
            pos[0].as_f64().unwrap() > 15.0 && pos[1].as_f64().unwrap() > 15.0,
            "{t}"
        );
        // Die Entity-Transform wurde wirklich fortgeschritten.
        let get = ctx.call("behavior.get", json!({})).unwrap();
        let p = get["position"].as_array().unwrap();
        assert_eq!(p[0], pos[0]);
    }

    #[test]
    fn zustand_treibt_laufrichtung_ueber_blackboard() {
        let ctx = ctx();
        let id = weltmit(&ctx, 3.0, 3.0);
        ctx.call("behavior.demo", json!({})).unwrap();
        ctx.call("nav.demo", json!({})).unwrap();
        ctx.call(
            "behavior.bind",
            json!({ "entity": id, "geschwindigkeit": 100.0 }),
        )
        .unwrap();
        // Kein explizites go: ein Takt plant allein, wenn ziel_x/ziel_z im
        // Blackboard stehen und der Pfad leer ist. Diese Werte sind im
        // Demo-Programm nicht deklariert — wir setzen sie direkt am
        // Simulator, um den Kern der Weltanbindung zu pruefen.
        {
            let mut s = ctx.behavior_sim.lock().unwrap();
            s.werte.insert("ziel_x".to_string(), 18.0);
            s.werte.insert("ziel_z".to_string(), 16.0);
        }
        let t = ctx.call("behavior.tick", json!({ "dt": 1.0 })).unwrap();
        assert_eq!(t["pfad_punkte"], json!(0), "{t}");
        let pos = t["position"].as_array().unwrap();
        assert!(
            pos[0].as_f64().unwrap() > 3.0 && pos[1].as_f64().unwrap() > 3.0,
            "{t}"
        );
    }

    #[test]
    fn weltanbindung_schreibt_keine_historie_und_scheitert_ehrlich() {
        let ctx = ctx();
        let id = weltmit(&ctx, 2.0, 2.0);
        ctx.call("behavior.demo", json!({})).unwrap();
        // go ohne Bindung: ehrlicher Fehler, keine Historie.
        assert!(ctx
            .call("behavior.go", json!({ "ziel": [5.0, 5.0] }))
            .is_err());
        // go ohne Raster (nav leer): ehrlicher Fehler.
        ctx.call("behavior.bind", json!({ "entity": id })).unwrap();
        assert!(ctx
            .call("behavior.go", json!({ "ziel": [5.0, 5.0] }))
            .is_err());
        // tick ohne Raster bewegt nichts, ist aber kein Fehler.
        let t = ctx.call("behavior.tick", json!({ "dt": 0.5 })).unwrap();
        assert_eq!(t["pfad_punkte"], json!(0));
        assert_eq!(t["position"], json!([2.0, 2.0]));
        // bind/go/tick schrieben nie Historie (nur behavior.demo = 1).
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(1), "{hist}");
    }
}
