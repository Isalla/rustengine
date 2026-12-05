//! Level-Bearbeitung (M11 Breite, Box M): Snapping, undo-sichere
//! Transform-Aktionen, Duplizieren, Reihen (modular kit assembly) und
//! Loeschen — als Stufe-1-Plugin ueber die Naht (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Level-Panel per Knopf tut, ist
//! als `level.*`-Werkzeug adressierbar — Panel, Konsole und Agentin
//! nutzen denselben Weg durch die Registry. Jede Szenen-Aktion laeuft
//! durch den Historien-Stapel (undo-sicher, von der Agentin stapelbar).
//!
//! Sperr-Disziplin: Werkzeuge lesen Welt und Auswahl kurz und lassen
//! sie los, *ehe* sie den Historienstapel fuellen; der Stapelpfad
//! (undo/redo) nimmt Welt erst nach Stapel+Ziel. Ein Zyklus entsteht
//! so nie.

use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_core::transform::Transform;
use re_ecs::{Entity, World};
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde_json::{json, Value};

use crate::outliner::{Name, SharedRegistry, SharedWorld};
use crate::undo::{Command, CommandStack, SharedCommandStack};
use crate::{EditorState, SharedEditorState};

/// Raster-Einstellungen des Level-Editors. Kein Szenenzustand — die
/// Einstellungen selbst landen nicht in der Historie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LevelSettings {
    /// Rasterweite fuer Positions-Snapping in Einheiten (0 = aus).
    pub snap_pos: f32,
    /// Ein-Raster in Grad (0 = aus).
    pub snap_rot: f32,
}

impl Default for LevelSettings {
    fn default() -> Self {
        Self {
            snap_pos: 0.0,
            snap_rot: 0.0,
        }
    }
}

/// Shared-Handle fuer Panel und Werkzeuge derselben Sitzung.
pub type SharedLevelSettings = Arc<Mutex<LevelSettings>>;

/// Bericht-Kanal: welche Entity-Ids ein Duplizier-/Reihen-Befehl
/// erzeugt hat (das Werkzeug antwortet damit, der Befehl haelt sie
/// fuer Undo bereit).
pub type NewIds = Arc<Mutex<Vec<u32>>>;

fn lock_settings(s: &SharedLevelSettings) -> Result<MutexGuard<'_, LevelSettings>, String> {
    s.lock().map_err(|_| "Level-Sperre vergiftet".to_string())
}

