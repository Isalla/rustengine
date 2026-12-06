//! Navigations-Editor (M11 Breite, Box S): Begehbarkkeits-Raster mit
//! deterministischem A*-Kern als Dokument, ein Vorschau-Pfad und
//! Navigations-Werkzeuge ueber die Naht (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Navigations-Panel knopft, ist als
//! `nav.*`-Werkzeug adressierbar — Panel, Konsole und Agentin nutzen
//! denselben Weg durch die Registry. Strukturelle Editen (Raster anlegen,
//! Blockieren/Aufloesen, Welt uebernehmen, Demo, Laden) laufen durch den
//! Historien-Stapel und sind undo-sicher; Pfad-Suchen ist eine Anfrage
//! und schreibt bewusst keinen Historien-Eintrag.
//!
//! Der Kern ist reine CPU-Referenz (Paritaets-Doktrin): gleiche Zahlen
//! in Test, CI und Release-Bau, ohne Geraet oder Zufall. Kosten sind
//! ganzzahlig (gerade 10, diagonal 14) mit Octile-Heuristik; die
//! Nachbarschaftsreihenfolge und der Heap-Tiefbruch ueber die
//! Zellnummer machen den Suchlauf streng reproduzierbar. Diagonalen
//! schneiden keine Ecken. Der gefundene Pfad wird per
//! Sichtlinien-Ziehen geglaettet.
//!
//! Die Laufzeitseite (ein Agent-System folgt dem Pfad durch die Welt)
//! ist bewusst noch offen und wie die Viewport-Gizmos als eigener
//! Schritt gemerkt; dieser Kasten liefert das entwerfbare,
//! agentin-adressierbare Navigationsgitter und seinen ehrlichen Finder.
//!
//! Sperr-Disziplin wie in [`crate::audio`] und [`crate::behavior`]:
//! Dokument-Sperre immer frei, ehe Vorschau- oder Stapel-Sperre
//! genommen wird — die Reihenfolge bildet keinen Zyklus.

use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::collections::BinaryHeap;
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_core::transform::Transform;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::outliner::SharedWorld;
use crate::undo::{Command, CommandStack, SharedCommandStack};
use crate::workspace::Workspace;
use crate::{EditorState, SharedEditorState};

// ── Kern: Raster und A* (CPU-Referenz) ─────────────────────────────────

/// Begehbarkkeits-Raster auf der XZ-Ebene: Zellenfeste, Rastermasche,
/// Ursprung und eine Blockliste. Rein datenhaltig und deterministisch.
#[derive(Clone, Debug, PartialEq)]
pub struct NavGrid {
    pub columns: u32,
    pub rows: u32,
    /// Kantenlaenge einer Zelle in Welteinheiten.
    pub cell: f32,
    /// Weltkoordinaten (x, z) der linken unteren Ecke des Rasters.
    pub origin: [f32; 2],
    blocked: Vec<bool>,
}

/// Die acht Nachbarn in fester Reihenfolge (Nord, NO, Ost, SO, S, SW,
/// West, NW) mit ganzzahligen Kosten: gerade 10, diagonal 14.
const NACHBARN: [(i32, i32, u32); 8] = [
    (0, -1, 10),
    (1, -1, 14),
    (1, 0, 10),
    (1, 1, 14),
    (0, 1, 10),
    (-1, 1, 14),
    (-1, 0, 10),
    (-1, -1, 14),
];

impl NavGrid {
    /// Leeres, begehbares Raster.
    pub fn new(columns: u32, rows: u32, cell: f32, origin: [f32; 2]) -> Self {
        Self {
            columns,
            rows,
            cell,
            origin,
            blocked: vec![false; (columns as usize) * (rows as usize)],
        }
    }

    fn index(&self, cx: u32, cy: u32) -> usize {
        (cy * self.columns + cx) as usize
    }

    /// Ist die Zelle blockiert? Ausserhalb des Rasters gilt blockiert.
    pub fn is_blocked(&self, cx: u32, cy: u32) -> bool {
        if cx >= self.columns || cy >= self.rows {
            return true;
        }
        self.blocked[self.index(cx, cy)]
    }

    fn blocked_i64(&self, x: i64, y: i64) -> bool {
        if x < 0 || y < 0 || x >= self.columns as i64 || y >= self.rows as i64 {
            return true;
        }
        self.blocked[x as usize + (y as usize) * self.columns as usize]
    }

