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
use serde::{Deserialize, Serialize};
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

/// Grob-Huelle fuer die raeumliche Auswahl (Box O): achsparalleler
/// Kasten relativ zum Transform-Mittelpunkt. Diese Componente ist der
/// einzige Treffer-Grund — der Viewport malt Projekt-Batches, die
/// ECS-Welt kennt keine Mesh-Grenzen; eine Agentin oder ein Baukasten
/// vergibt die Huellen bewusst (doppelte Adressierbarkeit).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PickBox {
    /// Mittelpunkt der Huelle in Objekt-Koordinaten.
    pub center: [f32; 3],
    /// Halbe Ausdehnung entlang jeder Achse.
    pub extent: [f32; 3],
}

impl PickBox {
    /// Wuerfel mit gegebener halber Kantenlaenge.
    pub fn wuerfel(haelfte: f32) -> Self {
        Self {
            center: [0.0; 3],
            extent: [haelfte; 3],
        }
    }
}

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

/// Slab-Test: schneidet der Strahl `ursprung + t*richtung` (t >= 0)
/// den achsparallelen Kasten? Liefert den Eintrittsparameter (0 im
/// Inneren) — CPU-Kern-Arithmetik, dieselbe fuer Punkt- und
/// Rechteck-Auswahl.
pub fn ray_aabb(
    ursprung: [f32; 3],
    richtung: [f32; 3],
    min: [f32; 3],
    max: [f32; 3],
) -> Option<f32> {
    let mut t_min = 0.0f32;
    let mut t_max = f32::INFINITY;
    for achse in 0..3 {
        let (o, r) = (ursprung[achse], richtung[achse]);
        let (lo, hi) = (min[achse], max[achse]);
        if r.abs() < 1e-8 {
            if o < lo || o > hi {
                return None;
            }
        } else {
            let t1 = (lo - o) / r;
            let t2 = (hi - o) / r;
            t_min = t_min.max(t1.min(t2));
            t_max = t_max.min(t1.max(t2));
            if t_min > t_max {
                return None;
            }
        }
    }
    Some(t_min)
}

/// Ein Picking-Treffer: Entity-Id, Treffer-Entfernung, Name.
#[derive(Debug)]
pub struct PickTreffer {
    pub id: u32,
    pub entfernung: f32,
    pub name: Option<String>,
}

/// Sammle alle Treffer-Ziele: Entities mit `PickBox`-Huelle und
/// Transform. Welt-Sperre haelt der Aufrufer — hier wird nichts
/// zweites gesperrt. Die Huelle ist achsparallel zur Welt (Rotation
/// wird bewusst nicht mitgenommen: Referenz-Kern ohne Trafo-Kette).
/// Kiste UE2: eine ausgeblendete Entity (Component `Visible` mit
/// `value == false`) traegt nicht mehr bei — das Auge im Outliner
/// blendet sie also auch fuer die Maus aus.
fn pick_ziele(w: &World) -> Vec<(u32, PickBox, [f32; 3], Option<String>)> {
    let mut ziele = Vec::new();
    for e in w.entities() {
        let (Some(h), Some(tf)) = (w.get::<PickBox>(e), w.get::<Transform>(e)) else {
            continue;
        };
        if w.get::<crate::outliner::Visible>(e)
            .is_some_and(|v| !v.value)
        {
            continue;
        }
        ziele.push((
            e.index(),
            *h,
            tf.translation,
            w.get::<Name>(e).map(|n| n.value.clone()),
        ));
    }
    ziele
}

/// Ein Strahl gegen alle Ziele: der naechste Treffer gewinnt.
fn triff_strahl(
    ursprung: [f32; 3],
    richtung: [f32; 3],
    ziele: &[(u32, PickBox, [f32; 3], Option<String>)],
) -> Option<PickTreffer> {
    let mut best: Option<PickTreffer> = None;
    for (id, h, mitte, name) in ziele {
        let mut min = [0.0f32; 3];
        let mut max = [0.0f32; 3];
        for achse in 0..3 {
            let c = mitte[achse] + h.center[achse];
            min[achse] = c - h.extent[achse];
            max[achse] = c + h.extent[achse];
        }
        if let Some(t) = ray_aabb(ursprung, richtung, min, max) {
            if best.as_ref().is_none_or(|b| t < b.entfernung) {
                best = Some(PickTreffer {
                    id: *id,
                    entfernung: t,
                    name: name.clone(),
                });
            }
        }
    }
    best
}

