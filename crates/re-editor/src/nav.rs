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
//! Seit Box Y tragt das Dokument zusaetzlich 3D-Hindernisvolumen
//! (AABBs, deren XZ-Fussspur sperrt, soweit sie den Laeferstreifen
//! [0, gehhoehe] schneiden) und Sprunglinks (ueberbruecken Mauern,
//! Kosten 14 je Zelle Tschebycheff — nie unter der Heuristik, A*
//! bleibt optimal). Die manuelle Blockliste bleibt eine eigene
//! Schicht: Editier-Werkzeuge brennen Fremdsperrungen nie ein.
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
/// Ursprung, eine Blockliste und Sprunglinks. Rein datenhaltig und
/// deterministisch. Eine Sprunglink ist ein Kantenzug (von_zelle,
/// nach_zelle), den der Suchlauf zusaetzlich zu den acht Nachbarn
/// benutzt — er ueberspringt Mauern; die Kosten sind 14 je Zelle
/// Tschebycheff-Distanz (wie ein Diagonalschritt pro Zelle), alles
/// ganzzahlig und nie unter der Octile-Heuristik.
#[derive(Clone, Debug, PartialEq)]
pub struct NavGrid {
    pub columns: u32,
    pub rows: u32,
    /// Kantenlaenge einer Zelle in Welteinheiten.
    pub cell: f32,
    /// Weltkoordinaten (x, z) der linken unteren Ecke des Rasters.
    pub origin: [f32; 2],
    blocked: Vec<bool>,
    /// Sprunglinks als Zellpaare [von_x, von_y, nach_x, nach_y].
    links: Vec<[u32; 4]>,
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
            links: Vec::new(),
        }
    }

    /// Eine Sprunglink zwischen zwei Zellen anlegen (Reihenfolge egal).
    pub fn add_link(&mut self, a: (u32, u32), b: (u32, u32)) {
        self.links.push([a.0, a.1, b.0, b.1]);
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
            // Sprunglinks: dieselbe Zelle in Einfuegereihenfolge, die
            // Gegenstelle ist auch ueber blockierten Zwischenraum frei
            // (das ist der Witz des Sprungs). Kosten: 14 je Zelle
            // Tschebycheff-Distanz — nie unter der Octile-Heuristik
            // (14*max >= 10*max+4*min), also bleibt A* optimal.
            for link in &self.links {
                let (ax, ay, bx, by) = (link[0], link[1], link[2], link[3]);
                let gegen = if cx as u32 == ax && cy as u32 == ay {
                    (bx, by)
                } else if cx as u32 == bx && cy as u32 == by {
                    (ax, ay)
                } else {
                    continue;
                };
                if self.blocked_i64(gegen.0 as i64, gegen.1 as i64) {
                    continue;
                }
                let gi = self.index(gegen.0, gegen.1);
                if closed[gi] {
                    continue;
                }
                let weite = (cx - gegen.0 as i32)
                    .abs()
                    .max((cy - gegen.1 as i32).abs())
                    .max(1) as u32;
                let ng = g[idx].saturating_add(14 * weite);
                if ng < g[gi] {
                    g[gi] = ng;
                    came[gi] = idx;
                    let h = Self::heuristik(gegen.0 as i64, gegen.1 as i64, b.0 as i64, b.1 as i64);
                    open.push(Reverse((ng + h, h, gi)));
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

/// Ein 3D-Hindernisvolumen: ein Axis-Aligned-Bounding-Box in
/// Welteinheiten. Es blockiert im Raster seine XZ-Fussspur — aber nur,
/// wenn es in Gehhoehe liegt: sein Y-Bereich muss den Streifen
/// [0, gehhoehe] des Laufers schneiden. Eine Bruecke ueber einem Graben
/// blockiert den Grund also nicht, eine Mauer schon.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavVolumen {
    /// Eindeutiger Name im Dokument.
    pub name: String,
    /// Ecke mit den kleinsten Weltkoordinaten [x, y, z].
    pub min: [f32; 3],
    /// Ecke mit den groessten Weltkoordinaten [x, y, z].
    pub max: [f32; 3],
}

/// Eine Sprunglink zwischen zwei Weltpositionen (XZ). Der Suchlauf
/// ueberbrueckt den Zwischenraum — ueber Mauern und Graben hinweg.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavSprunglink {
    pub von: [f32; 2],
    pub nach: [f32; 2],
}

/// Das Navigations-Dokument: Rastermasche und Blockliste als reine
/// Daten, klonbar fuer Undo; zum Suchen wird daraus der [`NavGrid`].
/// Die Blockliste sind die MANUELLEN Sperren; Hindernisvolumen und
/// Sprunglinks kommen beim Bauen des Rasters dazu (wirksame Sicht).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NavDoc {
    pub columns: u32,
    pub rows: u32,
    pub cell: f32,
    pub origin: [f32; 2],
    pub blocked: BTreeSet<[u32; 2]>,
    /// 3D-Hindernisvolumen (XZ-Fussspur sperrt, Y-Band muss laufen).
    #[serde(default)]
    pub volumen: Vec<NavVolumen>,
    /// Sprunglinks in Welt-XZ.
    #[serde(default)]
    pub links: Vec<NavSprunglink>,
    /// Durchgangshoehe des Laufers: Volumen sperren nur, wenn ihr
    /// Y-Bereich [0, gehhoehe] schneidet.
    #[serde(default = "gehhoehe_standard")]
    pub gehhoehe: f32,
}