    pub fn set_blocked(&mut self, cx: u32, cy: u32, wert: bool) {
        if cx < self.columns && cy < self.rows {
            let i = self.index(cx, cy);
            self.blocked[i] = wert;
        }
    }

    /// Zahl der blockierten Zellen.
    pub fn blocked_count(&self) -> usize {
        self.blocked.iter().filter(|b| **b).count()
    }

    /// Weltkoordinaten in Zellkoordinaten; `None` ausserhalb.
    pub fn cell_of(&self, p: [f32; 2]) -> Option<(u32, u32)> {
        if self.cell <= 0.0 || self.columns == 0 || self.rows == 0 {
            return None;
        }
        let fx = (p[0] - self.origin[0]) / self.cell;
        let fz = (p[1] - self.origin[1]) / self.cell;
        if fx < 0.0 || fz < 0.0 {
            return None;
        }
        let cx = fx.floor() as u32;
        let cy = fz.floor() as u32;
        if cx >= self.columns || cy >= self.rows {
            return None;
        }
        Some((cx, cy))
    }

    /// Mittelpunkt einer Zelle in Weltkoordinaten.
    pub fn center(&self, cx: u32, cy: u32) -> [f32; 2] {
        [
            self.origin[0] + (cx as f32 + 0.5) * self.cell,
            self.origin[1] + (cy as f32 + 0.5) * self.cell,
        ]
    }

    /// Rechteck aus Zellkoordinaten blockieren (inklusive Ecken).
    pub fn block_rect(&mut self, min: [u32; 2], max: [u32; 2]) {
        if self.columns == 0 || self.rows == 0 {
            return;
        }
        for cy in min[1].min(self.rows - 1)..=max[1].min(self.rows - 1) {
            for cx in min[0].min(self.columns - 1)..=max[0].min(self.columns - 1) {
                let i = self.index(cx, cy);
                self.blocked[i] = true;
            }
        }
    }

    /// Rechteck aus Zellkoordinaten aufloesen (inklusive Ecken).
    pub fn clear_rect(&mut self, min: [u32; 2], max: [u32; 2]) {
        if self.columns == 0 || self.rows == 0 {
            return;
        }
        for cy in min[1].min(self.rows - 1)..=max[1].min(self.rows - 1) {
            for cx in min[0].min(self.columns - 1)..=max[0].min(self.columns - 1) {
                let i = self.index(cx, cy);
                self.blocked[i] = false;
            }
        }
    }