fn lock_world(w: &SharedWorld) -> Result<MutexGuard<'_, World>, String> {
    w.lock().map_err(|_| "ECS-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

/// Achsweises Einrasten auf ein Raster; Raster <= 0 laesst unveraendert.
/// `round` rundet von der Null weg — beide Haelfen sitzen spiegelnd.
pub fn snap(v: f32, grid: f32) -> f32 {
    if grid <= 0.0 {
        v
    } else {
        (v / grid).round() * grid
    }
}

fn ent_by_index(w: &World, id: u32) -> Result<Entity, String> {
    w.entities()
        .into_iter()
        .find(|e| e.index() == id)
        .ok_or_else(|| format!("Entity {id} existiert nicht"))
}

fn transform_of(w: &World, e: Entity) -> Result<Transform, String> {
    w.get::<Transform>(e)
        .copied()
        .ok_or_else(|| "Transform fehlt".into())
}

/// Alle registrierten Componenten einer Entity als (Typ, JSON) sichern
/// — die Grundlage fuer Undo von Duplizieren und Loeschen.
fn snapshot(w: &World, reg: &SharedRegistry, e: Entity) -> Vec<(&'static str, Value)> {
    reg.type_names()
        .into_iter()
        .filter_map(|t| reg.to_json(w, t, e).map(|v| (t, v)))
        .collect()
}

fn restore(
    w: &mut World,
    reg: &SharedRegistry,
    e: Entity,
    spot: &[(&'static str, Value)],
) -> Result<(), String> {
    for (t, v) in spot {
        reg.from_json(w, t, e, v.clone())
            .map_err(|err| format!("Componente '{t}': {err}"))?;
    }
    Ok(())
}

// ── Undo-Befehle ───────────────────────────────────────────────────────
// Die Befehle tragen ihre Handles selbst; der Historien-Zieltyp
// (EditorState) wird nicht beruehrt — Szenen-Aktionen aendern die Welt.

/// Transform-Aenderung an einer Menge von Entities (vorher/nachher).
pub struct TransformSetCommand {
    world: SharedWorld,
    spuren: Vec<(u32, Transform, Transform)>,
    beschreibung: String,
}

impl Command<EditorState> for TransformSetCommand {
    fn apply(&mut self, _t: &mut EditorState) -> Result<(), String> {
        let mut w = lock_world(&self.world)?;
        for (id, _, nach) in &self.spuren {
            let e = ent_by_index(&w, *id)?;
            *w.get_mut::<Transform>(e).ok_or("Transform fehlt")? = *nach;
        }
        Ok(())
    }
    fn undo(&mut self, _t: &mut EditorState) -> Result<(), String> {
        let mut w = lock_world(&self.world)?;
        for (id, vor, _) in &self.spuren {
            let e = ent_by_index(&w, *id)?;
            *w.get_mut::<Transform>(e).ok_or("Transform fehlt")? = *vor;
        }
        Ok(())
    }
    fn description(&self) -> &str {
        &self.beschreibung
    }
}

/// Duplizieren/Reihe: erzeugt N Kopien mit Offset und optionaler
/// Gier-Drehung pro Schritt. Undo entfernt genau die erzeugten
/// Entities; Redo setzt sie frisch (neue Ids, gleiche Lage).
pub struct DuplicateCommand {
    world: SharedWorld,
    reg: SharedRegistry,
    quelle: u32,
    anzahl: u32,
    delta: [f32; 3],
    yaw_schritt: f32,
    rastern: bool,
    grid: f32,
    neu: NewIds,
    beschreibung: String,
}

impl DuplicateCommand {
    fn erzeuge(&mut self) -> Result<(), String> {
        let mut w = lock_world(&self.world)?;
        let src = ent_by_index(&w, self.quelle)?;
        let spot = snapshot(&w, &self.reg, src);
        let vorlage = spot
            .iter()
            .find(|(t, _)| *t == "Transform")
            .map(|(_, v)| v.clone());
        let base_name = spot
            .iter()
            .find(|(t, _)| *t == "Name")
            .and_then(|(_, v)| v.get("value").and_then(|x| x.as_str()).map(String::from));
        let mut neu = Vec::new();
        for i in 1..=self.anzahl {
            let e = w.spawn();
            restore(&mut w, &self.reg, e, &spot)?;
            if let Some(v) = &vorlage {
                let mut tf: Transform =
                    serde_json::from_value(v.clone()).map_err(|e| format!("Transform: {e}"))?;
                let step = i as f32;
                for achse in 0..3 {
                    let wert = tf.translation[achse] + self.delta[achse] * step;
                    tf.translation[achse] = if self.rastern {
                        snap(wert, self.grid)
                    } else {
                        wert
                    };
                }
                if self.yaw_schritt != 0.0 {
                    let q = glam::Quat::from_array(tf.rotation);
                    tf.rotation =
                        (glam::Quat::from_rotation_y(self.yaw_schritt.to_radians() * step) * q)
                            .to_array();
                }
                *w.get_mut::<Transform>(e).ok_or("Transform fehlt")? = tf;
            }
            if let Some(b) = &base_name {
                w.insert(e, Name::new(format!("{b}-{i}")));
            }
            neu.push(e.index());
        }
        drop(w);
        if let Ok(mut n) = self.neu.lock() {
            *n = neu;
        }
        Ok(())
    }
}

impl Command<EditorState> for DuplicateCommand {
    fn apply(&mut self, _t: &mut EditorState) -> Result<(), String> {
        self.erzeuge()
    }
    fn undo(&mut self, _t: &mut EditorState) -> Result<(), String> {
        let ids = self.neu.lock().map(|n| n.clone()).unwrap_or_default();
        let mut w = lock_world(&self.world)?;
        for id in ids {
            if let Ok(e) = ent_by_index(&w, id) {
                w.despawn(e);
            }
        }
        drop(w);
        if let Ok(mut n) = self.neu.lock() {
            n.clear();
        }
        Ok(())
    }
    fn description(&self) -> &str {
        &self.beschreibung
    }
}

/// Loeschen mit Componenten-Snapshot: Undo erweckt die Entity wieder
/// auf — neue Id, gleiche Componenten. Die Id ist ein Platzhalter;
/// ein Stillhalten der alten waer Schaum vor der Realitaet.
pub struct DeleteCommand {
    world: SharedWorld,
    reg: SharedRegistry,
    aktuell: u32,
    spot: Vec<(&'static str, Value)>,
    beschreibung: String,
}

impl Command<EditorState> for DeleteCommand {
    fn apply(&mut self, _t: &mut EditorState) -> Result<(), String> {
        let mut w = lock_world(&self.world)?;
        let e = ent_by_index(&w, self.aktuell)?;
        w.despawn(e);
        Ok(())
    }
    fn undo(&mut self, _t: &mut EditorState) -> Result<(), String> {
        let mut w = lock_world(&self.world)?;
        let e = w.spawn();
        restore(&mut w, &self.reg, e, &self.spot)?;
        self.aktuell = e.index();
        Ok(())
    }
    fn description(&self) -> &str {
        &self.beschreibung
    }
}

// ── Plugin und Werkzeuge ───────────────────────────────────────────────

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn level_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-level".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "level.".into(),
        summary: "Level-Bearbeitung: Snapping, Undo-Transforms, Duplizieren, Reihen".into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `level.*`-Werkzeuge und das
/// Level-Panel ueber die Naht.
pub struct LevelPlugin {
    desc: PluginDescriptor,
    world: SharedWorld,
    reg: SharedRegistry,
    settings: SharedLevelSettings,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
}

impl LevelPlugin {
    pub fn new(
        world: SharedWorld,
        reg: SharedRegistry,
        settings: SharedLevelSettings,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: level_descriptor(),
            world,
            reg,
            settings,
            state,
            stack,
        }
    }
}

impl EnginePlugin for LevelPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_level_tools(
            &mut seam,
            self.world.clone(),
            self.reg.clone(),
            self.settings.clone(),
            self.state.clone(),
            self.stack.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "level".into(),
                title: "Level".into(),
                capabilities: vec![
                    "level.get".into(),
                    "level.transform.set".into(),
                    "level.duplicate".into(),
                    "level.delete".into(),
                ],
                default_visible: true,
            },
        )
    }
}