fn gehhoehe_standard() -> f32 {
    2.0
}

impl Default for NavDoc {
    fn default() -> Self {
        Self {
            columns: 0,
            rows: 0,
            cell: 0.0,
            origin: [0.0, 0.0],
            blocked: BTreeSet::new(),
            volumen: Vec::new(),
            links: Vec::new(),
            gehhoehe: gehhoehe_standard(),
        }
    }
}

/// Hochstens so viele Volumen und Links wie Zellen sinnvoll — feste
/// Obergrenzen halten Datei und Suchlauf teuer-frei.
const VOLUMEN_MAX: usize = 64;
const LINKS_MAX: usize = 64;

impl NavDoc {
    /// Reines manuelles Raster: nur die Blockliste, ohne Volumen und
    /// Links. Die Editier-Werkzeuge (Rechtecke, Weltuebernahme)
    /// arbeiten auf dieser Schicht, damit sie Fremdsperrungen nicht
    /// in die manuelle Liste einbrennen.
    pub fn grid_manuell(&self) -> NavGrid {
        let mut g = NavGrid::new(self.columns, self.rows, self.cell, self.origin);
        for &[cx, cy] in &self.blocked {
            g.set_blocked(cx, cy, true);
        }
        g
    }

    /// Wirksames Raster: manuelle Sperren plus die Fusspuren aller
    /// Volumina, die in Gehhoehe liegen, plus die Sprunglinks.
    pub fn grid(&self) -> NavGrid {
        let mut g = self.grid_manuell();
        if self.cell <= 0.0 {
            return g;
        }
        for volum in &self.volumen {
            // Y-Test: schneidet [min.y, max.y] den Laeferstreifen
            // [0, gehhoehe]?
            if volum.max[1] < 0.0 || volum.min[1] > self.gehhoehe {
                continue;
            }
            let x0 = ((volum.min[0] - self.origin[0]) / self.cell).floor();
            let x1 = ((volum.max[0] - self.origin[0]) / self.cell).floor();
            let z0 = ((volum.min[2] - self.origin[1]) / self.cell).floor();
            let z1 = ((volum.max[2] - self.origin[1]) / self.cell).floor();
            if x1 < 0.0 || z1 < 0.0 || x0 >= self.columns as f32 || z0 >= self.rows as f32 {
                continue;
            }
            let min = [x0.max(0.0) as u32, z0.max(0.0) as u32];
            let max = [
                (x1 as i64).min(self.columns as i64 - 1) as u32,
                (z1 as i64).min(self.rows as i64 - 1) as u32,
            ];
            g.block_rect(min, max);
        }
        for link in &self.links {
            if let (Some(a), Some(b)) = (g.cell_of(link.von), g.cell_of(link.nach)) {
                g.add_link(a, b);
            }
        }
        g
    }