    /// Freie Sicht zwischen zwei Zellmittelpunkten? Bresenham ueber
    /// alle beruehrten Zellen; blockiert jede davon, keine Sicht.
    pub fn line_free(&self, a: (u32, u32), b: (u32, u32)) -> bool {
        let (mut x, mut y) = (a.0 as i64, a.1 as i64);
        let (tx, ty) = (b.0 as i64, b.1 as i64);
        let dx = (tx - x).abs();
        let dy = -(ty - y).abs();
        let sx = if tx > x { 1 } else { -1 };
        let sy = if ty > y { 1 } else { -1 };
        let mut err = dx + dy;
        loop {
            if self.blocked_i64(x, y) {
                return false;
            }
            if x == tx && y == ty {
                return true;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }

    /// Octile-Heuristik (zulässig, da 14 ≈ 10·√2 nach unten gerundet).
    fn heuristik(ax: i64, ay: i64, bx: i64, by: i64) -> u32 {
        let dx = (ax - bx).abs();
        let dy = (ay - by).abs();
        (10 * (dx + dy) - 6 * dx.min(dy)) as u32
    }

    /// A* ueber Zellzentren: `Some(Punktfolge in Weltkoordinaten,
    /// geglaettet)` oder `None` (ausserhalb, blockiert, unerreichbar).
    pub fn find_path(&self, start: [f32; 2], goal: [f32; 2]) -> Option<Vec<[f32; 2]>> {
        let a = self.cell_of(start)?;
        let b = self.cell_of(goal)?;
        if self.is_blocked(a.0, a.1) || self.is_blocked(b.0, b.1) {
            return None;
        }
        if a == b {
            return Some(vec![self.center(a.0, a.1)]);
        }
        let n = (self.columns as usize) * (self.rows as usize);
        let mut g = vec![u32::MAX; n];
        let mut came = vec![usize::MAX; n];
        let mut closed = vec![false; n];
        let mut open: BinaryHeap<Reverse<(u32, u32, usize)>> = BinaryHeap::new();
        let start_i = self.index(a.0, a.1);
        let h0 = Self::heuristik(a.0 as i64, a.1 as i64, b.0 as i64, b.1 as i64);
        g[start_i] = 0;
        open.push(Reverse((h0, h0, start_i)));
        let ziel_i = self.index(b.0, b.1);
        while let Some(Reverse((f, _, idx))) = open.pop() {
            if closed[idx] {
                continue;
            }
            let cx = (idx % self.columns as usize) as i32;
            let cy = (idx / self.columns as usize) as i32;
            // Veraltete Heap-Eingaenge erkennt man an zu hohen F-Kosten;
            // sie duerfen die Zelle nicht schliessen.
            let h_aktuell = Self::heuristik(cx as i64, cy as i64, b.0 as i64, b.1 as i64);
            if f != g[idx].saturating_add(h_aktuell) {
                continue;
            }
            closed[idx] = true;
            if idx == ziel_i {
                break;
            }
            for (dx, dy, kosten) in NACHBARN {
                let (nx, ny) = (cx + dx, cy + dy);
                if self.blocked_i64(nx as i64, ny as i64) {
                    continue;
                }
                // Keine Eckensprünge: Diagonale nur mit zwei freien Seiten.
                if dx != 0
                    && dy != 0
                    && (self.blocked_i64((cx + dx) as i64, cy as i64)
                        || self.blocked_i64(cx as i64, (cy + dy) as i64))
                {
                    continue;
                }
                let ni = nx as usize + (ny as usize) * self.columns as usize;
                if closed[ni] {
                    continue;
                }
                let ng = g[idx].saturating_add(kosten);
                if ng < g[ni] {
                    g[ni] = ng;
                    came[ni] = idx;
                    let h = Self::heuristik(nx as i64, ny as i64, b.0 as i64, b.1 as i64);
                    open.push(Reverse((ng + h, h, ni)));
                }
            }
        }
        if came[ziel_i] == usize::MAX {
            return None;
        }
        let mut zellen = Vec::new();
        let mut cur = ziel_i;
        while cur != usize::MAX {
            zellen.push((
                (cur % self.columns as usize) as u32,
                (cur / self.columns as usize) as u32,
            ));
            if cur == start_i {
                break;
            }
            cur = came[cur];
        }
        zellen.reverse();
        Some(
            self.glaette(&zellen)
                .iter()
                .map(|&(x, y)| self.center(x, y))
                .collect(),
        )
    }

    /// Sichtlinien-Ziehen: hält Anker, schiebt den weitesten sichtbaren
    /// Punkt vorwaerts — macht aus der Zelltreppe eine Kette von
    /// Eckpunkten. Deterministisch und stabil.
    pub fn glaette(&self, zellen: &[(u32, u32)]) -> Vec<(u32, u32)> {
        if zellen.len() < 3 {
            return zellen.to_vec();
        }
        let mut out = vec![zellen[0]];
        let mut anker = 0usize;
        while anker + 1 < zellen.len() {
            let mut weiteste = anker + 1;
            for j in (anker + 2)..zellen.len() {
                if self.line_free(zellen[anker], zellen[j]) {
                    weiteste = j;
                } else {
                    break;
                }
            }
            out.push(zellen[weiteste]);
            anker = weiteste;
        }
        out
    }
}

// ── Dokument ────────────────────────────────────────────────────────────

/// Das Navigations-Dokument: Rastermasche und Blockliste als reine
/// Daten, klonbar fuer Undo; zum Suchen wird daraus der [`NavGrid`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NavDoc {
    pub columns: u32,
    pub rows: u32,
    pub cell: f32,
    pub origin: [f32; 2],
    pub blocked: BTreeSet<[u32; 2]>,
}

impl NavDoc {
    /// Raster aus dem Dokument bauen und Blockliste anlegen.
    pub fn grid(&self) -> NavGrid {
        let mut g = NavGrid::new(self.columns, self.rows, self.cell, self.origin);
        for &[cx, cy] in &self.blocked {
            g.set_blocked(cx, cy, true);
        }
        g
    }

    /// Zahl der blockierten Zellen.
    pub fn blocked_count(&self) -> usize {
        self.blocked.len()
    }