/// Eine Array-Angabe mit drei Zahlen lesen.
fn vec3(v: &Value) -> Result<[f32; 3], String> {
    let a = v
        .as_array()
        .ok_or("Wert muss ein Array aus drei Zahlen sein")?;
    if a.len() != 3 {
        return Err("genau drei Zahlen verlangt".into());
    }
    let mut out = [0.0f32; 3];
    for (slot, item) in out.iter_mut().zip(a) {
        *slot = item.as_f64().ok_or("Zahlen verlangt")? as f32;
    }
    Ok(out)
}

/// Ziel-Entities: Parameter `entity` oder, wenn der fehlt, die Auswahl.
fn selected_or(state: &SharedEditorState, args: &Value) -> Result<Vec<u32>, String> {
    if let Some(id) = args.get("entity").and_then(|v| v.as_u64()) {
        return Ok(vec![id as u32]);
    }
    let st = crate::lock(state)?;
    let ids = st
        .selection
        .ids()
        .into_iter()
        .map(|i| i as u32)
        .collect::<Vec<u32>>();
    if ids.is_empty() {
        return Err("keine Entity gewaehlt (Parameter 'entity' oder Auswahl)".into());
    }
    Ok(ids)
}

/// Befehl ausfuehren und in die Historie eintragen (Reihenfolge:
/// Stapel, dann Ziel — die Welt wurde vorher losgelassen).
fn execute(
    stack: &SharedCommandStack<EditorState>,
    state: &SharedEditorState,
    cmd: impl Command<EditorState> + 'static,
) -> Result<(), String> {
    let mut k = lock_stack(stack)?;
    let mut st = crate::lock(state)?;
    k.execute(Box::new(cmd), &mut st)
}