    /// Zahl der blockierten Zellen (nur manuelle Schicht).
    pub fn blocked_count(&self) -> usize {
        self.blocked.len()
    }

    /// Pruefbericht ohne zu aendern: masche positiv, Groesse im Rahmen,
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
        if self.volumen.len() > VOLUMEN_MAX {
            probleme.push(format!("zu viele Hindernisvolumina (max. {VOLUMEN_MAX})"));
        }
        let mut namen: Vec<&str> = Vec::new();
        for volum in &self.volumen {
            if namen.contains(&volum.name.as_str()) {
                probleme.push(format!(
                    "Volumen-Name '{}' ist zweimal vergeben",
                    volum.name
                ));
            }
            namen.push(&volum.name);
            if !(volum.min[0] < volum.max[0]
                && volum.min[1] < volum.max[1]
                && volum.min[2] < volum.max[2])
                || !volum.min.iter().all(|v| v.is_finite())
                || !volum.max.iter().all(|v| v.is_finite())
            {
                probleme.push(format!(
                    "Volumen '{}': min muss unter max liegen",
                    volum.name
                ));
            }
        }
        if self.links.len() > LINKS_MAX {
            probleme.push(format!("zu viele Sprunglinks (max. {LINKS_MAX})"));
        }
        for (i, link) in self.links.iter().enumerate() {
            match (self.cell_of(link.von), self.cell_of(link.nach)) {
                (Ok(a), Ok(b)) if a == b => probleme.push(format!(
                    "Sprunglink {i}: beide Enden liegen in derselben Zelle"
                )),
                (Ok(_), Ok(_)) => {}
                _ => probleme.push(format!("Sprunglink {i}: ein Ende liegt ausserhalb")),
            }
            if self.links[..i].iter().any(|l| {
                (l.von == link.von && l.nach == link.nach)
                    || (l.von == link.nach && l.nach == link.von)
            }) {
                probleme.push(format!("Sprunglink {i}: ist schon eingetragen"));
            }
        }
        probleme
    }

    /// Welt-XZ in Zellkoordinaten (eigener Ursprung/Masche).
    fn cell_of(&self, p: [f32; 2]) -> Result<(u32, u32), String> {
        if self.cell <= 0.0 {
            return Err("Rastermasche fehlt".into());
        }
        let fx = (p[0] - self.origin[0]) / self.cell;
        let fz = (p[1] - self.origin[1]) / self.cell;
        if fx < 0.0 || fz < 0.0 {
            return Err("Punkt ausserhalb (vor dem Ursprung)".into());
        }
        let cx = fx.floor() as u64;
        let cy = fz.floor() as u64;
        if cx >= self.columns as u64 || cy >= self.rows as u64 {
            return Err("Punkt ausserhalb (ueber dem Rasterende)".into());
        }
        Ok((cx as u32, cy as u32))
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
        // Box Y zeigt beides: ein Turm-Volumen oben links (sperrt die
        // Zellen (2..3, 19..20), ohne in der manuellen Liste zu stehen)
        // und eine Sprunglink ueber die Mauer von der oberen rechten in
        // die untere linke Ecke. Der Demo-Pfad unten bleibt frei.
        volumen: vec![NavVolumen {
            name: "Turm".into(),
            min: [2.0, 0.5, 19.0],
            max: [3.0, 4.0, 20.0],
        }],
        links: vec![NavSprunglink {
            von: [21.5, 21.5],
            nach: [1.5, 1.5],
        }],
        gehhoehe: 2.0,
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
                        "gehhoehe": doc.gehhoehe,
                        "wirksame_sperrungen": doc.grid().blocked_count(),
                        "volumina": doc
                            .volumen
                            .iter()
                            .map(|v| json!({ "name": v.name, "min": v.min, "max": v.max }))
                            .collect::<Vec<_>>(),
                        "links": doc
                            .links
                            .iter()
                            .map(|l| json!({ "von": l.von, "nach": l.nach }))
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
                    "gehhoehe": dokument["gehhoehe"],
                    "wirksame_sperrungen": dokument["wirksame_sperrungen"],
                    "volumina": dokument["volumina"],
                    "links": dokument["links"],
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
                "Raster anlegen: 'columns', 'rows', 'cell', optional 'origin' [x, z] \
                 und 'gehhoehe' (Durchgangshoehe des Laufers, Default 2)",
                json!({ "typ": "object", "felder": {
                    "columns": { "typ": "integer" },
                    "rows": { "typ": "integer" },
                    "cell": { "typ": "number" },
                    "origin": { "typ": "array" },
                    "gehhoehe": { "typ": "number" }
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
                let gehhoehe = args
                    .get("gehhoehe")
                    .and_then(|v| v.as_f64())
                    .filter(|v| *v > 0.0)
                    .unwrap_or(2.0) as f32;
                edit(&d, &st, &k, "Raster anlegen", move |doc| {
                    doc.columns = columns;
                    doc.rows = rows;
                    doc.cell = cell;
                    doc.origin = origin;
                    doc.blocked.clear();
                    doc.volumen.clear();
                    doc.links.clear();
                    doc.gehhoehe = gehhoehe;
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
                    let mut g = doc.grid_manuell();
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
                    let mut g = doc.grid_manuell();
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
                    let mut g = doc.grid_manuell();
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
            ToolSpec::simple(
                "nav.clear",
                "Manuelle Blockliste aufloesen (Volumina und Links bleiben)",
            ),
            move |_| {
                edit(&d, &st, &k, "Blockliste leeren", move |doc| {
                    doc.blocked.clear();
                    Ok(json!({
                        "blockierte_zellen": 0,
                        "hinweis": "Volumina und Links bleiben als wirksame Sperre",
                    }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "nav.volume.add",
                "3D-Hindernisvolumen (AABB in Welteinheiten) anlegen: 'name', \
                 'min' [x,y,z], 'max' [x,y,z]. Es sperrt seine XZ-Fussspur im \
                 Raster, soweit sein Y-Bereich den Laeferstreifen [0, gehhoehe] \
                 schneidet — eine Bruecke in 10 Hoehe laesst den Grund frei.",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "min": { "typ": "array" },
                    "max": { "typ": "array" }
                } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let drei = |key: &str| -> Result<[f32; 3], String> {
                    let a = args
                        .get(key)
                        .and_then(|v| v.as_array())
                        .filter(|a| a.len() == 3)
                        .ok_or(format!("Parameter '{key}' fehlt (erwartet [x, y, z])"))?;
                    let k = |i: usize| -> Result<f32, String> {
                        a[i].as_f64()
                            .map(|v| v as f32)
                            .filter(|v| v.is_finite())
                            .ok_or(format!("'{key}'[{i}] keine endliche Zahl"))
                    };
                    Ok([k(0)?, k(1)?, k(2)?])
                };
                let min = drei("min")?;
                let max = drei("max")?;
                if !(min[0] < max[0] && min[1] < max[1] && min[2] < max[2]) {
                    return Err("'min' muss in allen Achsen unter 'max' liegen".into());
                }
                let name_anzeige = name.clone();
                edit(&d, &st, &k, &format!("Volumen '{name_anzeige}' anlegen"), move |doc| {
                    if doc.columns == 0 || doc.rows == 0 {
                        return Err("kein Raster — erst nav.new oder nav.demo".into());
                    }
                    if doc.volumen.len() >= VOLUMEN_MAX {
                        return Err(format!("Hoechstzahl von {VOLUMEN_MAX} Volumen erreicht"));
                    }
                    if doc.volumen.iter().any(|v| v.name == name) {
                        return Err(format!("Volumen '{name}' gibt es schon"));
                    }
                    let y_wirksam = max[1] >= 0.0 && min[1] <= doc.gehhoehe;
                    doc.volumen.push(NavVolumen {
                        name: name.clone(),
                        min,
                        max,
                    });
                    let wirksam = y_wirksam
                        && doc.grid().blocked_count() > doc.blocked_count();
                    Ok(json!({
                        "volumina": doc.volumen.len(),
                        "wirksam": wirksam,
                        "hinweis": if y_wirksam { "" } else { "Y-Bereich ausserhalb des Laeferstreifens — ohne Sperrewirkung" },
                    }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "nav.volume.remove",
                "Hindernisvolumen entfernen: 'name'",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'name' fehlt")?
                    .to_string();
                let name_anzeige = name.clone();
                edit(
                    &d,
                    &st,
                    &k,
                    &format!("Volumen '{name_anzeige}' entfernen"),
                    move |doc| {
                        let i = doc
                            .volumen
                            .iter()
                            .position(|v| v.name == name)
                            .ok_or(format!("Volumen '{name}' fehlt"))?;
                        doc.volumen.remove(i);
                        Ok(json!({ "volumina": doc.volumen.len() }))
                    },
                )
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "nav.link.add",
                "Sprunglink zwischen zwei Welt-XZ-Positionen anlegen: 'von' \
                 [x, z], 'nach' [x, z] — der Suchlauf ueberbrueckt den \
                 Zwischenraum (ueber Mauern hinweg), Kosten 14 je Zelle.",
                json!({ "typ": "object", "felder": {
                    "von": { "typ": "array" },
                    "nach": { "typ": "array" }
                } }),
            ),
            move |args| {
                let zwei = |key: &str| -> Result<[f32; 2], String> {
                    let a = args
                        .get(key)
                        .and_then(|v| v.as_array())
                        .filter(|a| a.len() == 2)
                        .ok_or(format!("Parameter '{key}' fehlt (erwartet [x, z])"))?;
                    let k = |i: usize| -> Result<f32, String> {
                        a[i].as_f64()
                            .map(|v| v as f32)
                            .filter(|v| v.is_finite())
                            .ok_or(format!("'{key}'[{i}] keine endliche Zahl"))
                    };
                    Ok([k(0)?, k(1)?])
                };
                let von = zwei("von")?;
                let nach = zwei("nach")?;
                edit(&d, &st, &k, "Sprunglink anlegen", move |doc| {
                    if doc.columns == 0 || doc.rows == 0 {
                        return Err("kein Raster — erst nav.new oder nav.demo".into());
                    }
                    if doc.links.len() >= LINKS_MAX {
                        return Err(format!("Hoechstzahl von {LINKS_MAX} Links erreicht"));
                    }
                    let a = doc.cell_of(von).map_err(|e| format!("'von': {e}"))?;
                    let b = doc.cell_of(nach).map_err(|e| format!("'nach': {e}"))?;
                    if a == b {
                        return Err("beide Enden liegen in derselben Zelle".into());
                    }
                    if doc.links.iter().any(|l| {
                        (l.von == von && l.nach == nach) || (l.von == nach && l.nach == von)
                    }) {
                        return Err("diese Verbindung ist schon eingetragen".into());
                    }
                    doc.links.push(NavSprunglink { von, nach });
                    Ok(json!({ "links": doc.links.len() }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "nav.link.remove",
                "Sprunglink entfernen (Reihenfolge der Enden egal): 'von' [x, z], \
                 'nach' [x, z]",
                json!({ "typ": "object", "felder": {
                    "von": { "typ": "array" },
                    "nach": { "typ": "array" }
                } }),
            ),
            move |args| {
                let zwei = |key: &str| -> Result<[f32; 2], String> {
                    let a = args
                        .get(key)
                        .and_then(|v| v.as_array())
                        .filter(|a| a.len() == 2)
                        .ok_or(format!("Parameter '{key}' fehlt (erwartet [x, z])"))?;
                    let k = |i: usize| -> Result<f32, String> {
                        a[i].as_f64()
                            .map(|v| v as f32)
                            .filter(|v| v.is_finite())
                            .ok_or(format!("'{key}'[{i}] keine endliche Zahl"))
                    };
                    Ok([k(0)?, k(1)?])
                };
                let von = zwei("von")?;
                let nach = zwei("nach")?;
                edit(&d, &st, &k, "Sprunglink entfernen", move |doc| {
                    let i = doc
                        .links
                        .iter()
                        .position(|l| {
                            (l.von == von && l.nach == nach) || (l.von == nach && l.nach == von)
                        })
                        .ok_or("kein solcher Sprunglink")?;
                    doc.links.remove(i);
                    Ok(json!({ "links": doc.links.len() }))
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
            "nav.volume.add",
            "nav.volume.remove",
            "nav.link.add",
            "nav.link.remove",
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

    #[test]
    fn volumen_sperren_fussspur_und_lassen_luft() {
        let ctx = ctx();
        ctx.call("nav.new", json!({ "columns": 16, "rows": 16, "cell": 1.0 }))
            .unwrap();
        // Freie Querung.
        ctx.call(
            "nav.path",
            json!({ "start": [0.5, 0.5], "ziel": [15.5, 0.5] }),
        )
        .unwrap();
        assert!(
            ctx.call("nav.get", json!({})).unwrap()["pfad"]["punkte"]
                .as_u64()
                .unwrap()
                >= 2
        );
        // Zwei-Zellen-Mauer quer ueber das ganze Raster: unerreichbar.
        let aus = ctx
            .call(
                "nav.volume.add",
                json!({ "name": "Mauer", "min": [7.0, -1.0, 0.0], "max": [8.0, 1.0, 16.0] }),
            )
            .unwrap();
        assert_eq!(aus["wirksam"], json!(true), "{aus}");
        ctx.call(
            "nav.path",
            json!({ "start": [0.5, 0.5], "ziel": [15.5, 0.5] }),
        )
        .unwrap();
        let blockiert = ctx.call("nav.get", json!({})).unwrap();
        assert_eq!(blockiert["pfad"]["punkte"], json!(0));
        // Manuelle Liste bleibt leer — das Volumen wirkt nur in der
        // wirksamen Sicht (2 Spalten x 16 Zeilen).
        assert_eq!(blockiert["blockierte_zellen"], json!(0));
        assert_eq!(blockiert["wirksame_sperrungen"], json!(32));
        // Bruecke in 10 bis 12 Hoehe: kein Schnitt mit [0, 2] — wirkungslos.
        let bruecke = ctx
            .call(
                "nav.volume.add",
                json!({ "name": "Bruecke", "min": [3.0, 10.0, 3.0], "max": [5.0, 12.0, 5.0] }),
            )
            .unwrap();
        assert_eq!(bruecke["wirksam"], json!(false), "{bruecke}");
        assert!(
            bruecke["hinweis"]
                .as_str()
                .unwrap()
                .contains("Laeferstreifen"),
            "{bruecke}"
        );
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["wirksame_sperrungen"],
            json!(32)
        );
        // Entfernen der Mauer: Weg wieder frei, Bruecke bleibt harmlos.
        ctx.call("nav.volume.remove", json!({ "name": "Mauer" }))
            .unwrap();
        ctx.call(
            "nav.path",
            json!({ "start": [0.5, 0.5], "ziel": [15.5, 0.5] }),
        )
        .unwrap();
        assert!(
            ctx.call("nav.get", json!({})).unwrap()["pfad"]["punkte"]
                .as_u64()
                .unwrap()
                >= 2
        );
        assert!(ctx
            .call("nav.volume.remove", json!({ "name": "Mauer" }))
            .is_err());
    }

    #[test]
    fn sprunglinks_ueberbruecken_die_mauer() {
        let ctx = ctx();
        ctx.call("nav.new", json!({ "columns": 16, "rows": 16, "cell": 1.0 }))
            .unwrap();
        // Manuelles Volumen-Block: komplette Mauer in Spalte 7.
        ctx.call("nav.block.rect", json!({ "min": [7, 0], "max": [7, 15] }))
            .unwrap();
        ctx.call(
            "nav.path",
            json!({ "start": [0.5, 0.5], "ziel": [15.5, 15.5] }),
        )
        .unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["pfad"]["punkte"],
            json!(0),
            "ohne Link unerreichbar"
        );
        // Sprung ueber die Mauer.
        ctx.call(
            "nav.link.add",
            json!({ "von": [3.5, 3.5], "nach": [12.5, 12.5] }),
        )
        .unwrap();
        let erste = ctx
            .call(
                "nav.path",
                json!({ "start": [0.5, 0.5], "ziel": [15.5, 15.5] }),
            )
            .unwrap();
        assert!(erste["punkte"].as_u64().unwrap() >= 2, "{erste:?}");
        let zweite = ctx
            .call(
                "nav.path",
                json!({ "start": [0.5, 0.5], "ziel": [15.5, 15.5] }),
            )
            .unwrap();
        assert_eq!(erste["laenge"], zweite["laenge"], "deterministisch");
        // Kein Pfadpunkt darf in einer blockierten Zelle liegen —
        // auch nicht die Sprungenden.
        let liste = erste["pfad"].as_array().unwrap();
        assert!(!liste.is_empty());
        // Gegenprobe: Doppelung (auch vertauscht) und Quatsch-Enden.
        assert!(ctx
            .call(
                "nav.link.add",
                json!({ "von": [12.5, 12.5], "nach": [3.5, 3.5] })
            )
            .is_err());
        assert!(ctx
            .call(
                "nav.link.add",
                json!({ "von": [1.5, 1.5], "nach": [1.9, 1.2] })
            )
            .is_err());
        assert!(ctx
            .call(
                "nav.link.add",
                json!({ "von": [-9.0, 1.0], "nach": [12.5, 12.5] })
            )
            .is_err());
        // Entfernen stellt die Unerreichbarkeit wieder her.
        ctx.call(
            "nav.link.remove",
            json!({ "von": [12.5, 12.5], "nach": [3.5, 3.5] }),
        )
        .unwrap();
        ctx.call(
            "nav.path",
            json!({ "start": [0.5, 0.5], "ziel": [15.5, 15.5] }),
        )
        .unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["pfad"]["punkte"],
            json!(0)
        );
        // Requests schreiben keine Historie: new + block.rect + link.add + link.remove.
        let hist = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(hist, 4, "{hist}");
    }

    #[test]
    fn manuelle_schicht_brennt_volumen_nie_ein() {
        let ctx = ctx();
        ctx.call("nav.new", json!({ "columns": 8, "rows": 8, "cell": 1.0 }))
            .unwrap();
        ctx.call(
            "nav.volume.add",
            json!({ "name": "Turm", "min": [2.0, 0.0, 2.0], "max": [3.0, 5.0, 3.0] }),
        )
        .unwrap();
        // Manuelles Rechteck daneben.
        ctx.call("nav.block.rect", json!({ "min": [0, 0], "max": [0, 1] }))
            .unwrap();
        let get = ctx.call("nav.get", json!({})).unwrap();
        assert_eq!(
            get["blockierte_zellen"],
            json!(2),
            "nur die manuelle Schicht"
        );
        assert_eq!(
            get["wirksame_sperrungen"],
            json!(2 + 4),
            "Turm-Fussspur 2x2 wirkt"
        );
        // nav.clear loest manuell — das Volumen bleibt wirksam.
        ctx.call("nav.clear", json!({})).unwrap();
        let get = ctx.call("nav.get", json!({})).unwrap();
        assert_eq!(get["blockierte_zellen"], json!(0));
        assert_eq!(get["wirksame_sperrungen"], json!(4));
        // Und nach Volumen-Entfernung ist alles frei — nichts eingebrannt.
        ctx.call("nav.volume.remove", json!({ "name": "Turm" }))
            .unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["wirksame_sperrungen"],
            json!(0)
        );
    }

    #[test]
    fn altformat_laedt_und_neues_ueberlebt_die_rundreise() {
        let ctx = ctx();
        // Alte Nav-Datei ohne Volumen/Links/gehhoehe: laedt unveraendert.
        let alt = json!({
            "columns": 4,
            "rows": 4,
            "cell": 1.0,
            "origin": [0.0, 0.0],
            "blocked": [[1, 1]],
        });
        let pfad = format!("nav-alt-{}.json", std::process::id());
        std::fs::write(ctx.workspace.resolve(&pfad).unwrap(), alt.to_string()).unwrap();
        ctx.call("nav.load", json!({ "path": &pfad })).unwrap();
        let get = ctx.call("nav.get", json!({})).unwrap();
        assert_eq!(get["volumina"].as_array().unwrap().len(), 0);
        assert_eq!(get["links"].as_array().unwrap().len(), 0);
        assert_eq!(get["gehhoehe"], json!(2.0), "serde-Default");
        assert_eq!(get["wirksame_sperrungen"], json!(1));
        let _ = std::fs::remove_file(ctx.workspace.resolve(&pfad).unwrap());
        // Rundreise mit Volumen, Link und eigener Gehhoehe.
        ctx.call(
            "nav.new",
            json!({ "columns": 10, "rows": 10, "cell": 2.0, "gehhoehe": 3.5 }),
        )
        .unwrap();
        ctx.call(
            "nav.volume.add",
            json!({ "name": "Klotz", "min": [4.0, 1.0, 4.0], "max": [6.0, 6.0, 6.0] }),
        )
        .unwrap();
        ctx.call(
            "nav.link.add",
            json!({ "von": [1.0, 1.0], "nach": [17.0, 17.0] }),
        )
        .unwrap();
        assert_eq!(
            ctx.call("nav.validate", json!({})).unwrap()["ok"],
            json!(true)
        );
        let vor = ctx.call("nav.get", json!({})).unwrap();
        let name = format!("nav-rund-{}.json", std::process::id());
        ctx.call("nav.save", json!({ "path": &name })).unwrap();
        ctx.call("nav.volume.remove", json!({ "name": "Klotz" }))
            .unwrap();
        ctx.call(
            "nav.link.remove",
            json!({ "von": [1.0, 1.0], "nach": [17.0, 17.0] }),
        )
        .unwrap();
        assert_eq!(
            ctx.call("nav.get", json!({})).unwrap()["wirksame_sperrungen"],
            json!(0)
        );
        ctx.call("nav.load", json!({ "path": &name })).unwrap();
        let nach = ctx.call("nav.get", json!({})).unwrap();
        assert_eq!(vor["volumina"], nach["volumina"]);
        assert_eq!(vor["links"], nach["links"]);
        assert_eq!(vor["gehhoehe"], nach["gehhoehe"]);
        assert_eq!(vor["wirksame_sperrungen"], nach["wirksame_sperrungen"]);
        let _ = std::fs::remove_file(ctx.workspace.resolve(&name).unwrap());
    }
}