    /// Prüfbericht ohne zu aendern: masche positiv, Groesse im Rahmen,
    /// blockierte Zellen innerhalb des Rasters.
    pub fn pruefe(&self) -> Vec<String> {
        let mut probleme = Vec::new();
        if self.columns == 0 || self.rows == 0 {
            probleme.push("kein Raster — erst nav.new oder nav.demo".into());
        }
        if self.columns > 1024 || self.rows > 1024 {
            probleme.push("Raster zu gross (max. 1024 x 1024)".into());
        }
        if self.cell <= 0.0 || self.cell.is_nan() {
            probleme.push("Rastermasche muss positiv sein".into());
        }
        let ausserhalb = self
            .blocked
            .iter()
            .filter(|&&[cx, cy]| cx >= self.columns || cy >= self.rows)
            .count();
        if ausserhalb > 0 {
            probleme.push(format!(
                "{ausserhalb} blockierte Zellen liegen ausserhalb des Rasters"
            ));
        }
        probleme
    }
}

/// Die letzte Pfad-Anfrage: fuers Panel, kein Historieneintrag.
#[derive(Clone, Debug, Default)]
pub struct NavPreview {
    pub path: Vec<[f32; 2]>,
    pub status: String,
}

pub type SharedNavDoc = Arc<Mutex<NavDoc>>;
pub type SharedNavPreview = Arc<Mutex<NavPreview>>;

fn lock_doc(d: &SharedNavDoc) -> Result<MutexGuard<'_, NavDoc>, String> {
    d.lock().map_err(|_| "Nav-Sperre vergiftet".to_string())
}

fn lock_preview(p: &SharedNavPreview) -> Result<MutexGuard<'_, NavPreview>, String> {
    p.lock()
        .map_err(|_| "Nav-Vorschau-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

// ── Undo-Befehl ──────────────────────────────────────────────────────────

/// Dokument von `vorher` auf `nachher` setzen (und zurueck).
pub struct NavEditCommand {
    doc: SharedNavDoc,
    vorher: Box<NavDoc>,
    nachher: Box<NavDoc>,
    beschreibung: String,
}

impl Command<EditorState> for NavEditCommand {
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
pub fn nav_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-nav-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "nav.".into(),
        summary: "Navigations-Editor: Begehbarkkeits-Raster, A*-Kern, \
                  Vorschau-Pfad auf der XZ-Ebene"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `nav.*`-Werkzeuge und das
/// Navigations-Panel ueber die Naht.
pub struct NavPlugin {
    desc: PluginDescriptor,
    doc: SharedNavDoc,
    preview: SharedNavPreview,
    workspace: Arc<Workspace>,
    world: SharedWorld,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
}

impl NavPlugin {
    pub fn new(
        doc: SharedNavDoc,
        preview: SharedNavPreview,
        workspace: Arc<Workspace>,
        world: SharedWorld,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: nav_descriptor(),
            doc,
            preview,
            workspace,
            world,
            state,
            stack,
        }
    }
}

impl EnginePlugin for NavPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_nav_tools(
            &mut seam,
            self.doc.clone(),
            self.preview.clone(),
            self.workspace.clone(),
            self.world.clone(),
            self.state.clone(),
            self.stack.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "nav".into(),
                title: "Navigation".into(),
                capabilities: vec!["nav.get".into(), "nav.demo".into(), "nav.path".into()],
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
    doc: &SharedNavDoc,
    state: &SharedEditorState,
    stack: &SharedCommandStack<EditorState>,
    beschreibung: &str,
    was: impl FnOnce(&mut NavDoc) -> Result<Value, String>,
) -> Result<Value, String> {
    let vorher = lock_doc(doc)?.clone();
    let mut nachher = vorher.clone();
    let ergebnis = was(&mut nachher)?;
    execute(
        stack,
        state,
        NavEditCommand {
            doc: doc.clone(),
            vorher: Box::new(vorher),
            nachher: Box::new(nachher),
            beschreibung: beschreibung.into(),
        },
    )?;
    Ok(ergebnis)
}

/// Demo-Raster: 24 x 24 mit einer Mauer (Spalte 11) und einer Luecke
/// (Zeile 12), damit der Pfad eine Ausweichstelle zeigt.
fn demo_doc() -> NavDoc {
    let mut blocked = BTreeSet::new();
    for y in 0..24u32 {
        if y != 12 {
            blocked.insert([11, y]);
        }
    }
    NavDoc {
        columns: 24,
        rows: 24,
        cell: 1.0,
        origin: [0.0, 0.0],
        blocked,
    }
}

/// Punktlaenge eines Pfads (Luftlinie ueber die Punkte).
fn pfad_laenge(pfad: &[[f32; 2]]) -> f32 {
    pfad.windows(2)
        .map(|w| {
            let dx = w[1][0] - w[0][0];
            let dy = w[1][1] - w[0][1];
            (dx * dx + dy * dy).sqrt()
        })
        .sum()
}

/// Welt Punkt zu Zellkoordinaten, dabei ins Raster gequetscht —
/// fuer Welt-Huellen, die ueber den Rand hinausragen.
fn klemme_zelle(g: &NavGrid, p: [f32; 2]) -> [u32; 2] {
    if g.columns == 0 || g.rows == 0 || g.cell <= 0.0 {
        return [0, 0];
    }
    let fx = ((p[0] - g.origin[0]) / g.cell).floor();
    let fz = ((p[1] - g.origin[1]) / g.cell).floor();
    let cx = fx.clamp(0.0, (g.columns - 1) as f32) as u32;
    let cy = fz.clamp(0.0, (g.rows - 1) as f32) as u32;
    [cx, cy]
}

/// Blockierte Zellen als sortierte Liste (fuer Dokument und JSON).
fn sammle_blockierte(g: &NavGrid) -> BTreeSet<[u32; 2]> {
    (0..g.columns)
        .flat_map(|x| (0..g.rows).map(move |y| [x, y]))
        .filter(|&[x, y]| g.is_blocked(x, y))
        .collect()
}

/// Zwei-Weltkoordinaten-Feld lesen.
fn vektor_feld(args: &Value, feld: &str) -> Result<[f32; 2], String> {
    let v = args
        .get(feld)
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 2)
        .ok_or_else(|| format!("Parameter '{feld}' fehlt (erwartet [x, z])"))?;
    let x = v[0]
        .as_f64()
        .ok_or_else(|| format!("'{feld}'[0] keine Zahl"))? as f32;
    let z = v[1]
        .as_f64()
        .ok_or_else(|| format!("'{feld}'[1] keine Zahl"))? as f32;
    Ok([x, z])
}