/// Richtungs-Faecher fuer die Rechteck-Auswahl: ein `raster`*`raster`-
/// Gitter ueber die angegebene Voll-Ausdehnung in Grad, Zentrrichtung
/// `vor` mit den Seitenachsen `rechts`/`hoch` (orthonormales Fach).
fn strahlen_faeler(
    vor: [f32; 3],
    rechts: [f32; 3],
    hoch: [f32; 3],
    breite: f32,
    hoehe: f32,
    raster: usize,
) -> Vec<[f32; 3]> {
    let n = raster.clamp(2, 8);
    let mut out = Vec::with_capacity(n * n);
    for zeile in 0..n {
        for spalte in 0..n {
            let u = (spalte as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let v = (zeile as f32 + 0.5) / n as f32 * 2.0 - 1.0;
            let b = (breite.to_radians() * 0.5) * u;
            let h = (hoehe.to_radians() * 0.5) * v;
            let r = glam::Vec3::from_array(vor)
                + glam::Vec3::from_array(rechts) * b
                + glam::Vec3::from_array(hoch) * h;
            let r = r.normalize_or_zero();
            if r.length_squared() > 0.0 {
                out.push(r.to_array());
            }
        }
    }
    out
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

/// Gizmo-Mittelpunkt: der Mittelwert aller Translationen der gewaehlten
/// Entities mit Transform — Anker des Schiebe-Kreuzes.
fn gizmo_mittelpunkt(w: &World, ids: &[u32]) -> Result<([f32; 3], usize), String> {
    let mut sum = [0.0f32; 3];
    let mut anzahl = 0usize;
    for &id in ids {
        let e = ent_by_index(w, id)?;
        if let Ok(t) = transform_of(w, e) {
            for (s, v) in sum.iter_mut().zip(t.translation) {
                *s += v;
            }
            anzahl += 1;
        }
    }
    if anzahl == 0 {
        return Err("keine Entity mit Transform gewaehlt".into());
    }
    let n = anzahl as f32;
    Ok(([sum[0] / n, sum[1] / n, sum[2] / n], anzahl))
}

/// Auswahl-IDs aus dem geteilten Editor-Zustand (leer ist ein Fehler).
fn ausgewehlte_ids(state: &SharedEditorState) -> Result<Vec<u32>, String> {
    let stg = crate::lock(state)?;
    let ids: Vec<u32> = stg.selection.ids().into_iter().map(|i| i as u32).collect();
    if ids.is_empty() {
        return Err("keine Entity gewaehlt — erst level.pick oder editor.selection.set".into());
    }
    Ok(ids)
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
                    "level.pick".into(),
                    "level.pick.rect".into(),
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
                if !args.is_object() {
                    return Err("level.array: Argument muss ein Objekt sein".into());
                }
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
    {
        // Punkt-Auswahl (Box O): ein Strahl, der naechste Treffer in
        // einer PickBox-Huelle gewinnt. Kamera-Stand erst lesen und
        // freigeben, dann die Welt — nie verschachtelt.
        let (w, st) = (world.clone(), state.clone());
        seam.register(
            ToolSpec::new(
                "level.pick",
                "Punkt-Auswahl per Strahl: 'ursprung'/'richtung' optional (Kamera gilt), 'additiv' — naechste PickBox-Huelle",
                json!({ "typ": "object", "felder": {
                    "ursprung": { "typ": "array" },
                    "richtung": { "typ": "array" },
                    "additiv": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let (pos, vor) = {
                    let s = crate::lock(&st)?;
                    (
                        s.camera.position.to_array(),
                        s.camera.forward().normalize_or_zero().to_array(),
                    )
                };
                let ursprung = args
                    .get("ursprung")
                    .map(vec3)
                    .transpose()?
                    .unwrap_or(pos);
                let richtung = args
                    .get("richtung")
                    .map(vec3)
                    .transpose()?
                    .unwrap_or(vor);
                if richtung.iter().all(|c| *c == 0.0) {
                    return Err("Blickrichtung ist zu kurz".into());
                }
                let treffer = {
                    let welt = lock_world(&w)?;
                    let ziele = pick_ziele(&welt);
                    triff_strahl(ursprung, richtung, &ziele)
                };
                let additiv = args
                    .get("additiv")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let auswahl = {
                    let mut s = crate::lock(&st)?;
                    if !additiv {
                        s.selection.clear();
                    }
                    if let Some(t) = &treffer {
                        s.selection.add(t.id as usize);
                    }
                    s.selection
                        .ids()
                        .into_iter()
                        .map(|i| i as u32)
                        .collect::<Vec<u32>>()
                };
                Ok(json!({
                    "treffer": treffer.as_ref().map(|t| json!({
                        "entity": t.id, "name": t.name, "entfernung": t.entfernung,
                    })),
                    "auswahl": auswahl,
                }))
            },
        );
    }
    {
        // Rechteck-Auswahl: ein Strahlen-Faecher um die Blickrichtung
        // sammelt alle Huellen im Fach — dasselbe ray_aabb wie beim
        // Punkt-Strahl, nur mehrfach abgetastet.
        let (w, st) = (world.clone(), state.clone());
        seam.register(
            ToolSpec::new(
                "level.pick.rect",
                "Rechteck-Auswahl um die Blickrichtung: 'breite'/'hoehe' in Grad (30/20), 'raster' (4), 'additiv' — alle Huellen im Fach",
                json!({ "typ": "object", "felder": {
                    "ursprung": { "typ": "array" },
                    "breite": { "typ": "number" },
                    "hoehe": { "typ": "number" },
                    "raster": { "typ": "integer" },
                    "additiv": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let (pos, vor, rechts) = {
                    let s = crate::lock(&st)?;
                    let vor = s.camera.forward().normalize_or_zero();
                    (
                        s.camera.position.to_array(),
                        vor.to_array(),
                        s.camera.right().to_array(),
                    )
                };
                if vor.iter().all(|c| *c == 0.0) {
                    return Err("Blickrichtung ist zu kurz".into());
                }
                // Orthonormales Fach: hoch = rechts x vor.
                let hoch = glam::Vec3::from_array(rechts)
                    .cross(glam::Vec3::from_array(vor))
                    .normalize_or_zero()
                    .to_array();
                let ursprung = args
                    .get("ursprung")
                    .map(vec3)
                    .transpose()?
                    .unwrap_or(pos);
                let breite = args
                    .get("breite")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(30.0)
                    .clamp(1.0, 120.0) as f32;
                let hoehe = args
                    .get("hoehe")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(20.0)
                    .clamp(1.0, 120.0) as f32;
                let raster = args
                    .get("raster")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(4) as usize;
                let strahlen = strahlen_faeler(vor, rechts, hoch, breite, hoehe, raster);
                let treffer = {
                    let welt = lock_world(&w)?;
                    let ziele = pick_ziele(&welt);
                    let mut funde: Vec<PickTreffer> = Vec::new();
                    for r in &strahlen {
                        if let Some(t) = triff_strahl(ursprung, *r, &ziele) {
                            if !funde.iter().any(|f| f.id == t.id) {
                                funde.push(t);
                            }
                        }
                    }
                    funde.sort_by(|a, b| a.entfernung.total_cmp(&b.entfernung));
                    funde
                };
                let additiv = args
                    .get("additiv")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                let auswahl = {
                    let mut s = crate::lock(&st)?;
                    if !additiv {
                        s.selection.clear();
                    }
                    for t in &treffer {
                        s.selection.add(t.id as usize);
                    }
                    s.selection
                        .ids()
                        .into_iter()
                        .map(|i| i as u32)
                        .collect::<Vec<u32>>()
                };
                Ok(json!({
                    "treffer": treffer.iter().map(|t| json!({
                        "entity": t.id, "name": t.name, "entfernung": t.entfernung,
                    })).collect::<Vec<_>>(),
                    "anzahl": treffer.len(),
                    "auswahl": auswahl,
                }))
            },
        );
    }
    // ── Box Z: Transform-Gizmo über Pixel (Stufe 1: Schieben) ─────────
    {
        let (w, st) = (world.clone(), state.clone());
        seam.register(
            ToolSpec::simple(
                "level.gizmo.get",
                "Gizmo-Anker der Auswahl: Mittelpunkt aller Translationen",
            ),
            move |_| {
                let ids = ausgewehlte_ids(&st)?;
                let welt = lock_world(&w)?;
                let (mittelpunkt, anzahl) = gizmo_mittelpunkt(&welt, &ids)?;
                Ok(json!({
                    "mittelpunkt": mittelpunkt,
                    "entities": anzahl,
                    "von_auswahl": ids.len(),
                }))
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
                "level.gizmo.drag",
                "Auswahl entlang einer Gizmo-Achse schieben (undo-sicher): \\\n                 'achse' \"x\"|\"y\"|\"z\", 'von'/'nach' [px, py] als Viewport-Pixel \\\n                 (von oben links), 'breite'/'hoehe' des Viewports, 'snap' \\\n                 (Standard true). Rechnet gegen dieselbe Zustands-Kamera wie \\\n                 level.pick — was die Maus zieht, zieht die Agentin knochenleich.",
                json!({ "typ": "object", "felder": {
                    "achse": { "typ": "string" },
                    "von": { "typ": "array" },
                    "nach": { "typ": "array" },
                    "breite": { "typ": "number" },
                    "hoehe": { "typ": "number" },
                    "snap": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let (richtung, achse) = gizmo_achse(&args)?;
                let (von, nach) = gizmo_pixel_paare(&args)?;
                let (breite, hoehe) = gizmo_mass(&args)?;
                let rastern = args
                    .get("snap")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let (kamera, ids) = gizmo_kamera_auswahl(&st)?;
                let mittelpunkt = {
                    let welt = lock_world(&w)?;
                    gizmo_mittelpunkt(&welt, &ids)?.0
                };
                let o = kamera.position.to_array();
                let r_von = crate::scene_view::pixel_strahl(&kamera, breite, hoehe, von[0], von[1])
                    .ok_or("'von' liegt in leerer Flaeche")?;
                let r_nach =
                    crate::scene_view::pixel_strahl(&kamera, breite, hoehe, nach[0], nach[1])
                        .ok_or("'nach' liegt in leerer Flaeche")?;
                let blick = kamera.forward().normalize_or_zero().to_array();
                let d_von =
                    crate::scene_view::achsen_vorschub(o, r_von, mittelpunkt, richtung, blick)
                        .ok_or("Strahl trifft die Achsenebene nicht")?;
                let d_nach =
                    crate::scene_view::achsen_vorschub(o, r_nach, mittelpunkt, richtung, blick)
                        .ok_or("Strahl trifft die Achsenebene nicht")?;
                let vorschub = d_nach - d_von;
                let grid = lock_settings(&se)?.snap_pos;
                let achse_idx = richtung.iter().position(|&r| r != 0.0).unwrap_or(0);
                let mut spuren = Vec::new();
                {
                    let welt = lock_world(&w)?;
                    for &id in &ids {
                        let e = ent_by_index(&welt, id)?;
                        let vor = transform_of(&welt, e)?;
                        let wert = vor.translation[achse_idx] + vorschub;
                        let mut nach_t = vor;
                        nach_t.translation[achse_idx] = if rastern { snap(wert, grid) } else { wert };
                        if nach_t != vor {
                            spuren.push((id, vor, nach_t));
                        }
                    }
                }
                if spuren.is_empty() {
                    return Ok(json!({ "unveraendert": true, "vorschub": vorschub }));
                }
                let beschreibung = format!("Gizmo {achse} schieben ({} Entity)", spuren.len());
                execute(
                    &k,
                    &st,
                    TransformSetCommand {
                        world: w.clone(),
                        spuren,
                        beschreibung,
                    },
                )?;
                Ok(json!({ "vorschub": vorschub, "geschoben": ids.len() }))
            },
        );
    }
    // ── Box AA: Drehen und Skalieren über Pixel (Gizmo-Stufe 2) ──────
    {
        let (w, st, se, k) = (
            world.clone(),
            state.clone(),
            settings.clone(),
            stack.clone(),
        );
        seam.register(
            ToolSpec::new(
                "level.gizmo.rotate",
                "Auswahl um eine Weltachse durch den Gizmo-Anker drehen \\\n                 (undo-sicher): 'achse' \"x\"|\"y\"|\"z\", 'von'/'nach' \\\n                 [px, py] als Viewport-Pixel, 'breite'/'hoehe', 'snap' \\\n                 (Standard true, rastert den Winkel auf 'level.snap'-Grad). \\\n                 Rechte-Hand-Richtung; derselbe Pixel-Kern wie die Maus.",
                json!({ "typ": "object", "felder": {
                    "achse": { "typ": "string" },
                    "von": { "typ": "array" },
                    "nach": { "typ": "array" },
                    "breite": { "typ": "number" },
                    "hoehe": { "typ": "number" },
                    "snap": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let (richtung, achse) = gizmo_achse(&args)?;
                let (von, nach) = gizmo_pixel_paare(&args)?;
                let (breite, hoehe) = gizmo_mass(&args)?;
                let rastern = args
                    .get("snap")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let (kamera, ids) = gizmo_kamera_auswahl(&st)?;
                let mittelpunkt = {
                    let welt = lock_world(&w)?;
                    gizmo_mittelpunkt(&welt, &ids)?.0
                };
                let o = kamera.position.to_array();
                let r_von = crate::scene_view::pixel_strahl(&kamera, breite, hoehe, von[0], von[1])
                    .ok_or("'von' liegt in leerer Flaeche")?;
                let r_nach =
                    crate::scene_view::pixel_strahl(&kamera, breite, hoehe, nach[0], nach[1])
                        .ok_or("'nach' liegt in leerer Flaeche")?;
                let rad = crate::scene_view::winkel_um_achse(
                    o,
                    r_von,
                    r_nach,
                    mittelpunkt,
                    richtung,
                )
                .ok_or("Strahl parallel zur Achse — keine Drehlage")?;
                let grid = lock_settings(&se)?.snap_rot;
                let rad = if rastern && grid > 0.0 {
                    snap(rad.to_degrees(), grid).to_radians()
                } else {
                    rad
                };
                if rad == 0.0 {
                    return Ok(json!({ "unveraendert": true, "winkel": 0.0 }));
                }
                let q = glam::Quat::from_axis_angle(glam::Vec3::from_array(richtung), rad);
                let c = glam::Vec3::from_array(mittelpunkt);
                let mut spuren = Vec::new();
                {
                    let welt = lock_world(&w)?;
                    for &id in &ids {
                        let e = ent_by_index(&welt, id)?;
                        let vor = transform_of(&welt, e)?;
                        let mut nach_t = vor;
                        let hebel = glam::Vec3::from_array(vor.translation) - c;
                        nach_t.translation = (c + q.mul_vec3(hebel)).to_array();
                        nach_t.rotation =
                            (q * glam::Quat::from_array(vor.rotation)).to_array();
                        if nach_t != vor {
                            spuren.push((id, vor, nach_t));
                        }
                    }
                }
                if spuren.is_empty() {
                    return Ok(json!({ "unveraendert": true, "winkel": rad.to_degrees() }));
                }
                let beschreibung =
                    format!("Gizmo um {achse} drehen ({} Entity)", spuren.len());
                execute(
                    &k,
                    &st,
                    TransformSetCommand {
                        world: w.clone(),
                        spuren,
                        beschreibung,
                    },
                )?;
                Ok(json!({ "winkel": rad.to_degrees(), "gedreht": ids.len() }))
            },
        );
    }
    {
        let (w, st, k) = (world.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "level.gizmo.scale",
                "Auswahl auf einer Weltachse skalieren (undo-sicher): \\\n                 Faktor = Abstandquotient der Pixelstrahlen vom Gizmo- \\\n                 Anker aus; 'snap' (Standard true) rastert den Faktor auf 0,05. \\\n                 Begrenzt auf [0,01..100]; Lagen und Maßstäbe der Achse \\\n                 relativ zum Anker werden mit skaliert.",
                json!({ "typ": "object", "felder": {
                    "achse": { "typ": "string" },
                    "von": { "typ": "array" },
                    "nach": { "typ": "array" },
                    "breite": { "typ": "number" },
                    "hoehe": { "typ": "number" },
                    "snap": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let (richtung, achse) = gizmo_achse(&args)?;
                let (von, nach) = gizmo_pixel_paare(&args)?;
                let (breite, hoehe) = gizmo_mass(&args)?;
                let rastern = args
                    .get("snap")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let (kamera, ids) = gizmo_kamera_auswahl(&st)?;
                let mittelpunkt = {
                    let welt = lock_world(&w)?;
                    gizmo_mittelpunkt(&welt, &ids)?.0
                };
                let o = kamera.position.to_array();
                let r_von = crate::scene_view::pixel_strahl(&kamera, breite, hoehe, von[0], von[1])
                    .ok_or("'von' liegt in leerer Flaeche")?;
                let r_nach =
                    crate::scene_view::pixel_strahl(&kamera, breite, hoehe, nach[0], nach[1])
                        .ok_or("'nach' liegt in leerer Flaeche")?;
                let blick = kamera.forward().normalize_or_zero().to_array();
                let mut faktor = crate::scene_view::faktor_entlang_achse(
                    o,
                    r_von,
                    r_nach,
                    mittelpunkt,
                    richtung,
                    blick,
                )
                .ok_or("Skala-Zug zu nah am Anker oder Strahl entartet")?
                        .clamp(0.01, 100.0);
                if rastern {
                    faktor = snap(faktor, SKALA_RASTER).clamp(0.01, 100.0);
                }
                if faktor == 1.0 {
                    return Ok(json!({ "unveraendert": true, "faktor": 1.0 }));
                }
                let achse_idx = richtung.iter().position(|&r| r != 0.0).unwrap_or(0);
                let mut spuren = Vec::new();
                {
                    let welt = lock_world(&w)?;
                    for &id in &ids {
                        let e = ent_by_index(&welt, id)?;
                        let vor = transform_of(&welt, e)?;
                        let mut nach_t = vor;
                        nach_t.translation[achse_idx] = mittelpunkt[achse_idx]
                            + faktor * (vor.translation[achse_idx] - mittelpunkt[achse_idx]);
                        nach_t.scale[achse_idx] = vor.scale[achse_idx] * faktor;
                        if nach_t != vor {
                            spuren.push((id, vor, nach_t));
                        }
                    }
                }
                if spuren.is_empty() {
                    return Ok(json!({ "unveraendert": true, "faktor": faktor }));
                }
                let beschreibung =
                    format!("Gizmo auf {achse} skalieren ({} Entity)", spuren.len());
                execute(
                    &k,
                    &st,
                    TransformSetCommand {
                        world: w.clone(),
                        spuren,
                        beschreibung,
                    },
                )?;
                Ok(json!({ "faktor": faktor, "skaliert": ids.len() }))
            },
        );
    }
}

/// Skala-Raster der Gizmo-Skalierung (Faktor-Schritte).
const SKALA_RASTER: f32 = 0.05;

/// Gemeinsame Parameterleser der Gizmo-Werkzeuge — identische Fehler,
/// gleich gültige Eingaben, egal ob Maus oder Agentin klopft.
fn gizmo_achse(args: &serde_json::Value) -> Result<([f32; 3], &'static str), String> {
    let achse = args
        .get("achse")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'achse' fehlt (\"x\", \"y\" oder \"z\")")?;
    let richtung = match achse.to_ascii_lowercase().as_str() {
        "x" => [1.0f32, 0.0, 0.0],
        "y" => [0.0, 1.0, 0.0],
        "z" => [0.0, 0.0, 1.0],
        _ => return Err(format!("unbekannte Achse '{achse}' (x, y, z)")),
    };
    Ok((
        richtung,
        match achse.to_ascii_lowercase().as_str() {
            "x" => "x",
            "y" => "y",
            _ => "z",
        },
    ))
}

fn gizmo_pixel_paare(args: &serde_json::Value) -> Result<([f32; 2], [f32; 2]), String> {
    let zwei = |key: &str| -> Result<[f32; 2], String> {
        let a = args
            .get(key)
            .and_then(|v| v.as_array())
            .filter(|a| a.len() == 2)
            .ok_or(format!("Parameter '{key}' fehlt (erwartet [px, py])"))?;
        let k = |i: usize| -> Result<f32, String> {
            a[i].as_f64()
                .map(|v| v as f32)
                .filter(|v| v.is_finite())
                .ok_or(format!("'{key}'[{i}] keine endliche Zahl"))
        };
        Ok([k(0)?, k(1)?])
    };
    Ok((zwei("von")?, zwei("nach")?))
}

fn gizmo_mass(args: &serde_json::Value) -> Result<(f32, f32), String> {
    let mass = |key: &str| -> Result<f32, String> {
        args.get(key)
            .and_then(|v| v.as_f64())
            .filter(|v| *v > 0.0 && v.is_finite())
            .map(|v| v as f32)
            .ok_or(format!("Parameter '{key}' fehlt (positiv)"))
    };
    Ok((mass("breite")?, mass("hoehe")?))
}

fn gizmo_kamera_auswahl(
    state: &SharedEditorState,
) -> Result<(crate::EditorCamera, Vec<u32>), String> {
    let stg = crate::lock(state)?;
    let ids: Vec<u32> = stg.selection.ids().into_iter().map(|i| i as u32).collect();
    if ids.is_empty() {
        return Err("keine Entity gewaehlt — erst level.pick oder editor.selection.set".into());
    }
    Ok((stg.camera, ids))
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
    fn array_verweigert_nicht_objekte() {
        // Die Tür darf bei Müll-Argumenten ablehnen, aber nie paniken
        // (Sicherheitsphase 2026-12-13, Türen-Fund): der Index-Schreib-
        // fall `args["anzahl"]` auf Nicht-Objekten war ein Panic.
        let (ctx, _id) = welt_mit_kiste();
        for muell in [json!([]), json!("x"), json!(42), json!(true), json!(null)] {
            let e = ctx.call("level.array", muell.clone()).unwrap_err();
            assert!(e.contains("Objekt"), "{muell}: {e}");
        }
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
            "level.gizmo.get",
            "level.gizmo.drag",
            "level.gizmo.rotate",
            "level.gizmo.scale",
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

    // ── Box O: raeumliche Auswahl ──────────────────────────────────────

    fn korper(ctx: &EditorContext, name: &str, wo: [f32; 3], halbe: f32) -> u32 {
        let id = {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(
                e,
                Transform {
                    translation: wo,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.0, 1.0, 1.0],
                },
            );
            w.insert(e, Name::new(name));
            e.index()
        };
        // Die Huelle kommt durch die allgemeine ECS-Tuer — genau der
        // Weg, den eine Agentin oder ein Baukasten nehmen wuerde.
        ctx.call(
            "ecs.entity.set",
            json!({ "entity": id, "component": "PickBox",
                "wert": { "center": [0.0, 0.0, 0.0], "extent": [halbe, halbe, halbe] } }),
        )
        .unwrap();
        id
    }

    #[test]
    fn ray_aabb_sitzt_fuer_trefferin_und_verfehlerin() {
        let (o, r) = ([0.0, 0.0, -1.0], [0.0, 0.0, 1.0]);
        let (min, max) = ([-1.0, -1.0, 4.0], [1.0, 1.0, 6.0]);
        assert_eq!(ray_aabb(o, r, min, max), Some(5.0));
        assert_eq!(ray_aabb([5.0, 0.0, -1.0], r, min, max), None);
        // Start im Kasten: Eintritt bei 0.
        assert_eq!(ray_aabb([0.0, 0.0, 5.0], r, min, max), Some(0.0));
        // Rueckwaerts zaehlt nicht (t >= 0).
        assert_eq!(ray_aabb(o, [0.0, 0.0, -1.0], min, max), None);
    }

    #[test]
    fn ausgeblendete_entity_wird_nicht_gepickt() {
        // Kiste UE2: das Auge im Outliner (Component `Visible`) nimmt
        // die Entity auch aus dem Pick-Pass — dieselbe Wahrheit, die
        // die Agentin über `level.pick` sieht.
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let sichtbar = korper(&ctx, "Sichtbar", [0.0, 0.0, 10.0], 1.0);
        let versteckt = korper(&ctx, "Versteckt", [0.0, 0.0, 5.0], 1.0);
        ctx.call(
            "ecs.component.add",
            json!({ "entity": versteckt, "component": "Visible" }),
        )
        .unwrap();
        ctx.call(
            "ecs.entity.set",
            json!({ "entity": versteckt, "component": "Visible",
                "wert": { "value": false } }),
        )
        .unwrap();
        // Kamera schaut auf +Z: die nähere Huelle ist versteckt, also
        // gewinnt die fernere sichtbare.
        let out = ctx.call("level.pick", json!({})).unwrap();
        assert_eq!(out["treffer"]["entity"], json!(sichtbar));
        assert_eq!(out["treffer"]["name"], json!("Sichtbar"));
        // Wieder eingeschaltet verdeckt sie die ferne wieder.
        ctx.call(
            "ecs.entity.set",
            json!({ "entity": versteckt, "component": "Visible",
                "wert": { "value": true } }),
        )
        .unwrap();
        let out = ctx.call("level.pick", json!({})).unwrap();
        assert_eq!(out["treffer"]["entity"], json!(versteckt));
    }

    #[test]
    fn pick_trifft_die_naechste_huelle_und_waehlt() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let nah = korper(&ctx, "Nah", [0.0, 0.0, 5.0], 1.0);
        let fern = korper(&ctx, "Fern", [0.0, 0.0, 10.0], 3.0);
        // Kamera schaut auf +Z: die vordere Huelle (Eintritt t=4) gewinnt.
        let out = ctx.call("level.pick", json!({})).unwrap();
        assert_eq!(out["treffer"]["entity"], json!(nah));
        assert_eq!(out["treffer"]["name"], json!("Nah"));
        assert!((out["treffer"]["entfernung"].as_f64().unwrap() - 4.0).abs() < 1e-5);
        assert_eq!(out["auswahl"], json!([nah]));
        assert_ne!(out["treffer"]["entity"], json!(fern));
        // Ins Leere treffen leert die Auswahl (ohne additiv).
        let out = ctx
            .call("level.pick", json!({ "richtung": [0.0, 1.0, 0.0] }))
            .unwrap();
        assert_eq!(out["treffer"], serde_json::Value::Null);
        assert_eq!(out["auswahl"], json!([]));
    }

    #[test]
    fn pick_additiv_sammelt_zwei_treffer() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let a = korper(&ctx, "A", [0.0, 0.0, 5.0], 1.0);
        let c = korper(&ctx, "C", [3.0, 0.0, 10.0], 1.0);
        ctx.call("level.pick", json!({})).unwrap();
        // Diagonale Richtung trifft nur C (bei z=4..6 ist x=1.2..1.8 > 1).
        let out = ctx
            .call(
                "level.pick",
                json!({ "richtung": [0.287, 0.0, 0.957], "additiv": true }),
            )
            .unwrap();
        assert_eq!(out["treffer"]["entity"], json!(c));
        let auswahl = out["auswahl"].as_array().unwrap();
        assert!(auswahl.contains(&json!(a)) && auswahl.contains(&json!(c)));
    }

    #[test]
    fn rechteck_waehlt_alle_huellen_im_fach() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let links = korper(&ctx, "Links", [-2.0, 0.0, 8.0], 1.0);
        let rechts = korper(&ctx, "Rechts", [2.0, 0.0, 8.0], 1.0);
        let draussen = korper(&ctx, "Draussen", [15.0, 0.0, 8.0], 1.0);
        let out = ctx
            .call("level.pick.rect", json!({ "breite": 90.0, "hoehe": 60.0 }))
            .unwrap();
        assert_eq!(out["anzahl"], json!(2), "{out}");
        let auswahl = out["auswahl"].as_array().unwrap();
        assert!(auswahl.contains(&json!(links)) && auswahl.contains(&json!(rechts)));
        assert!(!auswahl.contains(&json!(draussen)));
    }

    #[test]
    fn pick_werkzeuge_sind_adressierbar_und_audit_gruen() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        for name in ["level.pick", "level.pick.rect"] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    // ── Box Z: Transform-Gizmo über Pixel ────────────────────────────

    fn kamera_vor_dem_ursprung(ctx: &EditorContext) {
        ctx.call(
            "editor.camera.set",
            json!({ "x": 0.0, "y": 0.0, "z": -10.0, "yaw": 0.0, "pitch": 0.0 }),
        )
        .unwrap();
    }

    #[test]
    fn gizmo_kennt_seinen_anker_und_wehrt_ohne_auswahl() {
        let (ctx, id) = welt_mit_kiste();
        assert!(ctx.call("level.gizmo.get", json!({})).is_err());
        for cap in [
            "level.gizmo.drag",
            "level.gizmo.rotate",
            "level.gizmo.scale",
        ] {
            assert!(
                ctx.call(
                    cap,
                    json!({ "achse": "x", "von": [0.0, 0.0], "nach": [1.0, 0.0],
                            "breite": 800.0, "hoehe": 600.0 })
                )
                .is_err(),
                "{cap} ohne Auswahl"
            );
        }
        assert!(ctx
            .call(
                "level.gizmo.drag",
                json!({ "achse": "x", "von": [0.0, 0.0], "nach": [1.0, 0.0],
                        "breite": 800.0, "hoehe": 600.0 })
            )
            .is_err());
        // Einzel-Auswahl: Mittelpunkt = seine Translation. Achtung f32:
        // 0.3 ist nicht exakt darstellbar — verglichen wird die f32-Rundreise.
        ctx.call("editor.selection.set", json!({ "ids": [id] }))
            .unwrap();
        let g = ctx.call("level.gizmo.get", json!({})).unwrap();
        assert_eq!(
            g["mittelpunkt"].as_array().unwrap()[0].as_f64().unwrap(),
            0.3f32 as f64,
            "{g}"
        );
        assert_eq!(g["mittelpunkt"][1], json!(0.0));
        assert_eq!(g["entities"], json!(1));
        // Zwei Entities: der Mittelwert — 0.5-Faktor ist exakt darstellbar.
        let zweiter = {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(
                e,
                Transform {
                    translation: [1.7, 0.0, 0.0],
                    ..Transform::default()
                },
            );
            e.index()
        };
        ctx.call("editor.selection.set", json!({ "ids": [id, zweiter] }))
            .unwrap();
        let g = ctx.call("level.gizmo.get", json!({})).unwrap();
        assert_eq!(g["mittelpunkt"][0], json!(1.0), "{g}");
        assert_eq!(g["entities"], json!(2));
        // Achse quetschen: unbekannte Achse wehrt, Historie bleibt leer.
        assert!(ctx
            .call(
                "level.gizmo.drag",
                json!({ "achse": "q", "von": [0.0, 0.0], "nach": [1.0, 0.0],
                        "breite": 800.0, "hoehe": 600.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "level.gizmo.rotate",
                json!({ "achse": "q", "von": [0.0, 0.0], "nach": [1.0, 0.0],
                        "breite": 800.0, "hoehe": 600.0 })
            )
            .is_err());
        assert!(ctx
            .call(
                "level.gizmo.scale",
                json!({ "achse": "q", "von": [0.0, 0.0], "nach": [1.0, 0.0],
                        "breite": 800.0, "hoehe": 600.0 })
            )
            .is_err());
        assert_eq!(
            ctx.call("editor.history", json!({})).unwrap()["anzahl"],
            json!(0)
        );
    }

    #[test]
    fn gizmo_drag_schiebt_auf_der_achse_und_undo_stellt_wieder_her() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let id = {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(
                e,
                Transform {
                    translation: [0.0, 0.0, 0.0],
                    ..Transform::default()
                },
            );
            w.insert(e, Name::new("Origin"));
            e.index()
        };
        kamera_vor_dem_ursprung(&ctx);
        ctx.call("editor.selection.set", json!({ "ids": [id] }))
            .unwrap();
        // Kamera schaut +z, Bildrechts zeigt nach Welt-(1,0,0)? rechts =
        // vor x Y = (0,0,1) x (0,1,0) = (-1,0,0): Welt-X erscheint links.
        // Also: Pixel nach LINKS ziehen => positiver X-Vorschub.
        let drag = |px: [f32; 2]| {
            ctx.call(
                "level.gizmo.drag",
                json!({ "achse": "x", "von": [400.0, 300.0], "nach": px,
                        "breite": 800.0, "hoehe": 600.0, "snap": false }),
            )
            .unwrap()
        };
        let erster = drag([300.0, 300.0]);
        assert!(erster["vorschub"].as_f64().unwrap() > 0.0, "{erster}");
        let nach = tf(&ctx, id);
        assert!(nach.translation[0] > 0.0, "{nach:?}");
        assert_eq!(nach.translation[1], 0.0, "nur die Achse");
        assert_eq!(nach.translation[2], 0.0, "nur die Achse");
        // Determinismus: Undo, gleicher Drag, bitgleiches Ergebnis.
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(tf(&ctx, id).translation, [0.0, 0.0, 0.0]);
        let zweiter = drag([300.0, 300.0]);
        assert_eq!(erster, zweiter, "gleiche Eingabe, gleiches Ergebnis");
        // Redo stellt exakt die erste Lage wieder her.
        ctx.call("editor.undo", json!({})).unwrap();
        ctx.call("editor.redo", json!({})).unwrap();
        assert_eq!(tf(&ctx, id), nach);
        // Ein Drag = EIN Historien-Eintrag (undo/redo zaehlen nicht).
        let hist = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(hist, 1, "{hist}");
    }

    #[test]
    fn gizmo_drag_rastet_aufs_raster() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let id = {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(
                e,
                Transform {
                    translation: [0.0, 0.0, 0.0],
                    ..Transform::default()
                },
            );
            e.index()
        };
        kamera_vor_dem_ursprung(&ctx);
        ctx.call("editor.selection.set", json!({ "ids": [id] }))
            .unwrap();
        ctx.call("level.snap.set", json!({ "pos": 0.5, "rot": 0.0 }))
            .unwrap();
        // Groesserer Zug, damit der Snap sicher eine Zelle trifft.
        let aus = ctx
            .call(
                "level.gizmo.drag",
                json!({ "achse": "x", "von": [400.0, 300.0], "nach": [150.0, 300.0],
                        "breite": 800.0, "hoehe": 600.0 }),
            )
            .unwrap();
        if aus["unveraendert"].as_bool().unwrap_or(false) {
            // Rarfall: Vorschub schnappte zurueck auf 0 — dann ist Rasten bewiesen.
            assert_eq!(tf(&ctx, id).translation[0], 0.0);
            return;
        }
        let x = tf(&ctx, id).translation[0];
        assert_ne!(x, 0.0, "{aus}");
        let halbzellen = x / 0.5;
        assert_eq!(halbzellen, halbzellen.round(), "{x} muss auf 0.5 rasten");
    }

    // ── Box AA: Drehen und Skalieren über Pixel ──────────────────────

    /// Viewport-Pixel eines Welt Punkts für die 1000×1000-Probe-Kamera
    /// (steht bei (0,0,-10) und blickt nach +Z).
    fn sonde_px(welt: [f32; 3]) -> [f32; 2] {
        let c = crate::EditorCamera::new(glam::Vec3::new(0.0, 0.0, -10.0));
        crate::scene_view::pixel_aus_welt(&c, 1000.0, 1000.0, welt).expect("sichtbar")
    }

    fn dreh_zwei(ctx: &EditorContext, von: [f32; 2], nach: [f32; 2]) -> serde_json::Value {
        ctx.call(
            "level.gizmo.rotate",
            json!({ "achse": "z", "von": von, "nach": nach,
                    "breite": 1000.0, "hoehe": 1000.0 }),
        )
        .unwrap()
    }

    #[test]
    fn gizmo_dreht_rechtshaendig_und_undo_stellt_wieder_her() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let id = {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(
                e,
                Transform {
                    translation: [1.0, 0.0, 0.0],
                    ..Transform::default()
                },
            );
            e.index()
        };
        kamera_vor_dem_ursprung(&ctx);
        ctx.call("level.snap.set", json!({ "pos": 0.0, "rot": 15.0 }))
            .unwrap();
        ctx.call("editor.selection.set", json!({ "ids": [id] }))
            .unwrap();
        // Strahlen zu (3,0,0) und (3,3,0) von (0,0,-10): in der XY-Ebene
        // (3,0) nach (3,3) — exakt 45 Grad von rechts nach links um +Z.
        let aus = dreh_zwei(&ctx, sonde_px([3.0, 0.0, 0.0]), sonde_px([3.0, 3.0, 0.0]));
        let winkel = aus["winkel"].as_f64().unwrap();
        assert!((winkel - 45.0).abs() < 1e-2, "{aus}");
        let nach = tf(&ctx, id);
        // Eigenes Zentrum: die Translation bleibt liegen, nur die Drehung.
        assert_eq!(nach.translation, [1.0, 0.0, 0.0]);
        let soll = glam::Quat::from_axis_angle(glam::Vec3::Z, 45f32.to_radians()).to_array();
        for k in 0..4 {
            assert!(
                (nach.rotation[k] - soll[k]).abs() < 1e-5,
                "Quat {k}: {:?} vs {:?}",
                nach.rotation,
                soll
            );
        }
        // Undo stellt die Ausgangslage bitgenau her, Redo die Drehung.
        ctx.call("editor.undo", json!({})).unwrap();
        let vor = tf(&ctx, id);
        assert_eq!(vor.rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(vor.translation, [1.0, 0.0, 0.0]);
        ctx.call("editor.redo", json!({})).unwrap();
        assert_eq!(tf(&ctx, id), nach);
        assert_eq!(
            ctx.call("editor.history", json!({})).unwrap()["anzahl"],
            json!(1),
            "ein Zug, ein Eintrag"
        );
    }

    #[test]
    fn gizmo_dreht_mehrere_um_gemeinsamen_anker() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let (a, b) = {
            let mut w = ctx.world.lock().unwrap();
            let make = |w: &mut World, x: f32| {
                let e = w.spawn();
                w.insert(
                    e,
                    Transform {
                        translation: [x, 0.0, 0.0],
                        ..Transform::default()
                    },
                );
                e.index()
            };
            (make(&mut w, 1.0), make(&mut w, 2.0))
        };
        kamera_vor_dem_ursprung(&ctx);
        ctx.call("level.snap.set", json!({ "pos": 0.0, "rot": 90.0 }))
            .unwrap();
        ctx.call("editor.selection.set", json!({ "ids": [a, b] }))
            .unwrap();
        // Anker ist (1.5,0,0). Strahlen um 90 Grad verpiegelt: Punkt
        // (3.5,0,0) -> Richtung (2,0,10); Punkt (1.5,2,0) -> (0,2,10):
        // Ebenenprojektion senkrecht Z: (2,0) nach (0,2) = +90 Grad.
        let aus = dreh_zwei(&ctx, sonde_px([3.5, 0.0, 0.0]), sonde_px([1.5, 2.0, 0.0]));
        let winkel = aus["winkel"].as_f64().unwrap();
        assert!((winkel - 90.0).abs() < 1e-2, "{aus}");
        // Rechtshand um +Z: Relativvektoren (−0.5,0) und (+0.5,0) werden
        // zu (0,−0.5) rotiert? q=90°: (x,y)->(−y,x). Also a: 1.5+0=1.5, y=−0.5.
        let ta = tf(&ctx, a).translation;
        let tb = tf(&ctx, b).translation;
        for (got, want) in [(ta, [1.5, -0.5, 0.0]), (tb, [1.5, 0.5, 0.0])] {
            for k in 0..3 {
                assert!((got[k] - want[k]).abs() < 1e-4, "{got:?} vs {want:?}");
            }
        }
    }

    #[test]
    fn gizmo_skaliert_faktor_mit_ankerhebel_und_klemmt() {
        let ctx = EditorContext::new(glam::Vec3::ZERO);
        let (a, b) = {
            let mut w = ctx.world.lock().unwrap();
            let make = |w: &mut World, x: f32| {
                let e = w.spawn();
                w.insert(
                    e,
                    Transform {
                        translation: [x, 0.0, 0.0],
                        ..Transform::default()
                    },
                );
                e.index()
            };
            (make(&mut w, 1.0), make(&mut w, 2.0))
        };
        kamera_vor_dem_ursprung(&ctx);
        ctx.call("editor.selection.set", json!({ "ids": [a, b] }))
            .unwrap();
        // Anker (1.5,0,0). Zug von (3.5,0,0) (Abstand +2) nach
        // (5.5,0,0) (Abstand +4): Faktor exakt 2.
        let faktor_zug = |ziel: [f32; 3]| {
            ctx.call(
                "level.gizmo.scale",
                json!({ "achse": "x", "von": sonde_px([3.5, 0.0, 0.0]),
                        "nach": sonde_px(ziel), "breite": 1000.0, "hoehe": 1000.0 }),
            )
            .unwrap()
        };
        let aus = faktor_zug([5.5, 0.0, 0.0]);
        let f = aus["faktor"].as_f64().unwrap();
        assert!((f - 2.0).abs() < 1e-3, "{aus}");
        let (ta, tb) = (tf(&ctx, a), tf(&ctx, b));
        assert!((ta.translation[0] - 0.5).abs() < 1e-3, "{ta:?}");
        assert!((tb.translation[0] - 2.5).abs() < 1e-3, "{tb:?}");
        assert!((ta.scale[0] - 2.0).abs() < 1e-3, "{ta:?}");
        assert_eq!(ta.scale[1], 1.0, "nur die Achse");
        assert_eq!(ta.translation[1], 0.0, "nur die Achse");
        // Determinismus: Undo, derselbe Zug, bitgleiches JSON.
        ctx.call("editor.undo", json!({})).unwrap();
        let zweiter = faktor_zug([5.5, 0.0, 0.0]);
        assert_eq!(aus, zweiter);
        // Klemme: Zug über den Anker hinaus in die Negativseite darf
        // nicht invertieren — unterste Grenze 0,01.
        ctx.call("editor.undo", json!({})).unwrap();
        let klemme = faktor_zug([0.5, 0.0, 0.0]);
        let fk = klemme["faktor"].as_f64().unwrap();
        assert!((fk - 0.01).abs() < 1e-6, "{klemme}");
        assert!(tf(&ctx, a).scale[0] > 0.0);
    }
}