/// Haengt die Level-Werkzeuge an die Naht (doppelte Adressierbarkeit:
/// was das Panel knopft, ruft die Agentin).
pub fn register_level_tools(
    seam: &mut Seam,
    world: SharedWorld,
    reg: SharedRegistry,
    settings: SharedLevelSettings,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
) {
    {
        let (w, st, se) = (world.clone(), state.clone(), settings.clone());
        seam.register(
            ToolSpec::simple("level.get", "Raster, Auswahl und Entity-Zahl"),
            move |_| {
                let se = *lock_settings(&se)?;
                let ausgewaehlt = crate::lock(&st)?.selection.ids();
                let anzahl = lock_world(&w)?.entities().len();
                Ok(json!({
                    "snap_pos": se.snap_pos,
                    "snap_rot": se.snap_rot,
                    "ausgewählt": ausgewaehlt,
                    "entitäten": anzahl,
                }))
            },
        );
    }
    {
        let se = settings.clone();
        seam.register(
            ToolSpec::simple("level.snap.get", "Aktuelle Raster-Einstellungen"),
            move |_| {
                let se = *lock_settings(&se)?;
                Ok(json!({ "snap_pos": se.snap_pos, "snap_rot": se.snap_rot }))
            },
        );
    }
    {
        let se = settings.clone();
        seam.register(
            ToolSpec::new(
                "level.snap.set",
                "Raster setzen: 'pos' in Einheiten, 'rot' in Grad (je 0 = aus)",
                json!({ "typ": "object", "felder": {
                    "pos": { "typ": "number" }, "rot": { "typ": "number" }
                } }),
            ),
            move |args| {
                let mut se = lock_settings(&se)?;
                if let Some(p) = args.get("pos").and_then(|v| v.as_f64()) {
                    if !(0.0..=1000.0).contains(&p) {
                        return Err("'pos' muss zwischen 0 und 1000 liegen".into());
                    }
                    se.snap_pos = p as f32;
                }
                if let Some(r) = args.get("rot").and_then(|v| v.as_f64()) {
                    if !(0.0..=180.0).contains(&r) {
                        return Err("'rot' muss zwischen 0 und 180 liegen".into());
                    }
                    se.snap_rot = r as f32;
                }
                Ok(json!({ "snap_pos": se.snap_pos, "snap_rot": se.snap_rot }))
            },
        );
    }
    {
        let (w, st, se, k) = (
            world.clone(),
            state.clone(),
            settings.clone(),
            stack.clone(),
        );
        seam.register(
            ToolSpec::new(
                "level.transform.set",
                "Transform setzen (undo-sicher): 'translation', 'rotation_deg' (Euler XYZ), 'scale'; 'snap' (Standard true) rastert ein",
                json!({ "typ": "object", "felder": {
                    "entity": { "typ": "integer" },
                    "translation": { "typ": "array" },
                    "rotation_deg": { "typ": "array" },
                    "scale": { "typ": "array" },
                    "snap": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let ids = selected_or(&st, &args)?;
                let settings = *lock_settings(&se)?;
                let rastern = args.get("snap").and_then(|v| v.as_bool()).unwrap_or(true);
                let mut spuren = Vec::new();
                let mut zuletzt = Value::Null;
                {
                    let w = lock_world(&w)?;
                    for id in ids {
                        let e = ent_by_index(&w, id)?;
                        let vor = transform_of(&w, e)?;
                        let mut nach = vor;
                        if let Some(t) = args.get("translation") {
                            let t = vec3(t)?;
                            for (ziel, wert) in nach.translation.iter_mut().zip(t) {
                                *ziel = if rastern {
                                    snap(wert, settings.snap_pos)
                                } else {
                                    wert
                                };
                            }
                        }
                        if let Some(r) = args.get("rotation_deg") {
                            let mut r = vec3(r)?;
                            if rastern {
                                r = r.map(|w| snap(w, settings.snap_rot));
                            }
                            nach.rotation = glam::Quat::from_euler(
                                glam::EulerRot::XYZ,
                                r[0].to_radians(),
                                r[1].to_radians(),
                                r[2].to_radians(),
                            )
                            .to_array();
                        }
                        if let Some(s) = args.get("scale") {
                            nach.scale = vec3(s)?;
                        }
                        spuren.push((id, vor, nach));
                        zuletzt = serde_json::to_value(nach).map_err(|e| e.to_string())?;
                    }
                }
                if spuren.iter().all(|(_, v, n)| v == n) {
                    return Ok(json!({ "unverändert": true }));
                }
                let beschreibung = format!("Transform setzen ({} Entity)", spuren.len());
                execute(
                    &k,
                    &st,
                    TransformSetCommand {
                        world: w.clone(),
                        spuren,
                        beschreibung,
                    },
                )?;
                Ok(zuletzt)
            },
        );
    }
    {
        let (w, st, se, k) = (
            world.clone(),
            state.clone(),
            settings.clone(),
            stack.clone(),
        );
        seam.register(
            ToolSpec::new(
                "level.nudge.selected",
                "Auswahl verschieben (undo-sicher): 'delta' [x,y,z], 'snap' (Standard true)",
                json!({ "typ": "object", "felder": {
                    "delta": { "typ": "array" }, "snap": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let delta = vec3(args.get("delta").ok_or("Parameter 'delta' fehlt")?)?;
                let rastern = args.get("snap").and_then(|v| v.as_bool()).unwrap_or(true);
                let grid = lock_settings(&se)?.snap_pos;
                let ids = {
                    let stg = crate::lock(&st)?;
                    let ids: Vec<u32> = stg.selection.ids().into_iter().map(|i| i as u32).collect();
                    if ids.is_empty() {
                        return Err("keine Entity gewaehlt".into());
                    }
                    ids
                };
                let mut spuren = Vec::new();
                {
                    let w = lock_world(&w)?;
                    for &id in &ids {
                        let e = ent_by_index(&w, id)?;
                        let vor = transform_of(&w, e)?;
                        let mut nach = vor;
                        let verschoben: [f32; 3] = std::array::from_fn(|achse| {
                            let wert = vor.translation[achse] + delta[achse];
                            if rastern {
                                snap(wert, grid)
                            } else {
                                wert
                            }
                        });
                        nach.translation = verschoben;
                        spuren.push((id, vor, nach));
                    }
                }
                let beschreibung = format!("Auswahl schieben ({} Entity)", spuren.len());
                execute(
                    &k,
                    &st,
                    TransformSetCommand {
                        world: w.clone(),
                        spuren,
                        beschreibung,
                    },
                )?;
                Ok(json!({ "geschoben": ids }))
            },
        );
    }
    {
        let (w, reg, se, st, k) = (
            world.clone(),
            reg.clone(),
            settings.clone(),
            state.clone(),
            stack.clone(),
        );
        seam.register(
            ToolSpec::new(
                "level.duplicate",
                "Entity vervielfaeltigen (undo-sicher): 'anzahl' (1..=1024), 'delta' [x,y,z] je Schritt, 'snap'",
                json!({ "typ": "object", "felder": {
                    "entity": { "typ": "integer" },
                    "anzahl": { "typ": "integer" },
                    "delta": { "typ": "array" },
                    "snap": { "typ": "boolean" }
                } }),
            ),
            move |args| duplicate_run(&w, &reg, &se, &st, &k, &args, 0.0, "Duplizieren")
                .map(|(anzahl, neue)| json!({ "anzahl": anzahl, "neue_ids": neue })),
        );
    }
    {
        let (w, reg, se, st, k) = (
            world.clone(),
            reg.clone(),
            settings.clone(),
            state.clone(),
            stack.clone(),
        );
        seam.register(
            ToolSpec::new(
                "level.array",
                "Reihe setzen (modular kit, undo-sicher): 'anzahl' (2..=1024), 'delta' [x,y,z], 'yaw_schritt_deg'",
                json!({ "typ": "object", "felder": {
                    "entity": { "typ": "integer" },
                    "anzahl": { "typ": "integer" },
                    "delta": { "typ": "array" },
                    "yaw_schritt_deg": { "typ": "number" },
                    "snap": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let yaw = args
                    .get("yaw_schritt_deg")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0) as f32;
                // Reihe: mindestens zwei Stuecke, sonst waere es Duplizieren.
                let mut args = args.clone();
                if args.get("anzahl").and_then(|v| v.as_u64()).unwrap_or(0) < 2 {
                    args["anzahl"] = json!(2);
                }
                duplicate_run(&w, &reg, &se, &st, &k, &args, yaw, "Reihe setzen")
                    .map(|(anzahl, neue)| json!({ "anzahl": anzahl, "neue_ids": neue }))
            },
        );
    }
    {
        let (w, reg, st, k) = (world.clone(), reg.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "level.delete",
                "Entity loeschen (undo-sicher, mit Componenten-Snapshot): 'entity' oder Auswahl",
                json!({ "typ": "object", "felder": { "entity": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = *selected_or(&st, &args)?
                    .first()
                    .ok_or("keine Entity gewaehlt")?;
                let spot = {
                    let w = lock_world(&w)?;
                    let e = ent_by_index(&w, id)?;
                    snapshot(&w, &reg, e)
                };
                execute(
                    &k,
                    &st,
                    DeleteCommand {
                        world: w.clone(),
                        reg: reg.clone(),
                        aktuell: id,
                        spot: spot.clone(),
                        beschreibung: format!("Entity {id} loeschen"),
                    },
                )?;
                if let Ok(mut stg) = crate::lock(&st) {
                    stg.selection.remove(id as usize);
                }
                Ok(json!({ "gelöscht": id, "componenten": spot.len() }))
            },
        );
    }
}

/// Gemeinsamer Kern von `level.duplicate` und `level.array`.
#[allow(clippy::too_many_arguments)]
fn duplicate_run(
    w: &SharedWorld,
    reg: &SharedRegistry,
    se: &SharedLevelSettings,
    st: &SharedEditorState,
    k: &SharedCommandStack<EditorState>,
    args: &Value,
    yaw_schritt: f32,
    aktion: &str,
) -> Result<(u32, Vec<u32>), String> {
    let quelle = *selected_or(st, args)?
        .first()
        .ok_or("keine Entity gewaehlt")?;
    let anzahl = args
        .get("anzahl")
        .and_then(|v| v.as_u64())
        .unwrap_or(1)
        .clamp(1, 1024) as u32;
    let delta = args
        .get("delta")
        .map(vec3)
        .transpose()?
        .unwrap_or([1.0, 0.0, 0.0]);
    let rastern = args.get("snap").and_then(|v| v.as_bool()).unwrap_or(true);
    let grid = lock_settings(se)?.snap_pos;
    {
        let w = lock_world(w)?;
        ent_by_index(&w, quelle)?;
    }
    let neu: NewIds = Arc::new(Mutex::new(Vec::new()));
    execute(
        k,
        st,
        DuplicateCommand {
            world: w.clone(),
            reg: reg.clone(),
            quelle,
            anzahl,
            delta,
            yaw_schritt,
            rastern,
            grid,
            neu: Arc::clone(&neu),
            beschreibung: format!("{aktion} ({anzahl}x) ab Entity {quelle}"),
        },
    )?;
    let neue = neu.lock().map(|n| n.clone()).unwrap_or_default();
    Ok((anzahl, neue))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;
    use serde_json::json;

    fn welt_mit_kiste() -> (EditorContext, u32) {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let id = {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(
                e,
                Transform {
                    translation: [0.3, 0.0, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.0, 1.0, 1.0],
                },
            );
            w.insert(e, Name::new("Kiste"));
            e.index()
        };
        (ctx, id)
    }

    fn tf(ctx: &EditorContext, id: u32) -> Transform {
        let v = ctx
            .call(
                "ecs.entity.get",
                json!({ "entity": id, "component": "Transform" }),
            )
            .unwrap();
        serde_json::from_value(v["wert"].clone()).unwrap()
    }

    fn anzahl(ctx: &EditorContext) -> u64 {
        ctx.call("ecs.entities", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap()
    }

    #[test]
    fn rasten_rundet_von_der_null_weg() {
        assert_eq!(snap(1.24, 0.5), 1.0);
        assert_eq!(snap(1.26, 0.5), 1.5);
        assert_eq!(snap(-0.3, 0.5), -0.5);
        assert_eq!(snap(7.7, 0.0), 7.7);
    }

    #[test]
    fn level_werkzeuge_sind_alle_da() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        for name in [
            "level.get",
            "level.snap.get",
            "level.snap.set",
            "level.transform.set",
            "level.nudge.selected",
            "level.duplicate",
            "level.array",
            "level.delete",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        // Das Audit kennt das Level-Panel und bleibt gruen.
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("level")));
    }

    #[test]
    fn transform_set_mit_raster_und_undo() {
        let (ctx, id) = welt_mit_kiste();
        ctx.call("level.snap.set", json!({ "pos": 1.0 })).unwrap();
        let nach = ctx
            .call(
                "level.transform.set",
                json!({ "entity": id, "translation": [2.6, 0.0, 0.0] }),
            )
            .unwrap();
        assert_eq!(nach["translation"], json!([3.0, 0.0, 0.0]));
        assert_eq!(tf(&ctx, id).translation[0], 3.0);
        // Ohne Raster: exakt.
        ctx.call(
            "level.transform.set",
            json!({ "entity": id, "translation": [2.6, 0.0, 0.0], "snap": false }),
        )
        .unwrap();
        assert_eq!(tf(&ctx, id).translation[0], 2.6);
        // Undo tritt zweimal zurueck: 2.6 -> 3.0 -> 0.3.
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(tf(&ctx, id).translation[0], 3.0);
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(tf(&ctx, id).translation[0], 0.3);
        // Redo schreitet von vorn: erst 3.0, dann 2.6.
        ctx.call("editor.redo", json!({})).unwrap();
        assert_eq!(tf(&ctx, id).translation[0], 3.0);
        ctx.call("editor.redo", json!({})).unwrap();
        assert_eq!(tf(&ctx, id).translation[0], 2.6);
    }

    #[test]
    fn duplizieren_und_reihe_mit_undo() {
        let (ctx, id) = welt_mit_kiste();
        let out = ctx
            .call(
                "level.duplicate",
                json!({ "entity": id, "anzahl": 2, "delta": [2.0, 0.0, 0.0], "snap": false }),
            )
            .unwrap();
        let neue = out["neue_ids"].as_array().unwrap();
        assert_eq!(neue.len(), 2);
        assert_eq!(anzahl(&ctx), 3);
        // Kopie 2 sitzt zwei Schritt weiter und heisst Kiste-2.
        let zweite = neue[1].as_u64().unwrap() as u32;
        assert_eq!(tf(&ctx, zweite).translation[0], 4.3);
        let name = ctx
            .call(
                "ecs.entity.get",
                json!({ "entity": zweite, "component": "Name" }),
            )
            .unwrap();
        assert_eq!(name["wert"], json!({ "value": "Kiste-2" }));
        // Undo nimmt beide Kopien weg.
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(anzahl(&ctx), 1);
        // Reihe mit Gier-Drehung: je Schritt 90 Grad.
        let out = ctx
            .call(
                "level.array",
                json!({
                    "entity": id, "anzahl": 2, "delta": [1.0, 0.0, 0.0],
                    "yaw_schritt_deg": 90.0, "snap": false
                }),
            )
            .unwrap();
        let dreh = out["neue_ids"].as_array().unwrap()[0].as_u64().unwrap() as u32;
        let q = tf(&ctx, dreh).rotation;
        // Erster Schritt: 90 Grad um Y — Quaternion (0, ~0.7071, 0, ~0.7071).
        assert!(
            (q[1] - (std::f32::consts::FRAC_PI_2 / 2.0).sin()).abs() < 1e-5,
            "{q:?}"
        );
    }

    #[test]
    fn loeschen_erweckt_mit_componenten() {
        let (ctx, id) = welt_mit_kiste();
        let out = ctx.call("level.delete", json!({ "entity": id })).unwrap();
        assert_eq!(out["gelöscht"], json!(id));
        assert_eq!(anzahl(&ctx), 0);
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(anzahl(&ctx), 1);
        // Neue Id, alte Last: Name und Transform sind zurueck.
        let wieder = ctx.call("ecs.entities", json!({})).unwrap()["entities"][0]
            .as_u64()
            .unwrap() as u32;
        let name = ctx
            .call(
                "ecs.entity.get",
                json!({ "entity": wieder, "component": "Name" }),
            )
            .unwrap();
        assert_eq!(name["wert"], json!({ "value": "Kiste" }));
        assert_eq!(tf(&ctx, wieder).translation[0], 0.3);
    }

    #[test]
    fn snap_werte_werden_validiert() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        assert!(ctx.call("level.snap.set", json!({ "rot": 200.0 })).is_err());
        assert!(ctx.call("level.snap.set", json!({ "pos": -1.0 })).is_err());
        ctx.call("level.snap.set", json!({ "pos": 0.25, "rot": 15.0 }))
            .unwrap();
        let se = ctx.call("level.snap.get", json!({})).unwrap();
        assert_eq!(se["snap_pos"], json!(0.25));
        assert_eq!(se["snap_rot"], json!(15.0));
    }

    #[test]
    fn ohne_ziel_kein_unfall() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        // Leere Welt, leere Auswahl: jedes Ziel-Werkzeug meldet Fehler,
        // keiner schreibt Historie-Eintrag ins Leere.
        assert!(ctx
            .call(
                "level.transform.set",
                json!({ "translation": [1.0, 0.0, 0.0] })
            )
            .is_err());
        assert!(ctx.call("level.duplicate", json!({})).is_err());
        assert!(ctx.call("level.delete", json!({})).is_err());
        assert!(ctx
            .call("level.nudge.selected", json!({ "delta": [1.0, 0.0, 0.0] }))
            .is_err());
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(0));
    }
}