/// Zwei-Zellkoordinaten-Feld lesen.
fn zell_feld(args: &Value, feld: &str) -> Result<[u32; 2], String> {
    let v = args
        .get(feld)
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 2)
        .ok_or_else(|| format!("Parameter '{feld}' fehlt (erwartet [x, y])"))?;
    let x = v[0]
        .as_u64()
        .ok_or_else(|| format!("'{feld}'[0] keine Zahl"))? as u32;
    let y = v[1]
        .as_u64()
        .ok_or_else(|| format!("'{feld}'[1] keine Zahl"))? as u32;
    Ok([x, y])
}

/// Haengt die Navigations-Werkzeuge an die Naht.
#[allow(clippy::too_many_arguments)]
pub fn register_nav_tools(
    seam: &mut Seam,
    doc: SharedNavDoc,
    preview: SharedNavPreview,
    workspace: Arc<Workspace>,
    world: SharedWorld,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
) {
    {
        let (d, p) = (doc.clone(), preview.clone());
        seam.register(
            ToolSpec::simple("nav.get", "Raster, Blockliste und letzter Pfad"),
            move |_| {
                let dokument = {
                    let doc = lock_doc(&d)?;
                    json!({
                        "columns": doc.columns,
                        "rows": doc.rows,
                        "cell": doc.cell,
                        "origin": doc.origin,
                        "blockierte_zellen": doc.blocked_count(),
                        "blockiert": doc
                            .blocked
                            .iter()
                            .take(4096)
                            .map(|&z| json!(z))
                            .collect::<Vec<_>>(),
                    })
                };
                let vorschau = lock_preview(&p)?;
                Ok(json!({
                    "columns": dokument["columns"],
                    "rows": dokument["rows"],
                    "cell": dokument["cell"],
                    "origin": dokument["origin"],
                    "blockierte_zellen": dokument["blockierte_zellen"],
                    "blockiert": dokument["blockiert"],
                    "pfad": {
                        "punkte": vorschau.path.len(),
                        "laenge": pfad_laenge(&vorschau.path),
                        "status": vorschau.status,
                        "liste": vorschau
                            .path
                            .iter()
                            .take(128)
                            .map(|&p| json!(p))
                            .collect::<Vec<_>>(),
                    },
                }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "nav.new",
                "Raster anlegen: 'columns', 'rows', 'cell', optional 'origin' [x, z]",
                json!({ "typ": "object", "felder": {
                    "columns": { "typ": "integer" },
                    "rows": { "typ": "integer" },
                    "cell": { "typ": "number" },
                    "origin": { "typ": "array" }
                } }),
            ),
            move |args| {
                let columns = args
                    .get("columns")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'columns' fehlt")? as u32;
                let rows = args
                    .get("rows")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'rows' fehlt")? as u32;
                let cell = args
                    .get("cell")
                    .and_then(|v| v.as_f64())
                    .filter(|v| *v > 0.0)
                    .ok_or("Parameter 'cell' fehlt (positiv)")? as f32;
                let origin = args
                    .get("origin")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 2)
                    .and_then(|a| Some([a[0].as_f64()? as f32, a[1].as_f64()? as f32]))
                    .unwrap_or([0.0, 0.0]);
                edit(&d, &st, &k, "Raster anlegen", move |doc| {
                    doc.columns = columns;
                    doc.rows = rows;
                    doc.cell = cell;
                    doc.origin = origin;
                    doc.blocked.clear();
                    Ok(json!({ "columns": columns, "rows": rows, "cell": cell }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "nav.block.rect",
                "Rechteck blockieren (inklusive Ecken): 'min' [x,y], 'max' [x,y]",
                json!({ "typ": "object", "felder": {
                    "min": { "typ": "array" },
                    "max": { "typ": "array" }
                } }),
            ),
            move |args| {
                let min = zell_feld(&args, "min")?;
                let max = zell_feld(&args, "max")?;
                edit(&d, &st, &k, "Rechteck blockieren", move |doc| {
                    let mut g = doc.grid();
                    g.block_rect(min, max);
                    doc.blocked = sammle_blockierte(&g);
                    Ok(json!({ "blockierte_zellen": doc.blocked_count() }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "nav.unblock.rect",
                "Rechteck aufloesen (inklusive Ecken): 'min' [x,y], 'max' [x,y]",
                json!({ "typ": "object", "felder": {
                    "min": { "typ": "array" },
                    "max": { "typ": "array" }
                } }),
            ),
            move |args| {
                let min = zell_feld(&args, "min")?;
                let max = zell_feld(&args, "max")?;
                edit(&d, &st, &k, "Rechteck aufloesen", move |doc| {
                    let mut g = doc.grid();
                    g.clear_rect(min, max);
                    doc.blocked = sammle_blockierte(&g);
                    Ok(json!({ "blockierte_zellen": doc.blocked_count() }))
                })
            },
        );
    }
    {
        let (d, st, k, w) = (doc.clone(), state.clone(), stack.clone(), world.clone());
        seam.register(
            ToolSpec::new(
                "nav.build.world",
                "Blockliste aus den PickBox-Huellen der Welt aufbauen (XZ-Ebene); \
                 optionale Rand-Zugabe 'marge'",
                json!({ "typ": "object", "felder": { "marge": { "typ": "number" } } }),
            ),
            move |args| {
                let marge = args.get("marge").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                // Welt zuerst scannen und die Sperre frei geben, ehe
                // Dokument- und Stapel-Sperre folgen (feste Reihenfolge).
                let huellen = {
                    let welt = w.lock().map_err(|_| "Welt-Sperre vergiftet".to_string())?;
                    let mut liste = Vec::new();
                    for e in welt.entities() {
                        let (Some(h), Some(tf)) = (
                            welt.get::<crate::level::PickBox>(e),
                            welt.get::<Transform>(e),
                        ) else {
                            continue;
                        };
                        let x = tf.translation[0] + h.center[0];
                        let z = tf.translation[2] + h.center[2];
                        let hx = h.extent[0] + marge;
                        let hz = h.extent[2] + marge;
                        liste.push(([x - hx, z - hz], [x + hx, z + hz]));
                    }
                    liste
                };
                if huellen.is_empty() {
                    return Err("keine Entity mit Transform und PickBox-Huelle in der Welt".into());
                }
                let anzahl = huellen.len();
                edit(&d, &st, &k, "Raster aus Welt bauen", move |doc| {
                    let mut g = doc.grid();
                    for (min_p, max_p) in &huellen {
                        let min = klemme_zelle(&g, *min_p);
                        let max = klemme_zelle(&g, *max_p);
                        g.block_rect(min, max);
                    }
                    doc.blocked = sammle_blockierte(&g);
                    Ok(json!({
                        "huellen_uebernommen": anzahl,
                        "blockierte_zellen": doc.blocked_count(),
                    }))
                })
            },
        );
    }
    {
        let (d, p) = (doc.clone(), preview.clone());
        seam.register(
            ToolSpec::new(
                "nav.path",
                "A*-Pfad zwischen 'start' [x, z] und 'ziel' [x, z] in Welteinheiten; \
                 kein Historien-Eintrag",
                json!({ "typ": "object", "felder": {
                    "start": { "typ": "array" },
                    "ziel": { "typ": "array" }
                } }),
            ),
            move |args| {
                let start = vektor_feld(&args, "start")?;
                let ziel = vektor_feld(&args, "ziel")?;
                let grid = lock_doc(&d)?.grid();
                match grid.find_path(start, ziel) {
                    Some(pfad) => {
                        let laenge = pfad_laenge(&pfad);
                        let punkte = pfad.len();
                        *lock_preview(&p)? = NavPreview {
                            path: pfad.clone(),
                            status: format!("Pfad ueber {punkte} Punkte"),
                        };
                        Ok(json!({
                            "punkte": punkte,
                            "laenge": laenge,
                            "pfad": pfad.iter().take(32).copied().collect::<Vec<_>>(),
                        }))
                    }
                    None => {
                        *lock_preview(&p)? = NavPreview {
                            path: Vec::new(),
                            status:
                                "kein Pfad (Start/Ziel ausserhalb, blockiert oder unerreichbar)"
                                    .into(),
                        };
                        Ok(json!({ "punkte": 0, "laenge": 0.0, "pfad": [] }))
                    }
                }
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple("nav.validate", "Raster pruefen — aendert nichts"),
            move |_| {
                let probleme = lock_doc(&d)?.pruefe();
                Ok(json!({ "ok": probleme.is_empty(), "probleme": probleme }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple("nav.demo", "Demo-Raster mit Mauer und Luecke einsetzen"),
            move |_| {
                let neuer = demo_doc();
                let zellen = neuer.blocked_count();
                edit(&d, &st, &k, "Demo-Raster einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({ "blockierte_zellen": zellen }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple("nav.clear", "Alle blockierten Zellen aufloesen"),
            move |_| {
                edit(&d, &st, &k, "Blockliste leeren", move |doc| {
                    doc.blocked.clear();
                    Ok(json!({ "blockierte_zellen": 0 }))
                })
            },
        );
    }
    {
        let d = doc.clone();
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "nav.save",
                "Navigations-Dokument als JSON in den Workspace schreiben: 'path'",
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
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "nav.load",
                "Navigations-Dokument aus dem Workspace laden (ersetzt den Stand, undo-sicher): 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|err| format!("lesen: {err}"))?;
                let neuer: NavDoc =
                    serde_json::from_str(&text).map_err(|err| format!("parsen: {err}"))?;
                let zellen = neuer.blocked_count();
                edit(&d, &st, &k, "Navigations-Dokument laden", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({ "blockierte_zellen": zellen }))
            },
        );
    }
}

// ── Tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn ctx() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    #[test]
    fn ast_kern_findet_umweg_und_glaettet() {
        let g = demo_doc().grid();
        // Start unten links, Ziel unten rechts; die Mauer erzwingt den
        // Umweg durch die Lücke in Zeile 12.
        let pfad = g
            .find_path([1.5, 1.5], [22.5, 1.5])
            .expect("Pfad vorhanden");
        assert!(pfad.len() >= 2);
        assert!(pfad_laenge(&pfad) > 21.0, "Umweg > Luftlinie: {pfad:?}");
        for p in &pfad {
            let (cx, cy) = g.cell_of(*p).expect("innerhalb");
            assert!(!g.is_blocked(cx, cy), "blockierter Pfadpunkt {p:?}");
        }
        // Glaettung: uber freies Gitter schrumpft die Treppe auf zwei Punkte.
        let offen = NavGrid::new(8, 8, 1.0, [0.0, 0.0]);
        let diagonal = offen.find_path([0.5, 0.5], [7.5, 7.5]).unwrap();
        assert_eq!(diagonal.len(), 2, "geglaettet: {diagonal:?}");
    }

    #[test]
    fn kern_ist_deterministisch_und_ehrlich() {
        let g = demo_doc().grid();
        let a = g.find_path([1.5, 22.5], [22.5, 1.5]).unwrap();
        let b = g.find_path([1.5, 22.5], [22.5, 1.5]).unwrap();
        assert_eq!(a, b, "zwei identische Anfragen sind identisch");
        // Start ausserhalb -> ehrlich keiner.
        assert!(g.find_path([-5.0, -5.0], [22.5, 22.5]).is_none());
        // Ziel in der Mauer -> ehrlich keiner.
        assert!(g.find_path([1.5, 1.5], [11.5, 11.5]).is_none());
    }

    #[test]
    fn nav_werkzeuge_sind_da_und_audit_kennt_das_panel() {
        let ctx = ctx();
        for name in [
            "nav.get",
            "nav.new",
            "nav.block.rect",
            "nav.unblock.rect",
            "nav.build.world",
            "nav.path",
            "nav.validate",
            "nav.demo",
            "nav.clear",
            "nav.save",
            "nav.load",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"].as_array().unwrap().contains(&json!("nav")));
    }

    #[test]
    fn anfragen_schreiben_keine_historie_und_undo_stellt_leer() {
        let ctx = ctx();
        ctx.call("nav.demo", json!({})).unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"],
            json!(23)
        );
        let pfad = ctx
            .call(
                "nav.path",
                json!({ "start": [1.5, 1.5], "ziel": [22.5, 1.5] }),
            )
            .unwrap();
        assert!(pfad["punkte"].as_u64().unwrap() >= 2, "{pfad}");
        // Nur das Demo-Edit steht in der Historie, die Anfrage nicht.
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(1), "{hist}");
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"],
            json!(0)
        );
    }

    #[test]
    fn validierung_meldet_leeres_raster() {
        let ctx = ctx();
        let v = ctx.call("nav.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(v["probleme"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap().contains("kein Raster")));
        // Validierung aendert nichts — keine Historie.
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(0), "{hist}");
    }

    #[test]
    fn block_rechteck_wirkt_und_luesst_sich_auf() {
        let ctx = ctx();
        ctx.call("nav.new", json!({ "columns": 10, "rows": 10, "cell": 1.0 }))
            .unwrap();
        ctx.call("nav.block.rect", json!({ "min": [2, 2], "max": [4, 4] }))
            .unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"],
            json!(9)
        );
        ctx.call("nav.unblock.rect", json!({ "min": [2, 2], "max": [4, 4] }))
            .unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"],
            json!(0)
        );
    }

    #[test]
    fn welt_uebernahme_blockt_huelle_und_ist_undo_sicher() {
        let ctx = ctx();
        ctx.call("nav.new", json!({ "columns": 20, "rows": 20, "cell": 1.0 }))
            .unwrap();
        {
            let mut w = ctx.world.lock().unwrap();
            let e = w.spawn();
            w.insert(
                e,
                Transform {
                    translation: [10.0, 0.0, 10.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.0, 1.0, 1.0],
                },
            );
            w.insert(
                e,
                crate::level::PickBox {
                    center: [0.0, 0.0, 0.0],
                    extent: [1.0, 1.0, 1.0],
                },
            );
        }
        let out = ctx.call("nav.build.world", json!({})).unwrap();
        assert_eq!(out["huellen_uebernommen"], json!(1), "{out}");
        // Halbe Kante 1 um (10, 10) deckt mindestens 3 x 3 Zellen.
        assert!(out["blockierte_zellen"].as_u64().unwrap() >= 9, "{out}");
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"],
            json!(0)
        );
    }

    #[test]
    fn speichern_und_laden_ist_verlustfrei() {
        let ctx = ctx();
        ctx.call(
            "nav.new",
            json!({ "columns": 8, "rows": 8, "cell": 2.0, "origin": [-4.0, -4.0] }),
        )
        .unwrap();
        ctx.call("nav.block.rect", json!({ "min": [1, 1], "max": [2, 3] }))
            .unwrap();
        let vor = ctx.call("nav.get", json!({})).unwrap();
        assert_eq!(vor["blockierte_zellen"], json!(6));
        let name = format!("nav-test-{}.json", std::process::id());
        ctx.call("nav.save", json!({ "path": &name })).unwrap();
        ctx.call("nav.clear", json!({})).unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["blockierte_zellen"],
            json!(0)
        );
        ctx.call("nav.load", json!({ "path": &name })).unwrap();
        let nach = ctx.call("nav.get", json!({})).unwrap();
        assert_eq!(vor["blockierte_zellen"], nach["blockierte_zellen"]);
        assert_eq!(vor["origin"], nach["origin"]);
        let pfad = ctx.workspace.resolve(&name).unwrap();
        let _ = std::fs::remove_file(&pfad);
    }
}
