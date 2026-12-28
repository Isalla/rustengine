//! re-editor — Szenen-Ansicht (M4.1).
//!
//! Fenster-Modus (Default, Feature `window`): echtes Fenster mit
//! frei fliegender Kamera in die gestreamte Welt — WASD/QE fliegen,
//! Maus ziehen = Blick, Rad = Geschwindigkeit, Esc = Ende. Die Welt
//! wird beim Start wie in `stream-demo` als prozedurales Gelände in
//! Blockdateien gebacken und dann gestreamt (Clipmap → Streamer →
//! Handoff → GPU).
//!
//! Headless-Modus (`--headless <frames> <out.png> [cells_dir]`): läuft
//! ohne Fenster, hält die Kamera am Ursprung und schreibt den letzten
//! Frame als PNG — für Pi/CI und schnelle Smoke-Tests.
//!
//! Preset-Beweis (`--ui-png <out.png> [w h]`): malt einen kompletten
//! Editor-Frame des eingebetteten Presets (Chrome + Panels) CPU-seitig
//! als PNG — ohne Fenster, ohne GPU, als CI-Gate für M4 P1/P2. Mit
//! `--preset ue5` erscheint der optionale Umsteiger-Look statt des
//! `default`-Presets der Engine; `--preset anim` dockt das Timeline-
//! & Kurven-Panel (M8 Animation Box C), `--preset vfx` den VFX-Graph.

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use glam::{Mat4, Vec2, Vec3};
use image::RgbaImage;
use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::{activate_tab, EditorCamera, EditorContext, LayoutManifest, PanelState, Preset};
use re_render::ui::widgets::{Ui, UiInput, UiState};
use re_render::ui::{
    dock_contains, dock_flatten, dock_layout, dock_put, dock_set_ratio, dock_splitters, dock_take,
    DockEdge, DockNode, DrawList, FontAtlas, PanelPlacement, Rect, Theme,
};
use re_render::{DrawBatch, GfxBackend};
use re_world::{
    relief, CellHandoff, CellKey, Clipmap, ClipmapConfig, GpuUpload, HandoffConfig, Priority,
    StreamConfig, Streamer,
};

// ── Prozedurales Gelände (wie in stream-demo) ────────────────────────
const BASE_CELL: f64 = 64.0;

// ── Reliefblatt (M16 Kiste 4) ────────────────────────────────────────────
// Das Weltraster ueber 8 Meter pro Texel, deckt ±2 km ab: dieselbe
// Wahrheit, die `fs_graph` per textureLoad tappt und die der
// CPU-Interpreter im Taster antastet — bitgleich durch Ganzzahl-Regel.
const RELIEF_ORIGIN: [f32; 2] = [-2048.0, -2048.0];
const RELIEF_STEP: f32 = 8.0;
const RELIEF_SEITE: u32 = 512;
const SIDE: usize = 17;
const BLOCK_BYTES: usize = SIDE * SIDE * 4;
const SEED_HALF_Z: f64 = 700.0;
const SEED_AHEAD: f64 = 3_600.0;

/// Das Relief-Wohnen seit M16 Kiste 2 in `re_world::relief` — dieselbe
/// Wahrheit für Renderer und Szenen-Türen (`auf_boden`).
/// height_at: alte Lesart, verweist auf die eine Wahrheit im Modul.
#[inline]
fn height_at(x: f64, z: f64) -> f64 {
    relief::hoehe(x, z)
}

#[derive(Clone)]
struct Chunk {
    mesh: Mesh,
    band: usize,
}

fn decode_chunk(key: CellKey, bytes: &[u8]) -> Result<Chunk, String> {
    if bytes.len() != BLOCK_BYTES {
        return Err(format!("erwarte {BLOCK_BYTES} Bytes, got {}", bytes.len()));
    }
    let heights: Vec<f32> = bytes
        .chunks_exact(4)
        .map(|q| f32::from_le_bytes([q[0], q[1], q[2], q[3]]))
        .collect();
    let n = SIDE;
    let mut positions = Vec::with_capacity(n * n);
    let mut normals = Vec::with_capacity(n * n);
    for j in 0..n {
        for i in 0..n {
            positions.push([i as f32, heights[j * n + i], j as f32]);
            normals.push([0.0, 1.0, 0.0]);
        }
    }
    let mut indices = Vec::with_capacity((n - 1) * (n - 1) * 6);
    for j in 0..n - 1 {
        for i in 0..n - 1 {
            let a = (j * n + i) as u32;
            let b = a + 1;
            let c = a + n as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, c, b, b, c, d]);
        }
    }
    let scale = BASE_CELL as f32 / (n - 1) as f32;
    let positions = positions
        .iter()
        .map(|p| [p[0] * scale, p[1], p[2] * scale])
        .collect();
    let mesh = Mesh {
        name: format!("cell_{}_{}", key.x, key.y),
        positions,
        normals: Some(normals),
        indices: Some(indices),
        ..Default::default()
    };
    let avg: f32 = heights.iter().sum::<f32>() / heights.len() as f32;
    let band = (avg / 20.0).clamp(0.0, 4.0) as usize;
    Ok(Chunk { mesh, band })
}

fn seed_blocks(
    store: &re_world::FileStore,
    _clip: &re_world::Clipmap,
    x0: f64,
    x1: f64,
    z0: f64,
    z1: f64,
) -> usize {
    let mut blocks = 0usize;
    let step = BASE_CELL;
    // Align to the cell grid: the streamer asks for floor_div(world/cell),
    // so blocks must start on multiples of `step` and be keyed by floor,
    // not round — round keys shifted every block by up to half a cell.
    let mut x = (x0 / step).floor() * step;
    while x < x1 {
        let mut z = (z0 / step).floor() * step;
        while z < z1 {
            let mut bytes = vec![0u8; BLOCK_BYTES];
            for j in 0..SIDE {
                for i in 0..SIDE {
                    let wx = x + (i as f64 / (SIDE - 1) as f64) * step;
                    let wz = z + (j as f64 / (SIDE - 1) as f64) * step;
                    let h = height_at(wx, wz) as f32;
                    let off = (j * SIDE + i) * 4;
                    bytes[off..off + 4].copy_from_slice(&h.to_le_bytes());
                }
            }
            let key = re_world::CellKey {
                level: 0,
                x: (x / step).floor() as i64,
                y: (z / step).floor() as i64,
            };
            store.write_block(key, &bytes).ok();
            blocks += 1;
            z += step;
        }
        x += step;
    }
    blocks
}

// ── Editor-UI (M4 P1: Preset-getriebenes Frontend) ───────────────────
//
// Der Rahmen baut pro Frame eine Draw-Liste aus dem eingebetteten
// `default`-Preset (Manifest + Theme, ADR-0001). Fenster-Modus legt sie
// als Overlay über die Szene; `--ui-png` malt sie CPU-seitig als PNG —
// derselbe Rahmen, derselbe Beweis ohne Display.

const FONT_REGULAR: &[u8] = include_bytes!("../../../../assets/fonts/inter/Inter-Regular.ttf");
const FONT_BOLD: &[u8] = include_bytes!("../../../../assets/fonts/inter/Inter-Bold.ttf");

/// Startbestand der Welt, damit Outliner und Inspector Inhalte zeigen.
/// Das ist App-Code (Welt bauen), kein Control — Controls rufen nur
/// Capabilities an.
fn seed_entities(ctx: &EditorContext) {
    let Ok(mut w) = ctx.world.lock() else { return };
    for (i, name) in ["Player", "Lager-Halle", "Sendeantenne"].iter().enumerate() {
        let e = w.spawn();
        w.insert(
            e,
            re_core::transform::Transform {
                translation: [i as f32 * 4.0, 0.0, 0.0],
                ..Default::default()
            },
        );
        w.insert(e, re_editor::Name::new(*name));
        w.insert(e, re_editor::Visible::default());
    }
}

/// Der Preset-Rahmen: Manifest-Daten + Theme + Widget-Zustand.
struct EditorUi {
    ctx: EditorContext,
    manifest: LayoutManifest,
    /// Arbeitskopie des Dock-Baums (Tab-Aktivierung schreibt hierhin).
    dock: DockNode,
    theme: Theme,
    atlas: FontAtlas,
    state: UiState,
    panels: PanelState,
    /// Viewport-Rechteck des letzten Frames (für Kamera-Input-Gating).
    viewport: Rect,
    /// M15-3: Ansprüche des Cutscene-Spielers — einmal pro Takt von der
    /// Application aus `cutscene.status` gelesen: eine laufende
    /// Kamera-Spur fängt Tastatur und Mausblick, ein UI-Anspruch gibt
    /// dem Viewport das ganze Fenster (die Menüleiste bleibt).
    cutsperre: bool,
    schnitt_ui: bool,
    /// M15-5: laeuft der Player — so lange gehoert ihm die Esc-Taste
    /// (Skip), erst danach schliesst Esc wieder die Sitzung.
    cutlief: bool,
    /// M17-B4 Tritt 2: haengt ein Lesegeraet am Fenster? Der Treiber
    /// meldet es vor jedem Takt; nur dann sammelt der Frame Knoten.
    spuer: bool,
    /// Semantic-Fundus des letzten Frames — `access_nodes` leert ihn.
    zugriff: Vec<re_render::ui::widgets::SemNode>,
}

impl EditorUi {
    /// Rahmen aus einem eingebauten Preset (`default`, `ue5`) — der
    /// Fenster-Modus und `--ui-png` nutzen denselben Weg.
    fn for_preset(name: &str) -> Result<Self> {
        let preset = Preset::embedded(name)?;
        let ctx = EditorContext::new(Vec3::new(0.0, 80.0, 0.0));
        preset
            .manifest
            .validate_against(|c| ctx.has(c))
            .with_context(|| format!("Preset '{name}' gegen Registry"))?;
        let atlas = FontAtlas::build(
            &[FONT_REGULAR, FONT_BOLD],
            preset.theme.metrics.font_px,
            "äöüÄÖÜß—→…",
            1024,
            512,
        )
        .map_err(|e| anyhow::anyhow!("font atlas: {e:?}"))?;
        let mut panels = PanelState::default();
        panels.log(format!("preset '{}' geladen", preset.manifest.name));
        panels.log("willkommen — try: project.info".to_string());
        seed_entities(&ctx);
        Ok(Self {
            ctx,
            dock: preset.manifest.dock.clone(),
            manifest: preset.manifest,
            theme: preset.theme,
            atlas,
            state: UiState::default(),
            panels,
            viewport: Rect::new(0.0, 0.0, 0.0, 0.0),
            cutsperre: false,
            schnitt_ui: false,
            cutlief: false,
            spuer: false,
            zugriff: Vec::new(),
        })
    }

    /// Ein kompletter UI-Durchgang: Chrome + Panels + Popup. Tastatur-
    /// und Mauskanten kommen als `input`; der Rückgabewert ist die
    /// fertige Draw-Liste für Overlay oder PNG.
    fn frame(&mut self, size: (u32, u32), input: &UiInput) -> DrawList {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let area = Rect::new(0.0, 0.0, w, h);
        // Klick außerhalb von Menüleiste + Popup schließt das Menü.
        if input.pressed && self.panels.open_menu.is_some() {
            let in_popup = self
                .panels
                .popup
                .iter()
                .any(|p| input.pointer.is_some_and(|pt| p.contains(pt[0], pt[1])));
            let in_bar = input
                .pointer
                .is_some_and(|pt| pt[1] < self.theme.metrics.row_h);
            if !in_popup && !in_bar {
                self.panels.open_menu = None;
            }
        }
        let row = self.theme.metrics.row_h;
        let menu_bar = Rect::new(0.0, 0.0, w, row);
        let toolbar = Rect::new(0.0, row, w, row);
        let status = Rect::new(0.0, (h - row).max(0.0), w, row);
        let dock = Rect::new(0.0, row * 2.0, w, (h - row * 3.0).max(0.0));
        // Kiste UE6: Dock-Kompass — Umschalt-Wünsche (Maus wie Agentin
        // über `editor.panels.sicht`) vor dem Layout annehmen und melden,
        // was der Baum zeigt; eine versteckte Fläche wird beim Verbergen
        // aus dem Baum gelöst, beim Zeigen in die Bodenleiste geholt.
        {
            let wuensche: Vec<(String, bool)> = {
                let mut z = self.ctx.dock.lock().expect("Dock-Zellen-Sperre");
                std::mem::take(&mut z.anfragen)
            };
            for (panel, soll) in wuensche {
                if !soll {
                    dock_take(&mut self.dock, &panel);
                } else if !dock_contains(&self.dock, &panel) {
                    let ziel = if dock_contains(&self.dock, "content") {
                        "content"
                    } else if dock_contains(&self.dock, "viewport") {
                        "viewport"
                    } else {
                        continue;
                    };
                    dock_put(&mut self.dock, &panel, ziel, DockEdge::Center);
                }
            }
            let gemeldet = dock_flatten(&self.dock);
            let mut z = self.ctx.dock.lock().expect("Dock-Zellen-Sperre");
            if z.sichtbar != gemeldet {
                z.sichtbar = gemeldet;
            }
        }
        // M15-3: verlangt der Spieler das Verbergen, raeumen Dock,
        // Werkzeug- und Statusleiste dem Viewport den Platz — die
        // Menueleiste bleibt als Ausweg (durch die Tuer halt eh alles).
        let placements = if self.schnitt_ui {
            vec![PanelPlacement {
                panel: "viewport".into(),
                rect: Rect::new(0.0, row, w, (h - row * 2.0).max(1.0)),
                tabs: vec![],
            }]
        } else {
            dock_layout(
                &self.dock,
                dock,
                self.theme.metrics.tab_h,
                self.theme.metrics.splitter,
            )
        };

        // Kiste UE10: solang ein Kontext-Menü offen ist, schweigt der
        // Hintergrund — die linke Taste gehört dem Menü allein
        // (Schließen und Feuern erledigt `draw_kontext_menue` ganz oben).
        let eingabe = if self.panels.kontext.is_some() {
            UiInput {
                pressed: false,
                released: false,
                right: false,
                ..input.clone()
            }
        } else {
            input.clone()
        };
        let mut ui = Ui::new(
            area,
            &self.theme,
            &self.atlas,
            None,
            &mut self.state,
            &eingabe,
        );
        // M17-B4 Tritt 2: Lesegeraet an? Dann meldet jede Widget-Tuer
        // ihren Knoten — sonst bleibt der Pass zu (kein Aufbau).
        ui.track_semantics(self.spuer);
        // Splitter ZUERST: der Druck gehört dem Greifband, nicht den
        // Panels; das Verhältnis kommt direkt aus Zeiger→Track (absolut
        // — kein Drift über Frames).
        for hit in dock_splitters(
            &self.dock,
            dock,
            self.theme.metrics.tab_h,
            self.theme.metrics.splitter,
        ) {
            let mut id = String::from("split");
            for step in &hit.path {
                id.push('-');
                id.push_str(&step.to_string());
            }
            let d = ui.drag(&id, hit.grab, 0.0);
            if d.claimed {
                if let Some(pt) = ui.pointer() {
                    let ratio = if hit.vertical {
                        (pt[1] - hit.track.y) / hit.track.h.max(1.0)
                    } else {
                        (pt[0] - hit.track.x) / hit.track.w.max(1.0)
                    };
                    dock_set_ratio(&mut self.dock, &hit.path, ratio);
                }
            }
        }
        // Panels zuerst, Chrome darüber, Popup zuletzt (Painter-Order).
        self.panels.drag_ended = false;
        self.panels.scrub = None;
        for pl in &placements {
            if pl.panel == "viewport" {
                self.viewport = pl.rect;
            }
            re_editor::panels::draw_panel(
                &mut ui,
                pl,
                &self.theme,
                &self.atlas,
                input,
                &self.ctx,
                &mut self.panels,
            );
        }
        // Umlager-Drag: Zonen-Rückmeldung übers Dock, Apply im Loslass-Frame.
        if let Some(dragging) = self.panels.drag_panel.clone() {
            if self.panels.drag_ended {
                if let Some((target, edge)) = self.panels.drop.clone() {
                    let mut t = self.dock.clone();
                    if dock_take(&mut t, &dragging) && dock_put(&mut t, &dragging, &target, edge) {
                        self.dock = t;
                        let kante = match edge {
                            DockEdge::Center => "als tab",
                            DockEdge::Left => "links",
                            DockEdge::Right => "rechts",
                            DockEdge::Top => "oben",
                            DockEdge::Bottom => "unten",
                        };
                        self.panels
                            .log(format!("umgelagert: {dragging} → {target} {kante}"));
                    }
                }
                self.panels.drag_panel = None;
                self.panels.drop = None;
            } else if let Some(pt) = input.pointer {
                let zones = re_editor::panels::drop_zones(&placements, &dragging);
                let hit = re_editor::panels::drop_target_at(&zones, pt);
                self.panels.drop = hit.clone().map(|(_, t, e)| (t, e));
                re_editor::panels::draw_drop_zones(
                    &mut ui,
                    &zones,
                    hit.map(|(r, _, _)| r),
                    &self.theme,
                );
                let key = format!("panel.{dragging}");
                let label = self.theme.label(&key).to_string();
                re_editor::panels::draw_drag_ghost(&mut ui, &self.theme, &self.atlas, &label, pt);
            }
        }
        re_editor::panels::draw_menu_bar(
            &mut ui,
            menu_bar,
            &self.manifest.menu_bar,
            &self.theme,
            &self.atlas,
            &mut self.panels,
        );
        if !self.schnitt_ui {
            re_editor::panels::draw_toolbar(
                &mut ui,
                toolbar,
                &self.manifest.toolbar,
                &self.theme,
                &self.atlas,
                &self.ctx,
                &mut self.panels,
            );
            re_editor::panels::draw_status_bar(
                &mut ui,
                status,
                &self.theme,
                &self.atlas,
                &self.ctx,
                &self.panels,
            );
        }
        // Box AH: die zwei zentralen Fenster — sie erscheinen nur,
        // wenn eine Tuer ihre Flagge hebt (Idle-Bild unveraendert).
        let flaggen = *self.ctx.fenster.lock().expect("Fenster-Flaggen-Sperre");
        let screen = Rect::new(0.0, 0.0, w, h);
        if flaggen.engine {
            re_editor::panels::draw_settings_window(
                &mut ui,
                screen,
                &self.theme,
                &self.atlas,
                &self.ctx,
                &mut self.panels,
                true,
            );
        }
        if flaggen.projekt {
            re_editor::panels::draw_settings_window(
                &mut ui,
                screen,
                &self.theme,
                &self.atlas,
                &self.ctx,
                &mut self.panels,
                false,
            );
        }
        re_editor::panels::draw_menu_popup(
            &mut ui,
            &self.manifest.menu_bar,
            &self.manifest.shortcuts,
            &self.theme,
            &self.atlas,
            menu_bar,
            &self.ctx,
            &mut self.panels,
        );
        // Kiste UE10: das Rechtsklick-Menü — oberste Ebene, nach allem.
        re_editor::panels::draw_kontext_menue(
            &mut ui,
            screen,
            &self.theme,
            &self.atlas,
            &self.ctx,
            &mut self.panels,
            input,
        );
        // Scrub-Wert im Kästchen unter der Zeile — oberste Ebene, nach allem.
        if let Some((txt, pt)) = self.panels.scrub.clone() {
            re_editor::panels::draw_drag_ghost(&mut ui, &self.theme, &self.atlas, &txt, pt);
        }
        ui.end();
        // M17-B4 Tritt 2: die im Frame gemeldeten Knoten in den Fundus
        // umbetten — `access_nodes` holt sie nach dem Takt ab.
        self.zugriff = ui.take_semantics();
        if let Some(id) = self.panels.tab_pick.take() {
            activate_tab(&mut self.dock, &id);
        }
        // Kiste UE1: dasselbe recht die Tuer `editor.tab.aktivieren` —
        // auch ein KI-Anruf holt eine Tab-Gruppe nach vorne. Kiste UE6:
        // liegt die Flaeche im Dock-Kompass versteckt, holt der Wunsch
        // sie zuerst zurück in den Baum.
        if let Some(id) = self
            .ctx
            .tab_wunsch
            .lock()
            .expect("Tab-Wunsch-Sperre")
            .take()
        {
            if !dock_contains(&self.dock, &id) {
                let ziel = if dock_contains(&self.dock, "content") {
                    "content"
                } else if dock_contains(&self.dock, "viewport") {
                    "viewport"
                } else {
                    ""
                };
                if !ziel.is_empty() {
                    dock_put(&mut self.dock, &id, ziel, DockEdge::Center);
                }
            }
            activate_tab(&mut self.dock, &id);
        }
        ui.draw
    }

    /// Haelt gerade ein Widget den Mausklick (Anspruchs-Pforte fuer
    /// Viewport-Klicks: Tabs, Scrollbalken und Popups haben zuerst recht).
    pub fn claimed(&self) -> bool {
        self.state.claimed()
    }

    /// Viewport-Rechteck und Tab-Breite des letzten Frames —
    /// Grundgroessen fuer Pixel-Picking und Gizmo.
    pub fn viewport_feld(&self) -> (Rect, f32) {
        (self.viewport, self.theme.metrics.tab_h)
    }

    /// Hält gerade ein Widget die Tastatur (Konsole, Eingabefeld)?
    pub fn hat_fokus(&self) -> bool {
        self.state.has_focus()
    }

    /// Ins Panel-Log schreiben (Fenster-Aktionen melden sich dort).
    pub fn log(&mut self, msg: String) {
        self.panels.log(msg);
    }
}

// ── RTS-Scheibe: Viewport-Maus → Klick-Picking ─────────────────────────

/// RTS-Klick oder Zug-Kasten: denselben Pixelstrahl-Kern wie das
/// Durchklick-Picking — die Viewport-Maus sagt, was die Agentin per
/// `rts.klick` sagt. Als freie Funktion mit feldweisen Ausleihen,
/// damit der Tritt mitten im Rahmen darf (die Szenen-Ausleihe lebt).
fn rts_klick(
    ui: &mut EditorUi,
    kamera: &EditorCamera,
    zeiger: [f32; 2],
    start: (f64, f64),
    gezogen: bool,
    befehl: bool,
) {
    let (feld, tab_h) = ui.viewport_feld();
    let boden_hoehe = feld.h - tab_h.max(0.0);
    if feld.w <= 0.0 || boden_hoehe <= 0.0 {
        return;
    }
    let relativ = |x: f64, y: f64| [(x - feld.x as f64) as f32, (y - feld.y as f64) as f32];
    let druck = relativ(start.0, start.1);
    let mut stueck = serde_json::json!({
        "kamera": kamera.position.to_array(),
        "gier": kamera.yaw,
        "nick": kamera.pitch,
        "feld": [feld.w, boden_hoehe],
    });
    if befehl {
        stueck["modus"] = serde_json::json!("befehl");
    }
    if gezogen {
        stueck["rechteck"] = serde_json::json!([druck[0], druck[1], zeiger[0], zeiger[1]]);
    } else {
        stueck["pixel"] = serde_json::json!([druck[0], druck[1]]);
    }
    match ui.ctx.call("rts.klick", stueck) {
        Ok(v) => {
            if befehl {
                let geplant = v["befehl"]["geplant"].as_u64().unwrap_or_default();
                ui.log(format!("rts.klick → befehl: {geplant} marschieren"));
            } else {
                let waehl = v["gewaehlt"]
                    .as_array()
                    .map(|a| a.len())
                    .unwrap_or_default();
                ui.log(format!("rts.klick → {waehl} gewaehlt"));
            }
        }
        Err(e) => ui.log(format!("rts.klick FEHLER: {e}")),
    }
}

// ── RTS-Scheibe: das Gummiband des Zug-Kastens ─────────────────────────

/// RTS-Scheibe: der Zug-Kasten als Gummiband — vom Druckpunkt zum
/// Zeiger, sortiert und aufs Feld geclippt. Derselbe Weg wie beim
/// Picken beim Loslassen: ein Zug von links oben nach rechts unten
/// und derselbe Zug rueckwaerts ergeben haargenau dasselbe
/// Boden-Rechteck. Keinen Kasten, wenn der Zug noch nicht ueber der
/// Dreipixel-Schwelle ist oder das Band im Feld leer wird.
fn zug_band(feld: (f32, f32), start: (f64, f64), zeiger: [f32; 2]) -> Option<re_render::ui::Rect> {
    use re_render::ui::Rect;
    let (breite, hoehe) = feld;
    if breite <= 0.0 || hoehe <= 0.0 {
        return None;
    }
    let (a, b) = (start.0 as f32, start.1 as f32);
    let (x0, x1) = (a.min(zeiger[0]), a.max(zeiger[0]));
    let (y0, y1) = (b.min(zeiger[1]), b.max(zeiger[1]));
    let x0 = x0.clamp(0.0, breite);
    let x1 = x1.clamp(0.0, breite);
    let y0 = y0.clamp(0.0, hoehe);
    let y1 = y1.clamp(0.0, hoehe);
    if x1 - x0 < 3.0 || y1 - y0 < 3.0 {
        return None;
    }
    Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
}

#[cfg(test)]
mod tests {
    use super::zug_band;

    #[test]
    fn zug_ist_gleichgueltig_wohin_er_gezogen_wird() {
        // Vorwaerts und rueckwaerts gezeichnet: derselbe Kasten.
        let vor = zug_band((800.0, 600.0), (10.0, 20.0), [110.0, 220.0]).unwrap();
        let zurueck = zug_band((800.0, 600.0), (110.0, 220.0), [10.0, 20.0]).unwrap();
        assert_eq!((vor.x, vor.y, vor.w, vor.h), (10.0, 20.0, 100.0, 200.0));
        assert_eq!(
            (zurueck.x, zurueck.y, zurueck.w, zurueck.h),
            (10.0, 20.0, 100.0, 200.0)
        );
    }

    #[test]
    fn zug_wird_geclippt_und_schweigt_unter_der_schwelle() {
        // Ueber den Rand hinaus: das Band bleibt im Feld.
        let kasten = zug_band((800.0, 600.0), (-50.0, 550.0), [900.0, 700.0]).unwrap();
        assert_eq!(
            (kasten.x, kasten.y, kasten.w, kasten.h),
            (0.0, 550.0, 800.0, 50.0)
        );
        // Noch unter der Dreipixel-Schwelle (die Zug-Kante): keins.
        assert!(zug_band((800.0, 600.0), (10.0, 10.0), [12.0, 11.0]).is_none());
        // Und ohne Feld gar nichts.
        assert!(zug_band((0.0, 600.0), (10.0, 10.0), [100.0, 100.0]).is_none());
    }
}

// ── Box Z: Gizmo-Grundriss (Projektion + Griff-Treffer) ────────────────

/// Achsen des Schiebe-Kreuzes: Welt-Richtung + Farbe (UE-Manier).
const GIZMO_ACHSEN: [(&str, [f32; 3], [f32; 4]); 3] = [
    ("x", [1.0, 0.0, 0.0], [0.95, 0.25, 0.21, 1.0]),
    ("y", [0.0, 1.0, 0.0], [0.35, 0.85, 0.33, 1.0]),
    ("z", [0.0, 0.0, 1.0], [0.30, 0.55, 1.00, 1.0]),
];

/// Grifflaenge: skaliert mit der Kameradistanz, damit der Kreuzarm
/// pixel-stabil bleibt — dieselbe Laenge fuer Treffer-Test und Overlay.
fn gizmo_laenge(kamera: &EditorCamera, mittelpunkt: [f32; 3]) -> f32 {
    let d = (Vec3::from_array(mittelpunkt) - kamera.position).length();
    (d * 0.15).clamp(0.25, 1000.0)
}

/// Projizierte Gizmo-Striche: Mittelpunkts-Pixel und je Achse ihr
/// Endpunkt-Pixel (nur sichtbare). Leer, wenn der Mittelpunkt hinter
/// der Kamera liegt.
/// Projizierte Achsenenden: (Endpunkt-Pixel, Achsenindex).
type GizmoStriche = Vec<([f32; 2], usize)>;

fn gizmo_striche(
    kamera: &EditorCamera,
    feld: Rect,
    mittelpunkt: [f32; 3],
) -> (Option<[f32; 2]>, GizmoStriche) {
    let mitte = re_editor::scene_view::pixel_aus_welt(kamera, feld.w, feld.h, mittelpunkt);
    let laenge = gizmo_laenge(kamera, mittelpunkt);
    let striche = (0..GIZMO_ACHSEN.len())
        .filter_map(|i| {
            let richtung = GIZMO_ACHSEN[i].1;
            let ende = [
                mittelpunkt[0] + richtung[0] * laenge,
                mittelpunkt[1] + richtung[1] * laenge,
                mittelpunkt[2] + richtung[2] * laenge,
            ];
            re_editor::scene_view::pixel_aus_welt(kamera, feld.w, feld.h, ende).map(|e| (e, i))
        })
        .collect();
    (mitte, striche)
}

/// Box AA: Welche Gizmo-Gestalt der Viewport gerade zeigt und zieht.
/// Das Fenster schaltet per G um; die Werkzeug-Tueren der Agentin
/// (`level.gizmo.rotate/scale/drag`) sind davon unabhaengig.
#[derive(Clone, Copy, PartialEq, Eq)]
enum GizmoModus {
    Schieben,
    Drehen,
    Skalieren,
}

impl GizmoModus {
    const ALLE: [GizmoModus; 3] = [
        GizmoModus::Schieben,
        GizmoModus::Drehen,
        GizmoModus::Skalieren,
    ];
    fn name(self) -> &'static str {
        match self {
            GizmoModus::Schieben => "schieben",
            GizmoModus::Drehen => "drehen",
            GizmoModus::Skalieren => "skalieren",
        }
    }
    fn commit(self) -> &'static str {
        match self {
            GizmoModus::Schieben => "level.gizmo.drag",
            GizmoModus::Drehen => "level.gizmo.rotate",
            GizmoModus::Skalieren => "level.gizmo.scale",
        }
    }
    fn naechster(self) -> GizmoModus {
        let i = Self::ALLE.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALLE[(i + 1) % Self::ALLE.len()]
    }
}

/// On-Basispaare der drei Dreh-Ringe: Kreis in der Ebene senkrecht zur
/// Achse, rechtshandig (u x v = Achse) — dieselbe Hand wie der Kern.
const RING_BASIS: [([f32; 3], [f32; 3]); 3] = [
    ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]), // um X
    ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]), // um Y
    ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), // um Z
];

/// Projizierte Ringsegmente einer Dreh-Achse: 24 Kreispunkte, je zwei
/// hintereinander als Segment — nur wo beide Enden vor der Kamera liegen.
fn ring_segmente(
    kamera: &EditorCamera,
    feld: Rect,
    mittelpunkt: [f32; 3],
    laenge: f32,
    achse_idx: usize,
) -> Vec<([f32; 2], [f32; 2])> {
    let (u, v) = RING_BASIS[achse_idx];
    let randpunkte: Vec<Option<[f32; 2]>> = (0..=24)
        .map(|i| {
            let w = i as f32 * std::f32::consts::TAU / 24.0;
            let (sin_w, cos_w) = w.sin_cos();
            let welt = [
                mittelpunkt[0] + (u[0] * cos_w + v[0] * sin_w) * laenge,
                mittelpunkt[1] + (u[1] * cos_w + v[1] * sin_w) * laenge,
                mittelpunkt[2] + (u[2] * cos_w + v[2] * sin_w) * laenge,
            ];
            re_editor::scene_view::pixel_aus_welt(kamera, feld.w, feld.h, welt)
        })
        .collect();
    randpunkte
        .windows(2)
        .filter_map(|w| match (w[0], w[1]) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => None,
        })
        .collect()
}

/// Abstand eines Punktes zu einem Streckenstueck — Grifftreffer-Test.
fn strecken_abstand(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let la2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if la2 < 1e-6 {
        0.0
    } else {
        (((p[0] - a[0]) * ab[0] + (p[1] - a[1]) * ab[1]) / la2).clamp(0.0, 1.0)
    };
    let dx = p[0] - a[0] - ab[0] * t;
    let dy = p[1] - a[1] - ab[1] * t;
    (dx * dx + dy * dy).sqrt()
}

/// Preset-Beweis ohne Display: einen UI-Frame CPU-seitig rasterisieren
/// und als PNG speichern (CI/Pi — Gate für M4 P1; P2: optionaler
/// Preset-Name, z. B. `ue5`).
/// Lädt ein Modell oder Projekt (`--scene`) ins Kontext-Projekt und
/// bindet, wenn möglich, automatisch die Haut: nur bei vorhandener
/// Mesh-Haut wird die erste Projekt-Animation ins Animations-Dokument
/// übernommen und auf `zeit` gesrubbt. Ohne Haut bleibt das Dokument
/// unberührt — ein reines Terrain-Projekt darf die Pose nie still ändern.
fn load_scene(ctx: &re_editor::EditorContext, path: &std::path::Path, zeit: f32) -> Result<()> {
    let project = if path.extension().and_then(|e| e.to_str()) == Some("wbproj") {
        re_core::project::Project::load(path)?
    } else {
        re_editor::import::import_gltf(path)?.project
    };
    let (knoten, häute, animationen) = {
        let häute = project
            .library
            .meshes
            .values()
            .filter(|m| m.skin.is_some())
            .count();
        (
            project.scene.nodes.len(),
            häute,
            project.library.animations.keys().next().copied(),
        )
    };
    {
        let mut doc = ctx
            .project
            .lock()
            .map_err(|_| anyhow::anyhow!("Projekt-Sperre vergiftet"))?;
        doc.project = Some(project);
        doc.path = Some(path.to_path_buf());
        doc.dirty = false;
    }
    if let Some(aid) = animationen.filter(|_| häute > 0) {
        ctx.call(
            "anim.scene.import",
            serde_json::json!({ "animation": aid.0 }),
        )
        .map_err(|e| anyhow::anyhow!("Szenen-Bindung: {e}"))?;
        if zeit != 0.0 {
            ctx.call("anim.seek", serde_json::json!({ "t": zeit }))
                .map_err(|e| anyhow::anyhow!("Szenen-Zeit: {e}"))?;
        }
    }
    eprintln!(
        "Szene geladen: {} — {knoten} Knoten, {häute} Häute",
        path.display()
    );
    // M15-5: Intro-Boot-Ablauf — nennt das Projektblatt unter 'intro'
    // eine Folge, startet sie durch die Spieler-Tuer; ohne Feld bleibt
    // alles still. Fenster und ui-png/headless gehen denselben Weg.
    let intro = re_editor::seq::intro_start(ctx);
    if intro["gespielt"].as_bool().unwrap_or(false) {
        eprintln!(
            "Intro gestartet: {} (Dauer {} s, UI-Anspruch {})",
            intro["sequenz"], intro["dauer"], intro["ui"]
        );
    }
    Ok(())
}

fn run_ui_png(
    out: PathBuf,
    w: u32,
    h: u32,
    preset: &str,
    scene: Option<PathBuf>,
    scene_time: f32,
) -> Result<()> {
    let mut ui = EditorUi::for_preset(preset)?;
    if let Some(pfad) = scene.as_deref() {
        load_scene(&ui.ctx, pfad, scene_time)?;
    }
    let input = UiInput::default();
    let dl = ui.frame((w, h), &input);
    let rgba = re_render::rasterize(&dl, Some(&ui.atlas), w, h, ui.theme.colors.background);
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p).ok();
    }
    let img = RgbaImage::from_raw(w, h, rgba).context("puffer")?;
    img.save(&out)
        .with_context(|| format!("PNG: {}", out.display()))?;
    eprintln!(
        "preset-frame '{}' ({}x{}) -> {}",
        preset,
        w,
        h,
        out.display()
    );
    Ok(())
}

// ── Fenster-Modus ─────────────────────────────────────────────────────
#[cfg(feature = "window")]
mod live {
    use super::*;
    use re_platform::{
        run_app, App, AppResponse, InputEvent, Key, MouseButton, PlatformEvent, WindowHandleSource,
        WindowOptions,
    };
    use re_wgpu::WgpuBackend;

    const MATERIALS: [Material; 5] = [
        Material {
            name: String::new(),
            base_color: [0.35, 0.55, 0.30, 1.0],
            metallic: 0.0,
            roughness: 0.9,
            emissive: [0.0; 3],
            double_sided: false,
            albedo_texture_id: None,
            normal_texture_id: None,
        },
        Material {
            name: String::new(),
            base_color: [0.45, 0.60, 0.32, 1.0],
            metallic: 0.0,
            roughness: 0.9,
            emissive: [0.0; 3],
            double_sided: false,
            albedo_texture_id: None,
            normal_texture_id: None,
        },
        Material {
            name: String::new(),
            base_color: [0.55, 0.62, 0.38, 1.0],
            metallic: 0.0,
            roughness: 0.9,
            emissive: [0.0; 3],
            double_sided: false,
            albedo_texture_id: None,
            normal_texture_id: None,
        },
        Material {
            name: String::new(),
            base_color: [0.62, 0.66, 0.50, 1.0],
            metallic: 0.0,
            roughness: 0.9,
            emissive: [0.0; 3],
            double_sided: false,
            albedo_texture_id: None,
            normal_texture_id: None,
        },
        Material {
            name: String::new(),
            base_color: [0.70, 0.72, 0.60, 1.0],
            metallic: 0.0,
            roughness: 0.9,
            emissive: [0.0; 3],
            double_sided: false,
            albedo_texture_id: None,
            normal_texture_id: None,
        },
    ];
    const HLOD_MATERIAL: Material = Material {
        name: String::new(),
        base_color: [0.62, 0.66, 0.58, 1.0],
        metallic: 0.0,
        roughness: 0.9,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    };

    /// Material der opt-in See (M14 Kasten 4c): tiefblau, leicht
    /// metallisch, beidseitig — die Netzdrehung traegt das Bild nicht.
    const MEER_MATERIAL: Material = Material {
        name: String::new(),
        base_color: [0.07, 0.16, 0.34, 1.0],
        metallic: 0.2,
        roughness: 0.28,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    };

    /// Kiste 5a: Material der Schaumdecke — kühles Weiß, matte Streuung,
    /// beidseitig (die Decke endet an der Kachelkante); keine Texturen,
    /// kein Shader-Touch: Muster Flussband — eigenes Netz, eigenes Material.
    const SCHAUM_MATERIAL: Material = Material {
        name: String::new(),
        base_color: [0.92, 0.95, 0.97, 1.0],
        metallic: 0.0,
        roughness: 0.9,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    };

    /// Box AB: Material des Landscape-Reliefs — weißer Tint, weil die
    /// Farbe aus dem Farbblatt kommt; beidseitig, damit von unten nicht
    /// durch die Kulisse sieht.
    const LANDSCHAFT_MATERIAL: Material = Material {
        name: String::new(),
        base_color: [1.0, 1.0, 1.0, 1.0],
        metallic: 0.0,
        roughness: 0.85,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    };

    /// Handle des Landscape-Farbblatts in der Backend-Texturablage —
    /// fern der kleinen Nummern, die Blatt-Paletten sonst vergeben.
    const LANDSCHAFT_TEX: u64 = 1 << 40;

    /// M16 Kiste 7: die kuratierten Boden-Karten (randgeglättete
    /// Fassungen aus Kiste 6) als eingebettete PNG-Bytes — das Fenster
    /// bindet sie einmal als Splat-Array (Schicht 0 gras, Schicht 1
    /// fels). Eingelesen statt Pfad-getippt: derselbe Boot-Pfad im
    /// Browser, wo es keine Platte hinter `assets/` gibt.
    const KARTE_GRAS: &[u8] = include_bytes!("../../../../assets/karten/gras.png");
    const KARTE_FELS: &[u8] = include_bytes!("../../../../assets/karten/fels.png");

    /// Standard-Material für Szenen-Maschen ohne eigenen Verweis —
    /// neutral hellgrau, beidseitig (der Viewport soll keine Rückseite
    /// verlieren, Import-Reihenfolge ist ihm egal).
    const SCENE_MATERIAL: Material = Material {
        name: String::new(),
        base_color: [0.72, 0.72, 0.75, 1.0],
        metallic: 0.0,
        roughness: 0.7,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    };

    /// Animations-Takt des Editor-Rahmens — ein fester 60-Hz-Schritt,
    /// damit Wiedergabe über Frames hinweg reproduzierbar bleibt.
    const TICK_DT: f32 = 1.0 / 60.0;

    fn hlod_quad() -> Mesh {
        Mesh {
            name: "hlod_cluster".into(),
            positions: vec![
                [-0.5, 0.0, -0.5],
                [0.5, 0.0, -0.5],
                [0.5, 0.0, 0.5],
                [-0.5, 0.0, 0.5],
            ],
            normals: Some(vec![[0.0, 1.0, 0.0]; 4]),
            indices: Some(vec![0, 1, 2, 0, 2, 3]),
            ..Default::default()
        }
    }

    /// Das Opt-in-Meer (M14 Kiste 4c) als Renderer-Mesh: gebacken aus
    /// `re_editor::meer::meeresflaeche` — demselben Kern, den die Tuer
    /// `meer.flaeche` meldet. 32 Kanten auf 200 m Periode, Wind fest
    /// (10, 0) m/s; der f64→f32-Übergang liegt allein im Bildweg,
    /// Beweise bleiben auf dem f64-Netz. Vorlage-Staerken ausserhalb
    /// der Bibliotheksgrenzen melden ehrlich.
    fn meer_netz(staerke: f64, zeit: f64) -> Result<Mesh> {
        let fl = re_editor::meer::meeresflaeche(32, 200.0, 10.0, 0.0, staerke, 0x5ea1, zeit)
            .map_err(anyhow::Error::msg)?;
        Ok(Mesh {
            name: "meer".into(),
            positions: fl
                .positionen
                .iter()
                .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
                .collect(),
            normals: Some(
                fl.normalen
                    .iter()
                    .map(|n| [n[0] as f32, n[1] as f32, n[2] as f32])
                    .collect(),
            ),
            indices: Some(fl.index),
            ..Default::default()
        })
    }

    /// Das Opt-in-Schaumnetz (M14 Kiste 5a) als Renderer-Mesh: gebacken
    /// aus `re_editor::meer::schaum_netz` — demselben Kern, den die Tuer
    /// `meer.schaumnetz` meldet. Gleiche Kachel wie die See (32 Kanten,
    /// 200 m, Wind (10, 0) m/s); Netzschwelle 0.5, Scheitel 2 cm ueber
    /// der Wasserflaeche. Wo die See keine Weißen Hauben traegt, bleibt
    /// das Netz leer — `None` ist hier die ehrliche Antwort.
    fn schaum_netz(staerke: f64, zeit: f64, schwelle: f64) -> Result<Option<Mesh>> {
        let kern =
            re_editor::meer::brecher_kern(32, 200.0, 10.0, 0.0, staerke, 0x5ea1, zeit, schwelle)
                .map_err(anyhow::Error::msg)?;
        let see = re_editor::meer::meeresflaeche(32, 200.0, 10.0, 0.0, staerke, 0x5ea1, zeit)
            .map_err(anyhow::Error::msg)?;
        let netz = re_editor::meer::schaum_netz(&see, &kern.schaum, 32, 0.5, 0.02)
            .map_err(anyhow::Error::msg)?;
        if netz.index.is_empty() {
            return Ok(None);
        }
        Ok(Some(Mesh {
            name: "schaum".into(),
            positions: netz
                .positionen
                .iter()
                .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
                .collect(),
            normals: Some(
                netz.normalen
                    .iter()
                    .map(|n| [n[0] as f32, n[1] as f32, n[2] as f32])
                    .collect(),
            ),
            indices: Some(netz.index),
            ..Default::default()
        }))
    }

    struct ExecState {
        next_id: u64,
        ids: std::collections::BTreeMap<CellKey, Vec<u64>>,
        chunks: std::collections::BTreeMap<CellKey, Chunk>,
        backend: WgpuBackend,
        releases: usize,
    }
    impl ExecState {
        fn new(backend: WgpuBackend) -> Self {
            Self {
                next_id: 1,
                ids: Default::default(),
                chunks: Default::default(),
                backend,
                releases: 0,
            }
        }
    }
    impl GpuUpload<Chunk> for ExecState {
        fn submit(&mut self, _frame: u64, jobs: Vec<(CellKey, Chunk, u64)>) {
            for (cell, chunk, _bytes) in jobs {
                let id = self.next_id;
                self.next_id += 1;
                if self.backend.upload_cell(id, &chunk.mesh).is_err() {
                    continue;
                }
                self.ids.entry(cell).or_default().push(id);
                self.chunks.insert(cell, chunk);
            }
        }
        fn release(&mut self, cell: CellKey) {
            if let Some(ids) = self.ids.remove(&cell) {
                for id in ids {
                    self.backend.release_cell(id);
                    self.releases += 1;
                }
            }
            self.chunks.remove(&cell);
        }
    }

    /// Boot-Optionen fuer Fenster- und Headless-Ansicht (M16 1c):
    /// Start und Ende der Streustrecke, Vorlagen-Blick (mit
    /// Gelaende-Fahne), Szenen-Blatt, Zeit und Opt-in-Meer. Vor M16 war
    /// jeder davon ein eigener Argument-Knopf; das Struct haelt die
    /// Rufe kurz.
    pub struct Start {
        pub seed_x: Range<f64>,
        pub kamera: Option<(Vec3, f32, f32)>,
        pub gelaende: bool,
        pub scene: Option<PathBuf>,
        pub scene_time: f32,
        pub meer: Option<(f64, f64, Option<f64>)>,
    }

    pub struct EditorApp {
        window_src: Option<WindowHandleSource>,
        size: (u32, u32),
        clip: Clipmap,
        streamer: Streamer<re_world::AsyncSource<Chunk>>,
        handoff: CellHandoff<Chunk>,
        exec: ExecState,
        seeded: Box<dyn Fn(CellKey) -> bool + Send>,
        camera: EditorCamera,
        input: re_platform::InputState,
        keys: Vec<Key>,
        dragging: bool,
        last_mouse: Option<(f64, f64)>,
        speed: f32,
        frames: u64,
        now: f64,
        hlod: re_world::HlodSet,
        outer: f64,
        /// Kiste 4c: Opt-in-Meer (Netz + Wasserlinie) — None ohne `--meer`.
        meer: Option<(Mesh, f64)>,
        /// Kiste 5a: Schaumdecke als eigenes weisses Netz — Some nur
        /// mit `--meer-schaum` (das Flag impliziert `--meer`).
        meer_schaum: Option<Mesh>,
        /// Preset-Rahmen (Manifest + Theme + Widget-Zustand, M4 P1).
        ui: EditorUi,
        /// Eingabe-Kanten für den nächsten UI-Frame.
        ui_pointer: Option<[f32; 2]>,
        ui_pressed: bool,
        ui_released: bool,
        /// Kiste UE10: Rechtsklick-Kante — öffnet Kontext-Menüs.
        ui_rechts: bool,
        ui_wheel: f32,
        ui_chars: String,
        ui_backspace: bool,
        ui_enter: bool,
        /// M17-B4 Tritt 3: Tab-/Leertastenkanten für den UI-Rahmen
        /// (Fokus-Ringern und Aktivierung).
        ui_tab: bool,
        ui_space: bool,
        /// Box Z: zuletzt gespiiegelte Zustands-Kamera (Spiegel-Pfeiler).
        last_mirror: Option<EditorCamera>,
        /// Box Z: linkes Druck-Dreieck fuer Durchklick-Picking.
        drueck_punkt: Option<(f64, f64)>,
        drueck_bewegt: bool,
        /// Box Z: hat den Druck-Frame ein Widget beschlagnahmt?
        druck_beschlagnahmt: bool,
        /// RTS-Scheibe: gehört der aktuelle Druck-Zug der Auswahl
        /// (KlickPick und Zug-Kasten statt Mausblick)?
        rts_faden: bool,
        /// RTS-Scheibe: gehört der aktuelle Druck dem Rechtsklick-Befehl
        /// (faden + rechte Taste — dasselbe Tor, Modus "befehl")?
        rts_befehl: bool,
        /// Box Z: laufender Gizmo-Zug: (Achsenindex, von, nach) in
        /// Feld-Pixeln (von oben links).
        gizmo_zug: Option<(usize, [f32; 2], [f32; 2])>,
        /// Box AA: aktive Gizmo-Art (G schaltet durch).
        gizmo_modus: GizmoModus,
        /// Box AC: Treiber-Meldung der GPU-Uhr (loggt genau einmal).
        gpu_gemeldet: bool,
        /// Box AD: gebundenes Materialprogramm des Spiegels — aendert
        /// es sich, wird die Viewport-Variante neu gesetzt.
        material_text: Option<String>,
        /// M16 Kiste 4: Welt-Same des gebundenen Reliefblatts — weicht
        /// er vom aktuellen ab (project.start), wird neu gebacken.
        relief_samen: Option<i64>,
        /// Box AB: Stempel des Terrain-Dokuments, den die Anzeige
        /// zuletzt spiegelt — ändert er sich, wird neu gebaut.
        terrain_stempel: Option<u64>,
        /// M18 Kiste 1: Weltuhr-Stellung aus dem Projekt-Blatt
        /// (`weltuhr.stellung`) — `None` ohne Schlüssel malt den Frame
        /// bitgleich zur Zeit vor M18 (kein Pin rührt dann).
        weltuhr_satz: Option<re_editor::weltuhr::Satz>,
        /// M18 Kiste 1: Taktzaehler der Blatt-Nachlese (alle 32 Takte).
        weltuhr_takt: u32,
        /// M18 Kiste 1: quantifizierte Jahresphase (1/128 Jahr) — wandert
        /// sie, baut das Relief-Spiegel im neuen Kleid um.
        weltuhr_stufe: u32,
        /// M18 Kiste 1: Himmelsklarfarbe der Uhr fuer das Fenster
        /// (`Some` nur mit Uhr).
        weltuhr_himmel: Option<[f32; 4]>,
        /// Box AB: gespiegeltes Relief (Kantenlänge, Mesh, Streu-Bündel);
        /// `None`, solange das Dokument kein Raster trägt.
        terrain_anzeige: Option<(u32, Mesh, Vec<re_editor::terrain::StreuBuendel>)>,
        /// M16 Kiste 7: gebundenes Terrain-Splattierungs-Programm —
        /// aendert es sich, wird der zweite Programm-Slot neu gesetzt.
        terrain_text: Option<String>,
        /// M16 Kiste 7: Ist das Splat-Set (gras·fels) bereits gebunden?
        splats_aktiv: bool,
        /// M16 Kiste 7: Wurde das Splat-Set schon versucht (einmal
        /// Fehlversuch reicht — nicht jede Frame erneut klopfen)?
        splats_versuch: bool,
    }

    impl EditorApp {
        pub fn new(cells_dir: PathBuf, preset: &str, start: Start) -> Result<Self> {
            let Start {
                seed_x,
                kamera,
                gelaende: _,
                scene,
                scene_time,
                meer,
            } = start;
            let (seed_x0, seed_x1) = (seed_x.start, seed_x.end);
            let clip_cfg = ClipmapConfig {
                base_cell: BASE_CELL,
                radius: 2,
                levels: 3,
            };
            let clip = Clipmap::new(clip_cfg);
            let store = re_world::FileStore::new(&cells_dir);
            let codec: re_world::CellCodec<Chunk> = Arc::new(decode_chunk);
            let source = re_world::AsyncSource::new(store, codec, 4);
            let streamer = Streamer::new(
                source,
                StreamConfig {
                    budget_bytes: 100_000,
                    max_inflight: 64,
                },
            );
            let handoff = CellHandoff::<Chunk>::new(HandoffConfig {
                slots: 3,
                upload_limit_bytes: 4 * 1024 * 1024,
                retire_frames: 2,
            });
            let outer = clip_cfg.cell_size(clip_cfg.levels - 1);
            let hlod = re_world::HlodSet::new(re_world::HlodConfig {
                cell_size: outer,
                take_over: clip_cfg.outer_radius(),
                fade_out: clip_cfg.outer_radius() * 8.0,
                hysteresis: 0.05,
            });
            let seeded = move |key: CellKey| -> bool {
                let s = clip_cfg.cell_size(key.level);
                let gx0 = (seed_x0 / s).floor() as i64;
                let gx1 = (seed_x1 / s).floor() as i64;
                let gz0 = (-SEED_HALF_Z / s).floor() as i64;
                let gz1 = (SEED_HALF_Z / s).floor() as i64;
                key.x >= gx0 && key.x <= gx1 && key.y >= gz0 && key.y <= gz1
            };
            let ui = EditorUi::for_preset(preset)?;
            if let Some(pfad) = scene.as_deref() {
                load_scene(&ui.ctx, pfad, scene_time)?;
            }
            // Kiste 4c: das Opt-in-Meer wird einmal gebacken — ruhig
            // bei Zeit 0; der Sichtbarkeitsbeweis laeuft headless.
            // Kiste 5a: die Schaumdecke wandert als zweites Netz mit.
            let (meer, meer_schaum) = match meer {
                Some((staerke, linie, schaum)) => (
                    Some((meer_netz(staerke, 0.0)?, linie)),
                    match schaum {
                        Some(schwelle) => schaum_netz(staerke, 0.0, schwelle)?,
                        None => None,
                    },
                ),
                None => (None, None),
            };
            Ok(Self {
                window_src: None,
                size: (1280, 720),
                clip,
                streamer,
                handoff,
                exec: ExecState::new(WgpuBackend::new()),
                seeded: Box::new(seeded),
                camera: kamera.map_or_else(
                    || EditorCamera::new(Vec3::new(0.0, 80.0, 0.0)),
                    |(ort, dreh, neigung)| EditorCamera {
                        position: ort,
                        yaw: dreh,
                        pitch: neigung,
                        fov: None,
                    },
                ),
                input: Default::default(),
                keys: Vec::new(),
                dragging: false,
                last_mouse: None,
                speed: 40.0,
                frames: 0,
                now: 0.0,
                hlod,
                outer,
                meer,
                meer_schaum,
                ui,
                ui_pointer: None,
                ui_pressed: false,
                ui_released: false,
                ui_rechts: false,
                ui_wheel: 0.0,
                ui_chars: String::new(),
                ui_backspace: false,
                ui_enter: false,
                ui_tab: false,
                ui_space: false,
                last_mirror: None,
                drueck_punkt: None,
                drueck_bewegt: false,
                druck_beschlagnahmt: false,
                rts_faden: false,
                rts_befehl: false,
                gizmo_zug: None,
                gizmo_modus: GizmoModus::Schieben,
                gpu_gemeldet: false,
                material_text: None,
                relief_samen: None,
                terrain_stempel: None,
                weltuhr_satz: None,
                weltuhr_takt: 0,
                weltuhr_stufe: u32::MAX,
                weltuhr_himmel: None,
                terrain_anzeige: None,
                terrain_text: None,
                splats_aktiv: false,
                splats_versuch: false,
            })
        }

        fn held(&self, k: Key) -> bool {
            self.keys.contains(&k)
        }

        /// Lebt die RTS-Scheibe (Roster oder laufendes Schaustueck)?
        /// Dann hoert die Maus im Viewport auf sie — sonst nicht.
        fn rts_lebt(&self) -> bool {
            self.ui
                .ctx
                .call("rts.stand", serde_json::json!({}))
                .is_ok_and(|s| {
                    s["einheiten"].as_array().is_some_and(|e| !e.is_empty())
                        || s["schau"].is_object()
                })
        }

        /// RTS-Scheibe: bekommt dieser Druck die Auswahl-Hand? Ein
        /// Viewport-Druck ohne Gizmo, ohne laufende Schnittsperre —
        /// und nur, waehrend eine Scheibe lebt.
        fn rts_druck(&self) -> bool {
            self.dragging && self.gizmo_zug.is_none() && !self.ui.cutsperre && self.rts_lebt()
        }

        /// RTS-Scheibe: die Zifferntaste — mit Auswahl legt sie sie
        /// in den Platz (`rts.gruppe`), ohne Auswahl ruft sie ihn.
        /// Ohne Scheibe schweigt die Taste; Absagen melden ins Panel.
        fn rts_gruppe(&mut self, nr: u8) {
            if !self.rts_lebt() {
                return;
            }
            let hat_wahl = self
                .ui
                .ctx
                .call("rts.stand", serde_json::json!({}))
                .is_ok_and(|s| s["gewaehlt"].as_array().is_some_and(|w| !w.is_empty()));
            let argen = if hat_wahl {
                serde_json::json!({ "nr": nr })
            } else {
                serde_json::json!({ "nr": nr, "rufen": true })
            };
            match self.ui.ctx.call("rts.gruppe", argen) {
                Ok(v) => {
                    if hat_wahl {
                        let n = v["einheiten"]
                            .as_array()
                            .map(|a| a.len())
                            .unwrap_or_default();
                        self.ui.log(format!("gruppe {nr}: {n} gelegt"));
                    } else {
                        let n = v["gewaehlt"]
                            .as_array()
                            .map(|a| a.len())
                            .unwrap_or_default();
                        self.ui.log(format!("gruppe {nr}: {n} gerufen"));
                    }
                }
                Err(e) => self.ui.log(format!("rts.gruppe FEHLER: {e}")),
            }
        }

        /// M18 Kiste 1: das Kleid der Weltuhr jetzt — `None` ohne
        /// Blatt-Schluessel (dann malt das Relief bitgleich zur Zeit
        /// vor M18).
        fn weltuhr_kleid(&self) -> Option<re_editor::weltuhr::Kleid> {
            let s = self.weltuhr_satz?;
            let zeit = re_editor::weltuhr::weltzeit(self.now, &s).ok()?;
            re_editor::weltuhr::kleid(zeit, &s).ok()
        }

        /// Passt ein gerade gedrückter Key zu einem Manifest-Shortcut?
        /// Liefert das zugehörige Command (Modifikatoren aus dem
        /// gedrückten Zustand, Namen aus dem Manifest — ADR-0001).
        fn match_shortcut(&self, key: Key) -> Option<re_editor::LayoutCommand> {
            let name = format!("{key:?}");
            let ctrl = self.held(Key::ControlLeft) || self.held(Key::ControlRight);
            let shift = self.held(Key::ShiftLeft) || self.held(Key::ShiftRight);
            let alt = self.held(Key::AltLeft) || self.held(Key::AltRight);
            // Ein Kurtzel ohne Modifikator (z. B. Entf) darf nicht in
            // ein Textfeld greifen — hat ein Widget Tastatur-Fokus,
            // gehort die Taste ihm.
            if !ctrl && !alt && !shift && self.ui.state.has_kbd_focus() {
                return None;
            }
            self.ui
                .manifest
                .shortcuts
                .iter()
                .find(|s| s.key == name && s.ctrl == ctrl && s.shift == shift && s.alt == alt)
                .map(|s| re_editor::LayoutCommand {
                    id: s.capability.clone(),
                    capability: s.capability.clone(),
                    args: s.args.clone(),
                    separator: false,
                    submenu: Vec::new(),
                    check: None,
                })
        }

        /// Zeiger liegt über dem Viewport-Fenster (Szene, kein Panel)?
        fn over_viewport(&self) -> bool {
            self.ui_pointer
                .is_some_and(|p| self.ui.viewport.contains(p[0], p[1]))
        }

        /// Box Z: Liegt der Zeiger auf einer Gizmo-Achse (unterhalb der
        /// Tab-Leiste, naechster Abstand bis 10 Pixel)? Liefert Achsen-
        /// index und Startpunkt in Feld-Pixeln.
        fn gizmo_greifen(&self) -> Option<(usize, [f32; 2], [f32; 2])> {
            let pt = self.ui_pointer?;
            let (feld, tab_h) = self.ui.viewport_feld();
            if feld.w <= 0.0
                || feld.h <= 0.0
                || !feld.contains(pt[0], pt[1])
                || pt[1] < feld.y + f64::from(tab_h) as f32
            {
                return None;
            }
            let mittelpunkt = self.gizmo_anker()?;
            let laenge = gizmo_laenge(&self.camera, mittelpunkt);
            let (abstand, achse) = match self.gizmo_modus {
                GizmoModus::Drehen => {
                    // Nächster Abstand zu einem der drei projizierten Ringe.
                    let mut best: Option<(f32, usize)> = None;
                    for i in 0..3 {
                        for (a, b) in ring_segmente(&self.camera, feld, mittelpunkt, laenge, i) {
                            let d = strecken_abstand(pt, a, b);
                            if best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, i));
                            }
                        }
                    }
                    best?
                }
                GizmoModus::Schieben | GizmoModus::Skalieren => {
                    let (mitte, striche) = gizmo_striche(&self.camera, feld, mittelpunkt);
                    let mitte = mitte?;
                    striche
                        .iter()
                        .map(|(ende, i)| (strecken_abstand(pt, mitte, *ende), *i))
                        .min_by(|a, b| a.0.total_cmp(&b.0))?
                }
            };
            // Griffschwelle: Arme grobzügiger als die feinen Ringe.
            let schwelle = if self.gizmo_modus == GizmoModus::Drehen {
                8.0
            } else {
                10.0
            };
            if abstand > schwelle {
                return None;
            }
            let start = [pt[0] - feld.x, pt[1] - feld.y];
            Some((achse, start, start))
        }

        /// Box Z: Anker des Gizmos aus der Auswahl (Mittelpunkt), oder
        /// `None` ohne Auswahl — die Tur ist dieselbe wie im Overlay.
        fn gizmo_anker(&self) -> Option<[f32; 3]> {
            let g = self
                .ui
                .ctx
                .call("level.gizmo.get", serde_json::json!({}))
                .ok()?;
            let liste = g["mittelpunkt"].as_array()?;
            let mp: Vec<f32> = liste
                .iter()
                .filter_map(|v| v.as_f64())
                .map(|v| v as f32)
                .collect();
            <[f32; 3]>::try_from(mp).ok()
        }
    }

    impl App for EditorApp {
        fn attach_window(&mut self, window: WindowHandleSource) {
            self.window_src = Some(window);
        }

        /// M17-B4 Tritt 2: Der Desktop-Treiber meldet, ob ein Lesegeraet
        /// am Fenster haengt. Nur dann sammelt der naechste UI-Frame
        /// Semantic-Knoten; ohne Lesegeraet bleibt der Pass zu.
        fn access_enabled(&mut self, on: bool) {
            self.ui.spuer = on;
        }

        /// M17-B4 Tritt 3: Das Lesegeraet waehlt eine Tuer an. Fokus
        /// setzt den Tastatur-Ring, Aktivierung zindet sie naechsten
        /// Frame genau einmal (verbraucht sich).
        fn access_action(&mut self, id: &str, aktion: re_platform::AccessAction) {
            use re_platform::AccessAction;
            match aktion {
                AccessAction::Activate => self.ui.state.request_action(id),
                AccessAction::Focus => self.ui.state.focus_named(id),
            }
        }

        /// Die im letzten Frame gesammelten Tueren in die neutrale
        /// a11y-Sprache des Treibers heben (Rollen + Rechtecke).
        fn access_nodes(&mut self) -> Vec<re_platform::AccessNode> {
            use re_platform::{AccessNode, AccessRole};
            use re_render::ui::widgets::SemRole;
            self.ui
                .zugriff
                .drain(..)
                .map(|n| {
                    let role = match n.role {
                        SemRole::Group => AccessRole::Group,
                        SemRole::Label => AccessRole::Label,
                        SemRole::Button => AccessRole::Button,
                        SemRole::CheckBox => AccessRole::CheckBox,
                        SemRole::RadioButton => AccessRole::RadioButton,
                        SemRole::TextInput => AccessRole::TextInput,
                        SemRole::Slider => AccessRole::Slider,
                        SemRole::Tab => AccessRole::Tab,
                        SemRole::ListItem => AccessRole::ListItem,
                        SemRole::ScrollArea => AccessRole::ScrollArea,
                    };
                    let r = n.rect;
                    let rect = [r.x as f64, r.y as f64, r.right() as f64, r.bottom() as f64];
                    let mut node = AccessNode::new(&n.id, role, &n.name, rect);
                    if let Some(v) = n.value {
                        node = node.value(v);
                    }
                    if let Some(t) = &n.text {
                        node = node.text(t);
                    }
                    if let Some(c) = n.checked {
                        node = node.checked(c);
                    }
                    node.focused = n.focused;
                    node
                })
                .collect()
        }

        fn on_event(&mut self, event: PlatformEvent) -> AppResponse {
            match event {
                PlatformEvent::Created { width, height, .. } => {
                    self.size = (width.max(1), height.max(1));
                    let mut backend = WgpuBackend::new();
                    if let Some(src) = &self.window_src {
                        backend.set_window_source(src.as_any()).ok();
                    }
                    if backend.init().is_err() {
                        return AppResponse::Exit;
                    }
                    backend.resize(self.size.0, self.size.1);
                    self.exec.backend = backend;
                    eprintln!("re-editor: {}x{} — WASD/QE fliegen, Maus ziehen = Blick, Rad = Tempo, Esc = Ende",
                        self.size.0, self.size.1);
                    AppResponse::Continue
                }
                PlatformEvent::Resized { width, height, .. } => {
                    self.size = (width.max(1), height.max(1));
                    self.exec.backend.resize(self.size.0, self.size.1);
                    AppResponse::Continue
                }
                PlatformEvent::Input(ev) => {
                    self.input.apply(&ev);
                    match ev {
                        InputEvent::Key {
                            key,
                            pressed,
                            repeat,
                        } => {
                            if pressed && !repeat {
                                // Manifest-Shortcuts haben Vorrang (Ctrl+S/Z/Y).
                                if let Some(cmd) = self.match_shortcut(key) {
                                    re_editor::panels::run_command(
                                        &self.ui.ctx,
                                        &mut self.ui.panels,
                                        &cmd,
                                    );
                                } else if key == Key::Escape && self.ui.cutlief {
                                    // M15-5: Skip-Taste — laeuft der Player,
                                    // gehoert Esc ihm; er weicht durch
                                    // dieselbe Tuer, die auch die Agentin
                                    // benutzt. Danach ist Esc wieder Ende.
                                    let _ =
                                        self.ui.ctx.call("cutscene.skip", serde_json::json!({}));
                                } else if key == Key::Escape {
                                    return AppResponse::Exit;
                                } else if key == Key::G && !self.ui.hat_fokus() {
                                    // Box AA: Gizmo-Art durchschalten.
                                    self.gizmo_modus = self.gizmo_modus.naechster();
                                    self.ui.log(format!(
                                        "gizmo-modus: {} (G)",
                                        self.gizmo_modus.name()
                                    ));
                                } else if !self.ui.hat_fokus() {
                                    // RTS-Scheibe: die Zifferntasten sind
                                    // die Gruppenplaetze — legen ohne,
                                    // rufen mit Auswahl; ohne Scheibe
                                    // schweigen sie wie zuvor.
                                    let gruppe = match key {
                                        Key::Digit1 | Key::Numpad1 => Some(1),
                                        Key::Digit2 | Key::Numpad2 => Some(2),
                                        Key::Digit3 | Key::Numpad3 => Some(3),
                                        Key::Digit4 | Key::Numpad4 => Some(4),
                                        Key::Digit5 | Key::Numpad5 => Some(5),
                                        Key::Digit6 | Key::Numpad6 => Some(6),
                                        Key::Digit7 | Key::Numpad7 => Some(7),
                                        Key::Digit8 | Key::Numpad8 => Some(8),
                                        Key::Digit9 | Key::Numpad9 => Some(9),
                                        _ => None,
                                    };
                                    if let Some(nr) = gruppe {
                                        self.rts_gruppe(nr);
                                    }
                                }
                                if key == Key::Enter {
                                    self.ui_enter = true;
                                }
                                if key == Key::Tab {
                                    self.ui_tab = true;
                                }
                                if key == Key::Space {
                                    self.ui_space = true;
                                }
                                if key == Key::Backspace {
                                    self.ui_backspace = true;
                                }
                            }
                            if pressed {
                                if !self.keys.contains(&key) {
                                    self.keys.push(key);
                                }
                            } else {
                                self.keys.retain(|k| *k != key);
                            }
                        }
                        InputEvent::Char(c) => {
                            if !c.is_control() {
                                self.ui_chars.push(c);
                            }
                        }
                        InputEvent::MouseMove { x, y } => {
                            self.ui_pointer = Some([x as f32, y as f32]);
                            let delta = self.last_mouse.map(|(px, py)| (x - px, y - py));
                            self.last_mouse = Some((x, y));
                            // M15-3: Mausblick? Dem Spieler gehoert er,
                            // solange seine Kamera-Spur laeuft. Die
                            // RTS-Scheibe legt den Zug fest: dann gehoert
                            // die Bewegung dem Auswahl-Kasten.
                            if self.dragging && !self.ui.cutsperre && !self.rts_faden {
                                if let Some((dx, dy)) = delta {
                                    self.camera.look(-(dx as f32) * 0.003, -(dy as f32) * 0.003);
                                }
                            }
                            // Box Z: ab drei Pixeln Weg ist der Klick ein Zug.
                            if let Some((sx, sy)) = self.drueck_punkt {
                                let dx = x - sx;
                                let dy = y - sy;
                                if dx * dx + dy * dy > 9.0 {
                                    self.drueck_bewegt = true;
                                }
                            }
                            // Box Z: der Gizmo-Griff folgt dem Zeiger.
                            if let Some((_, _, nach)) = &mut self.gizmo_zug {
                                let feld = self.ui.viewport_feld().0;
                                *nach = [x as f32 - feld.x, y as f32 - feld.y];
                            }
                        }
                        InputEvent::MouseButton {
                            button: MouseButton::Left,
                            pressed,
                        } => {
                            if pressed {
                                self.ui_pressed = true;
                                self.drueck_punkt =
                                    self.ui_pointer.map(|p| (p[0] as f64, p[1] as f64));
                                self.drueck_bewegt = false;
                                // Box Z: Der Druck auf einen Gizmo-Griff
                                // geht vor — die Achse beansprucht den Zug,
                                // die Kamera fliegt nicht. Sonst gilt die
                                // Widget-Regel: Panels nehmen zuerst.
                                self.gizmo_zug = self.gizmo_greifen();
                                self.dragging = self.gizmo_zug.is_none() && self.over_viewport();
                                // RTS-Scheibe: ein Druck im Viewport ohne
                                // Gizmo gehoert der Auswahl (Klick oder Zug).
                                self.rts_faden = self.rts_druck();
                                self.rts_befehl = false;
                            } else {
                                self.ui_released = true;
                            }
                        }
                        InputEvent::MouseButton {
                            button: MouseButton::Right,
                            pressed,
                        } => {
                            // Rechts ist der Befehl: ein Druck waehrend
                            // eine Scheibe lebt hoert dem Mausblick auf
                            // und ruehrt die Auswahl — dieselbe Tuer wie
                            // fuer die Agentin, Modus "befehl".
                            if pressed {
                                self.rts_faden = self.rts_druck();
                                self.rts_befehl = self.rts_faden;
                                if self.rts_faden {
                                    self.drueck_punkt =
                                        self.ui_pointer.map(|p| (p[0] as f64, p[1] as f64));
                                    self.drueck_bewegt = false;
                                } else {
                                    // Kiste UE10: gehört der Rechtsklick
                                    // nicht der RTS-Scheibe, ist er die
                                    // Menü-Kante für die Panel-Flächen.
                                    self.ui_rechts = true;
                                }
                            } else if self.rts_befehl {
                                self.ui_released = true;
                            }
                        }
                        InputEvent::Wheel { dy, .. } => {
                            self.ui_wheel += dy as f32 * 24.0;
                            if self.over_viewport() {
                                let f = (1.0 - dy as f32 * 0.1).clamp(0.5, 2.0);
                                self.speed = (self.speed * f).clamp(5.0, 400.0);
                            }
                        }
                        _ => {}
                    }
                    AppResponse::Continue
                }
                PlatformEvent::Tick { dt, .. } => {
                    // Profiler (M11 Box V): der ganze Takt ist ein Frame,
                    // Panel-Rahmen und Renderer-Aufruf sind benannte
                    // Abschnitte — reine Laufzeit-Telemetrie, nie Historie.
                    let tick_start = std::time::Instant::now();
                    self.now += dt as f64;
                    // M15-3: die Ansprueche des Spielers — einmal pro
                    // Takt gelesen, reine Telemetrie, nie Historie.
                    if let Ok(s) = self.ui.ctx.call("cutscene.status", serde_json::json!({})) {
                        self.ui.cutsperre = s["eingabe_gesperrt"].as_bool().unwrap_or(false);
                        self.ui.schnitt_ui = s["ui_versteckt"].as_bool().unwrap_or(false);
                        self.ui.cutlief = s["laeuft"].as_bool().unwrap_or(false);
                    }
                    // Flugsteuerung nur ohne Textfeld-Fokus — getippter
                    // Text gehört dem Widget, nicht der Kamera.
                    // M15-3: eine laufende Kamera-Spur hat die
                    // Flugsteuerung — erst der Spieler gibt sie frei.
                    if !self.ui.state.has_focus() && !self.ui.cutsperre {
                        let speed = self.speed * dt;
                        let boost = if self.held(Key::ShiftLeft) || self.held(Key::ShiftRight) {
                            4.0
                        } else {
                            1.0
                        };
                        let fwd = self.camera.forward();
                        let right = self.camera.right();
                        let mut move_by = Vec3::ZERO;
                        if self.held(Key::W) {
                            move_by += fwd * speed * boost;
                        }
                        if self.held(Key::S) {
                            move_by -= fwd * speed * boost;
                        }
                        if self.held(Key::D) {
                            move_by += right * speed * boost;
                        }
                        if self.held(Key::A) {
                            move_by -= right * speed * boost;
                        }
                        if self.held(Key::E) {
                            move_by += Vec3::Y * speed * boost;
                        }
                        if self.held(Key::Q) {
                            move_by -= Vec3::Y * speed * boost;
                        }
                        self.camera.translate(move_by);
                    }
                    // Box Z: gemeinsame Szenen-Kamera — Fenster und Zustand
                    // sind pro Takt eins. Hat Konsole oder Agentin den
                    // Zustand verbogen, uebernimmt das Fenster; sonst
                    // spiegelt der Zustand die Flugkamera. Picking und
                    // Gizmo rechnen damit immer gegen die sichtbare Kamera.
                    if let Ok(mut s) = self.ui.ctx.state.lock() {
                        let neu = re_editor::scene_view::kamera_spiegel(
                            self.last_mirror,
                            &s.camera,
                            &self.camera,
                        );
                        s.camera = neu;
                        self.camera = neu;
                        self.last_mirror = Some(neu);
                    }
                    self.input.frame_start();

                    let cam2 = Vec2::new(self.camera.position.x, self.camera.position.z);
                    self.clip.set_center(cam2);
                    let _ = self.hlod.update(cam2);
                    self.streamer.set_now(self.now);
                    self.streamer.sync_demand(
                        self.clip
                            .cells()
                            .iter()
                            .filter(|a| (self.seeded)(a.key))
                            .map(|a| (a.key, Priority(a.key.level, a.dist_base))),
                    );
                    let delta = self.streamer.drive();
                    for (cell, chunk) in delta.loaded {
                        self.handoff.enqueue(cell, chunk, BLOCK_BYTES as u64);
                    }
                    for cell in delta.evicted {
                        self.handoff.evict(cell);
                    }
                    self.handoff.tick(&mut self.exec);

                    // M18 Kiste 1: die Weltuhr — das Projekt-Blatt wird
                    // alle 32 Takte nach `weltuhr.stellung` befragt. Ohne
                    // Schluessel bleibt alles, wie es war (die Bild-Pins
                    // ruehren sich nicht). Mit ihr speist die Uhr:
                    // Himmelsfarbe ins Fenster, Sonnenstrahl in den
                    // Lichtwinkel, Jahreskleid in das Relief-Spiegel.
                    self.weltuhr_takt += 1;
                    if self.weltuhr_takt.is_multiple_of(32) {
                        let satz = {
                            let doc = self.ui.ctx.project.lock().expect("Projekt-Sperre");
                            doc.project
                                .as_ref()
                                .and_then(|p| p.einstellungen.get(re_editor::weltuhr::SCHLUESSEL))
                                .and_then(|v| re_editor::weltuhr::Satz::aus_wert(v).ok())
                        };
                        if satz != self.weltuhr_satz {
                            if satz.is_none() {
                                // Uhr aus — das Licht kehrt auf die
                                // Nennrichtung zurueck, der Himmel auf Blau.
                                let _ = self.exec.backend.set_light_dir(re_wgpu::LIGHT_DIR, 0.0);
                            }
                            self.weltuhr_satz = satz;
                            self.weltuhr_himmel = None;
                            self.weltuhr_stufe = u32::MAX;
                            self.terrain_stempel = None;
                        }
                    }
                    if let Some(s) = self.weltuhr_satz {
                        if let Ok(zeit) = re_editor::weltuhr::weltzeit(self.now, &s) {
                            if let Ok(h) = re_editor::weltuhr::himmelsfarbe(zeit, &s) {
                                self.weltuhr_himmel =
                                    Some([h[0] as f32, h[1] as f32, h[2] as f32, 1.0]);
                            }
                            if let Ok(so) = re_editor::weltuhr::sonne(zeit, &s) {
                                let _ = self.exec.backend.set_light_dir(
                                    [
                                        so.richtung[0] as f32,
                                        so.richtung[1] as f32,
                                        so.richtung[2] as f32,
                                    ],
                                    so.tag_phase as f32,
                                );
                            }
                            let stufe = re_editor::weltuhr::phasen(zeit, &s)
                                .map(|(_, jp)| (jp * 128.0).floor() as u32)
                                .unwrap_or(u32::MAX);
                            if stufe != self.weltuhr_stufe {
                                self.weltuhr_stufe = stufe;
                                self.terrain_stempel = None; // Spiegel im neuen Kleid
                            }
                        }
                    }
                    // Box AB: Spiegel des Terrain-Dokuments — dieselben
                    // Kerne, aus denen `terrain.mesh` misst (Paritaets-
                    // Doktrin: was die Agentin abliest, steht auf der
                    // Karte). Gebaut wird nur, wenn der Stempel wandert.
                    {
                        let kleid = self.weltuhr_kleid();
                        let spiegel = {
                            let d = self.ui.ctx.terrain.lock().expect("Terrain-Sperre");
                            let stempel = re_editor::terrain::dokumente_stempel(&d);
                            if self.terrain_stempel == Some(stempel) {
                                None
                            } else {
                                let mut bundel = re_editor::terrain::streu_buendel(&d);
                                if let Some(k) = &kleid {
                                    for b in bundel.iter_mut() {
                                        b.farbe = re_editor::weltuhr::farbe_kleiden(b.farbe, k);
                                    }
                                }
                                Some((
                                    stempel,
                                    re_editor::terrain::gelaende_mesh(&d),
                                    bundel,
                                    re_editor::terrain::gelaende_textur_mit_kleid(
                                        &d,
                                        kleid.as_ref(),
                                    ),
                                    d.seiten,
                                ))
                            }
                        };
                        if let Some((stempel, mesh, bundel, blatt, seiten)) = spiegel {
                            if let Some(mesh) = mesh {
                                if let Some(blatt) = blatt {
                                    let _ = self.exec.backend.upload_texture(
                                        LANDSCHAFT_TEX,
                                        &blatt,
                                        seiten,
                                        seiten,
                                    );
                                }
                                self.terrain_anzeige = Some((seiten, mesh, bundel));
                            } else {
                                self.terrain_anzeige = None;
                            }
                            self.terrain_stempel = Some(stempel);
                        }
                    }
                    // Box AC: Treiber-Meldung der GPU-Uhr — genau
                    // einmal, noch vor den Projekt-Sperren des Frames
                    // (die borgen self.ui bis weit hinterm Render).
                    if !self.gpu_gemeldet {
                        self.gpu_gemeldet = true;
                        self.ui.log(if self.exec.backend.gpu_timing_supported() {
                            "gpu-takt: aktiv (werte hängen ~1 frame nach)".into()
                        } else {
                            "gpu-takt: treiber ohne timestamp-abfragen".into()
                        });
                    }
                    // Box AD: Material-Spiegel — ein leeres Dokument
                    // laesst die Basis-Pipeline (Bild bitgleich zur
                    // Zeit vor Box AD), jedes gefuellte gueltige
                    // Dokument kompiliert zur Viewport-Variante, ein
                    // ungueltiges loest ehrlich die Bindung. Gesehen
                    // wird durch denselben Kern wie material.compile.
                    {
                        let (kompilat, graph_textur) = {
                            let doc = self.ui.ctx.material.lock().expect("Material-Sperre");
                            if doc.knoten.is_empty() {
                                (None, None)
                            } else {
                                (doc.wgsl().ok(), doc.erste_textur())
                            }
                        };
                        if kompilat != self.material_text {
                            self.exec.backend.bind_material_graph(kompilat.as_deref());
                            self.ui.log(match (&kompilat, &graph_textur) {
                                (Some(_), Some(p)) => format!(
                                    "material: variante gebunden — tappt batch-albedo '{p}'"
                                ),
                                (Some(_), None) => "material: variante gebunden".into(),
                                (None, _) => "material: variante geloest".into(),
                            });
                            // M16 Kiste 4: zum gebundenen Graph hoert das
                            // Reliefblatt — backen, wenn die Welt einen
                            // anderen Same traegt als das letzte Blatt.
                            if kompilat.is_some() && self.relief_samen != Some(relief::weltgleich())
                            {
                                let samen = relief::weltgleich();
                                let mut werte =
                                    Vec::with_capacity((RELIEF_SEITE * RELIEF_SEITE) as usize);
                                for iz in 0..RELIEF_SEITE {
                                    for ix in 0..RELIEF_SEITE {
                                        let x = RELIEF_ORIGIN[0] + ix as f32 * RELIEF_STEP;
                                        let z = RELIEF_ORIGIN[1] + iz as f32 * RELIEF_STEP;
                                        werte.push(relief::hoehe(x as f64, z as f64) as f32);
                                    }
                                }
                                match self.exec.backend.bind_relief(
                                    RELIEF_ORIGIN,
                                    RELIEF_STEP,
                                    RELIEF_SEITE,
                                    &werte,
                                ) {
                                    Ok(()) => {
                                        self.relief_samen = Some(samen);
                                        self.ui.log(format!(
                                            "material: relief-blatt {RELIEF_SEITE}x{RELIEF_SEITE} \
                                             gebunden (same {samen})"
                                        ));
                                    }
                                    Err(meldung) => self.ui.log(format!(
                                        "material: relief-blatt abgelehnt — {meldung}"
                                    )),
                                }
                            }
                            self.material_text = kompilat;
                        }
                    }

                    // M16 Kiste 7: Terrain-Programm — die kuratierte
                    // Bodenregel des Terrain-Dokuments kompiliert zum
                    // Splat-Graphen und hängt am zweiten Programm-Slot;
                    // das Karten-Set (gras·fels, eingebettet) bindet das
                    // Fenster einmal. Scheitert es, bleibt der Grund
                    // ehrlich auf dem Farbblatt-Pfad (Log sagt warum).
                    {
                        let (splat_regel, seiten) = {
                            let d = self.ui.ctx.terrain.lock().expect("Terrain-Sperre");
                            (d.splat, d.seiten)
                        };
                        let kompilat = if splat_regel.an && seiten > 0 {
                            re_editor::terrain::boden_graph(&splat_regel).wgsl().ok()
                        } else {
                            None
                        };
                        if kompilat != self.terrain_text {
                            if let Some(text) = &kompilat {
                                if !self.splats_aktiv && !self.splats_versuch {
                                    self.splats_versuch = true;
                                    match self
                                        .exec
                                        .backend
                                        .bind_splats_bytes(&[KARTE_GRAS, KARTE_FELS])
                                    {
                                        Ok(()) => {
                                            self.splats_aktiv = true;
                                            self.ui.log(
                                                "terrain: splat-set gebunden (gras·fels)".into(),
                                            );
                                        }
                                        Err(meldung) => self.ui.log(format!(
                                            "terrain: splat-set abgelehnt — {meldung}"
                                        )),
                                    }
                                }
                                if self.splats_aktiv {
                                    self.exec.backend.bind_terrain_graph(Some(text));
                                    self.ui.log("terrain: splat-programm gebunden".into());
                                    self.terrain_text = Some(text.clone());
                                }
                            } else if self.terrain_text.take().is_some() {
                                self.exec.backend.bind_terrain_graph(None);
                                self.ui.log("terrain: splat-programm geloest".into());
                            }
                        }
                    }

                    let materials = &MATERIALS;
                    let hlod_quads = hlod_quad();
                    let hlod_material = &HLOD_MATERIAL;
                    let meer_material = &MEER_MATERIAL;
                    let schaum_material = &SCHAUM_MATERIAL;
                    let mut camera = self.camera.camera(self.size.0, self.size.1);
                    // M18 Kiste 1: traegt das Projekt eine Weltuhr, malt
                    // sie die Himmel klarfarbe — ohne Uhr bleibt der
                    // Vorgabe-Wert bitgleich stehen.
                    if let Some(h) = self.weltuhr_himmel {
                        camera.clear_color = h;
                    }
                    let mut batches: Vec<DrawBatch> = Vec::new();
                    for cell in self.handoff.resident_cells() {
                        let (Some(ids), Some(chunk)) =
                            (self.exec.ids.get(&cell), self.exec.chunks.get(&cell))
                        else {
                            continue;
                        };
                        let Some(&id) = ids.last() else {
                            continue;
                        };
                        let size = BASE_CELL as f32;
                        let world = glam::Mat4::from_translation(Vec3::new(
                            cell.x as f32 * size,
                            0.0,
                            cell.y as f32 * size,
                        ));
                        batches.push(DrawBatch {
                            mesh: &chunk.mesh,
                            material: &materials[chunk.band],
                            world,
                            sprite: None,
                            cell: Some(id),
                            bones: None,
                            terrain: false,
                        });
                    }
                    for c in self.hlod.shown() {
                        let ctr = self.hlod.config().cluster_center(c);
                        let h = height_at(ctr.x as f64, ctr.y as f64);
                        let world = Mat4::from_scale_rotation_translation(
                            Vec3::new(self.outer as f32, 1.0, self.outer as f32),
                            glam::Quat::IDENTITY,
                            Vec3::new(ctr.x, h as f32 + 0.6, ctr.y),
                        );
                        batches.push(DrawBatch {
                            mesh: &hlod_quads,
                            material: hlod_material,
                            world,
                            sprite: None,
                            cell: None,
                            bones: None,
                            terrain: false,
                        });
                    }
                    // UI-Frame: Eingabe-Kanten → Draw-Liste; Szene mit
                    // Overlay rendern, Kanten für nächsten Frame leeren.
                    let drueck_kante = self.ui_pressed;
                    let loslass_kante = self.ui_released;
                    let tastatur_hier = self.ui.state.has_kbd_focus();
                    let space_kante = std::mem::replace(&mut self.ui_space, false);
                    let ui_input = UiInput {
                        pointer: self.ui_pointer,
                        pressed: std::mem::replace(&mut self.ui_pressed, false),
                        released: std::mem::replace(&mut self.ui_released, false),
                        right: std::mem::replace(&mut self.ui_rechts, false),
                        scroll: std::mem::replace(&mut self.ui_wheel, 0.0),
                        chars: std::mem::take(&mut self.ui_chars),
                        backspace: std::mem::replace(&mut self.ui_backspace, false),
                        enter: std::mem::replace(&mut self.ui_enter, false),
                        // Tab reicht immer durch (ringert den Fokus). Space nur,
                        // wenn die Tastatur einer UI-Tuer gehoert — sonst fliegt
                        // der Nutzer weiter, statt Knopfe zu zinden.
                        tab: std::mem::replace(&mut self.ui_tab, false),
                        space: tastatur_hier && space_kante,
                        shift: self.held(Key::ShiftLeft) || self.held(Key::ShiftRight),
                        ctrl: self.held(Key::ControlLeft) || self.held(Key::ControlRight),
                    };
                    // VFX-Vorschau-Loop (M8 Box C): ein fester Takt pro
                    // Frame; ohne laufende Plätze schlägt die Welt leer
                    // um — kein Zustand außerhalb des VfxDoc.
                    let _ = self.ui.ctx.call(
                        "vfx.step",
                        serde_json::json!({ "dt": re_editor::VORSCHAU_DT }),
                    );
                    // Animations-Takt (M8 Editor-Häutung): schiebt die
                    // Zeit nur bei Wiedergabe — im Idle bleibt alles stehen.
                    let _ = self
                        .ui
                        .ctx
                        .call("anim.tick", serde_json::json!({ "dt": TICK_DT }));
                    // Cutscene-Spieler (M15-3): die Folge auf eigener Uhr
                    // vorruecken — laeuft keine, ist der Takt ein
                    // sauberer Nichtstuer.
                    let _ = self
                        .ui
                        .ctx
                        .call("cutscene.tick", serde_json::json!({ "dt": TICK_DT }));
                    // Kasten "Ton": Audio-Uhr pro Frame vorlaufen lassen —
                    // Synthese-Stimmen, Strom-Stimmen und (bei offenem
                    // Geraet) der Lautsprecher haengen an derselben Uhr.
                    // Ohne laufende Stimmen ein sauberer Nichtstuer.
                    let _ = self
                        .ui
                        .ctx
                        .call("audio.tick", serde_json::json!({ "sekunden": TICK_DT }));
                    // RTS-Schau (rts.schau): jeder Rahmen spinnt den Vorhang
                    // weiter — in festem 1/60-Takt, Bildrate egal. Laeuft
                    // kein Stueck, ist dieser Ruf ein kurzer Blick und nichts.
                    let _ = self
                        .ui
                        .ctx
                        .call("rts.schau", serde_json::json!({ "rahmen": TICK_DT }));
                    let panels_start = std::time::Instant::now();
                    let mut dl = self.ui.frame(self.size, &ui_input);
                    let panels_ms = panels_start.elapsed().as_secs_f32() * 1000.0;
                    // Box Z: Anspruchs-Pforte — den Druck-Frame beschlagnahmt
                    // ein Widget (nach dem UI-Durchgang gelesen, dann steht
                    // `active`). Ohne Beschlagnahme hoert der Klick der Szene.
                    if drueck_kante {
                        self.druck_beschlagnahmt = self.ui.claimed();
                    }
                    if loslass_kante {
                        let (feld, tab_h) = self.ui.viewport_feld();
                        let beschlag = self.druck_beschlagnahmt;
                        let start = self.drueck_punkt.take();
                        let bewegt = self.drueck_bewegt;
                        self.druck_beschlagnahmt = false;
                        match self.gizmo_zug.take() {
                            Some((achse_idx, von, nach)) => {
                                let dx = nach[0] - von[0];
                                let dy = nach[1] - von[1];
                                let gezogen = (dx * dx + dy * dy).sqrt() > 3.0;
                                if !beschlag && gezogen && feld.w > 0.0 && feld.h > 0.0 {
                                    let (name, _, _) = GIZMO_ACHSEN[achse_idx];
                                    let cap = self.gizmo_modus.commit();
                                    match self.ui.ctx.call(
                                        cap,
                                        serde_json::json!({
                                            "achse": name,
                                            "von": [von[0], von[1]],
                                            "nach": [nach[0], nach[1]],
                                            "breite": feld.w,
                                            "hoehe": feld.h,
                                        }),
                                    ) {
                                        Ok(v) => self.ui.log(format!("{cap} → {v}")),
                                        Err(e) => self.ui.log(format!("{cap} FEHLER: {e}")),
                                    }
                                }
                            }
                            None => {
                                // Box Z: Durchklick-Picking — ein Klick ohne
                                // Widget und ohne Zug, im Feld unterhalb der
                                // Tab-Leiste, zielt einen Pixelstrahl in die
                                // Szene (dieselbe Tuer wie fuer die Agentin).
                                // RTS-Scheibe: Klick und Zug-Kasten hoeren
                                // ihr — dieselbe Pforte wie fuer die Agentin.
                                if !beschlag
                                    && self.rts_faden
                                    && feld.w > 0.0
                                    && feld.h > 0.0
                                    && start.is_some_and(|(x, y)| {
                                        x >= feld.x as f64
                                            && x < (feld.x + feld.w) as f64
                                            && y >= feld.y as f64 + tab_h as f64
                                            && y < (feld.y + feld.h) as f64
                                    })
                                {
                                    if let Some(zeiger) = self.ui_pointer {
                                        let start = start.unwrap_or((0.0, 0.0));
                                        let befehl = self.rts_befehl;
                                        rts_klick(
                                            &mut self.ui,
                                            &self.camera,
                                            zeiger,
                                            start,
                                            bewegt,
                                            befehl,
                                        );
                                    }
                                    self.rts_faden = false;
                                    self.rts_befehl = false;
                                } else if !beschlag
                                    && !bewegt
                                    && feld.w > 0.0
                                    && feld.h > 0.0
                                    && start.is_some_and(|(x, y)| {
                                        x >= feld.x as f64
                                            && x < (feld.x + feld.w) as f64
                                            && y >= feld.y as f64 + tab_h as f64
                                            && y < (feld.y + feld.h) as f64
                                    })
                                {
                                    let (x, y) = start.unwrap_or((0.0, 0.0));
                                    if let Some(richtung) = re_editor::scene_view::pixel_strahl(
                                        &self.camera,
                                        feld.w,
                                        feld.h,
                                        x as f32 - feld.x,
                                        y as f32 - feld.y,
                                    ) {
                                        let o = self.camera.position.to_array();
                                        match self.ui.ctx.call(
                                            "level.pick",
                                            serde_json::json!({
                                                "ursprung": o,
                                                "richtung": richtung,
                                            }),
                                        ) {
                                            Ok(v) => {
                                                let meldung = if v["treffer"].is_null() {
                                                    "level.pick → daneben".to_string()
                                                } else {
                                                    format!("level.pick → {}", v["treffer"])
                                                };
                                                self.ui.log(meldung);
                                            }
                                            Err(e) => {
                                                self.ui.log(format!("level.pick FEHLER: {e}"))
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // Box Z/AA: Gizmo-Overlay (frei geschnitten ins Feld) —
                    // derselbe Anker, dieselbe Projektion wie beim
                    // Griff-Treffer und bei der Commit-Tuer; die Gestalt
                    // folgt dem Modus: Arme, Ringe oder Arme mit Spitzen.
                    if let Some(mittelpunkt) = self.gizmo_anker() {
                        let (feld, _) = self.ui.viewport_feld();
                        if feld.w > 0.0 && feld.h > 0.0 {
                            let laenge = gizmo_laenge(&self.camera, mittelpunkt);
                            let (mitte, striche) = gizmo_striche(&self.camera, feld, mittelpunkt);
                            if let Some(m) = mitte {
                                let aktiv = self.gizmo_zug.map(|(i, _, _)| i);
                                let hover = self.ui_pointer.and_then(|pt| {
                                    let (abstand, i) = match self.gizmo_modus {
                                        GizmoModus::Drehen => (0..3)
                                            .flat_map(|i| {
                                                ring_segmente(
                                                    &self.camera,
                                                    feld,
                                                    mittelpunkt,
                                                    laenge,
                                                    i,
                                                )
                                                .into_iter()
                                                .map(move |(a, b)| (a, b, i))
                                            })
                                            .map(|(a, b, i)| (strecken_abstand(pt, a, b), i))
                                            .min_by(|a, b| a.0.total_cmp(&b.0))?,
                                        GizmoModus::Schieben | GizmoModus::Skalieren => striche
                                            .iter()
                                            .map(|(ende, i)| (strecken_abstand(pt, m, *ende), *i))
                                            .min_by(|a, b| a.0.total_cmp(&b.0))?,
                                    };
                                    let schwelle = if self.gizmo_modus == GizmoModus::Drehen {
                                        8.0
                                    } else {
                                        10.0
                                    };
                                    if abstand <= schwelle {
                                        Some(i)
                                    } else {
                                        None
                                    }
                                });
                                dl.push_clip(feld);
                                let dick = |i: usize| -> f32 {
                                    if aktiv == Some(i) {
                                        5.0
                                    } else if hover == Some(i) {
                                        4.0
                                    } else {
                                        2.5
                                    }
                                };
                                match self.gizmo_modus {
                                    GizmoModus::Schieben => {
                                        for (ende, i) in &striche {
                                            dl.line(
                                                m[0],
                                                m[1],
                                                ende[0],
                                                ende[1],
                                                dick(*i),
                                                GIZMO_ACHSEN[*i].2,
                                            );
                                        }
                                    }
                                    GizmoModus::Skalieren => {
                                        for (ende, i) in &striche {
                                            dl.line(
                                                m[0],
                                                m[1],
                                                ende[0],
                                                ende[1],
                                                dick(*i),
                                                GIZMO_ACHSEN[*i].2,
                                            );
                                            dl.rect(
                                                Rect::new(ende[0] - 4.0, ende[1] - 4.0, 8.0, 8.0),
                                                GIZMO_ACHSEN[*i].2,
                                            );
                                        }
                                    }
                                    GizmoModus::Drehen => {
                                        for (i, (_, _, farbe)) in GIZMO_ACHSEN.iter().enumerate() {
                                            for (a, b) in ring_segmente(
                                                &self.camera,
                                                feld,
                                                mittelpunkt,
                                                laenge,
                                                i,
                                            ) {
                                                dl.line(a[0], a[1], b[0], b[1], dick(i), *farbe);
                                            }
                                        }
                                    }
                                }
                                // Zug-Vorschau: weisser Griff, rein rechnerisch
                                // aus demselben Kern — die Welt bewegt sich
                                // erst beim Loslass-Commit.
                                if let Some((achse_idx, von, nach)) = &self.gizmo_zug {
                                    let o = self.camera.position.to_array();
                                    let blick =
                                        self.camera.forward().normalize_or_zero().to_array();
                                    let achse_welt = GIZMO_ACHSEN[*achse_idx].1;
                                    let strahl = |px: [f32; 2]| {
                                        re_editor::scene_view::pixel_strahl(
                                            &self.camera,
                                            feld.w,
                                            feld.h,
                                            px[0],
                                            px[1],
                                        )
                                    };
                                    let vorschub = |px: [f32; 2]| {
                                        strahl(px).and_then(|r| {
                                            re_editor::scene_view::achsen_vorschub(
                                                o,
                                                r,
                                                mittelpunkt,
                                                achse_welt,
                                                blick,
                                            )
                                        })
                                    };
                                    let mut zeiger = |welt: [f32; 3]| {
                                        re_editor::scene_view::pixel_aus_welt(
                                            &self.camera,
                                            feld.w,
                                            feld.h,
                                            welt,
                                        )
                                        .map(|q| {
                                            dl.line(
                                                m[0],
                                                m[1],
                                                q[0],
                                                q[1],
                                                1.0,
                                                [1.0, 1.0, 1.0, 0.5],
                                            );
                                            dl.rect(
                                                Rect::new(q[0] - 3.0, q[1] - 3.0, 6.0, 6.0),
                                                [1.0, 1.0, 1.0, 0.9],
                                            );
                                        })
                                    };
                                    match self.gizmo_modus {
                                        GizmoModus::Schieben => {
                                            if let (Some(d_von), Some(d_nach)) =
                                                (vorschub(*von), vorschub(*nach))
                                            {
                                                let s = d_nach - d_von;
                                                zeiger([
                                                    mittelpunkt[0] + achse_welt[0] * s,
                                                    mittelpunkt[1] + achse_welt[1] * s,
                                                    mittelpunkt[2] + achse_welt[2] * s,
                                                ]);
                                            }
                                        }
                                        GizmoModus::Skalieren => {
                                            if let (Some(d_von), Some(d_nach)) =
                                                (vorschub(*von), vorschub(*nach))
                                            {
                                                if d_von.abs() >= 1e-4 {
                                                    let f = (d_nach / d_von).clamp(0.01, 100.0);
                                                    zeiger([
                                                        mittelpunkt[0] + achse_welt[0] * d_von * f,
                                                        mittelpunkt[1] + achse_welt[1] * d_von * f,
                                                        mittelpunkt[2] + achse_welt[2] * d_von * f,
                                                    ]);
                                                }
                                            }
                                        }
                                        GizmoModus::Drehen => {
                                            if let (Some(r_von), Some(r_nach)) =
                                                (strahl(*von), strahl(*nach))
                                            {
                                                if let Some(w) =
                                                    re_editor::scene_view::winkel_um_achse(
                                                        o,
                                                        r_von,
                                                        r_nach,
                                                        mittelpunkt,
                                                        achse_welt,
                                                    )
                                                {
                                                    let (u, v) = RING_BASIS[*achse_idx];
                                                    let (sin_w, cos_w) = w.sin_cos();
                                                    zeiger([
                                                        mittelpunkt[0]
                                                            + (u[0] * cos_w + v[0] * sin_w)
                                                                * laenge,
                                                        mittelpunkt[1]
                                                            + (u[1] * cos_w + v[1] * sin_w)
                                                                * laenge,
                                                        mittelpunkt[2]
                                                            + (u[2] * cos_w + v[2] * sin_w)
                                                                * laenge,
                                                    ]);
                                                }
                                            }
                                        }
                                    }
                                }
                                dl.rect(
                                    Rect::new(m[0] - 2.0, m[1] - 2.0, 4.0, 4.0),
                                    [1.0, 1.0, 1.0, 0.9],
                                );
                                dl.pop_clip();
                            }
                        }
                    }
                    // RTS-Scheibe: das Gummiband — solange der Zug laeuft,
                    // sitzt der Kasten ueber dem Feld (cyan waehlen, rot
                    // befehlen). Reine Overlay-Zeile: ohne Zug, ohne
                    // Scheibe und in jedem Bild-Pin bleibt die Liste
                    // unangetastet.
                    if self.rts_faden && self.drueck_bewegt {
                        let (feld, tab_h) = self.ui.viewport_feld();
                        if let (Some(zeiger), Some(start)) = (self.ui_pointer, self.drueck_punkt) {
                            if let Some(kasten) =
                                zug_band((feld.w, feld.h - tab_h.max(0.0)), start, zeiger)
                            {
                                let farbe = if self.rts_befehl {
                                    [0.95, 0.35, 0.30, 0.9]
                                } else {
                                    [0.35, 0.85, 1.0, 0.9]
                                };
                                dl.stroke(kasten, 1.5, farbe);
                                dl.rect(kasten, [0.35, 0.85, 1.0, 0.08]);
                            }
                        }
                    }
                    // Szenen-Viewport: Projekt-Inhalte reiten mit, die
                    // Häut-Tabelle kommt aus dem Animations-Dokument.
                    // Die Sperren werden erst nach dem Panel-Rahmen
                    // genommen — Panels-locken denselben Kontext.
                    let bone_table = self.ui.ctx.scene_bone_table();
                    let proj_doc = self.ui.ctx.project.lock().expect("Projekt-Sperre");
                    let scene_material = SCENE_MATERIAL;
                    if let Some(proj) = proj_doc.project.as_ref() {
                        batches.extend(re_editor::scene_view::scene_batches(
                            proj,
                            &scene_material,
                            Some(&bone_table),
                        ));
                    }
                    // Kiste 4c: Opt-in-Meer (Netz + Wasserlinie), vom
                    // Startflag gebaut — ohne Flag kein Batch, kein Bild.
                    if let Some((mesh, linie)) = self.meer.as_ref() {
                        batches.push(DrawBatch {
                            mesh,
                            material: meer_material,
                            world: Mat4::from_translation(Vec3::new(0.0, *linie as f32, 0.0)),
                            sprite: None,
                            cell: None,
                            bones: None,
                            terrain: false,
                        });
                    }
                    // Kiste 5a: Schaumdecke obenauf — eigenes weisses
                    // Netz, eigenes Material, gleiche Wasserlinie; ohne
                    // `--meer-schaum` bleibt der Batch-Strom unangetastet.
                    if let Some(mesh) = self.meer_schaum.as_ref() {
                        let linie = self.meer.as_ref().map(|(_, l)| *l).unwrap_or(0.0);
                        batches.push(DrawBatch {
                            mesh,
                            material: schaum_material,
                            world: Mat4::from_translation(Vec3::new(0.0, linie as f32, 0.0)),
                            sprite: None,
                            cell: None,
                            bones: None,
                            terrain: false,
                        });
                    }
                    // Box AB: das Relief reitet als eigener Batch-Strom —
                    // Farbblatt ueber die Sprite-Route (unlit, die reine
                    // Farbe der Farblayer), Streu-Buendel als Huegel
                    // Platten im undurchsichtigen Pass. Leeres Dokument:
                    // kein Batch, das Idle-Bild bleibt unbewegt.
                    let landscape_material = LANDSCHAFT_MATERIAL;
                    let streu_materialen: Vec<Material> = self
                        .terrain_anzeige
                        .as_ref()
                        .map(|(_, _, bundel)| {
                            bundel
                                .iter()
                                .map(|b| Material {
                                    base_color: b.farbe,
                                    ..LANDSCHAFT_MATERIAL
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if let Some((seiten, mesh, bundel)) = &self.terrain_anzeige {
                        // M16 Kiste 7: mit gebundenem Terrain-Programm
                        // laeuft der Grund durch die Splattierung —
                        // ohne (Regel aus, Satz fehlgeschlagen) bleibt
                        // das Farbblatt-Sprite der ehrliche Rueckweg.
                        let splattiert = self.terrain_text.is_some();
                        batches.push(DrawBatch {
                            mesh,
                            material: &landscape_material,
                            world: Mat4::IDENTITY,
                            sprite: if splattiert {
                                None
                            } else {
                                Some(re_render::Sprite {
                                    texture: LANDSCHAFT_TEX,
                                    rect: [0, 0, *seiten, *seiten],
                                })
                            },
                            cell: None,
                            bones: None,
                            terrain: splattiert,
                        });
                        for (b, mat) in bundel.iter().zip(&streu_materialen) {
                            batches.push(DrawBatch {
                                mesh: &b.mesh,
                                material: mat,
                                world: Mat4::IDENTITY,
                                sprite: None,
                                cell: None,
                                bones: None,
                                terrain: false,
                            });
                        }
                    }
                    // Gischt-Bildpfad (M14-Nacharbeit, letzter Rest): die
                    // Ansicht holt die Teilchen der Gischt-Sammlung ab. Eine
                    // leere Welt — jeder Idle-Rahmen ohne Gischt-Tür — setzt
                    // kein Batch, der Strom bleibt bitgenau stehen.
                    {
                        let buch = self.ui.ctx.gischt.lock().expect("Gischt-Sperre");
                        batches.extend(buch.tafeln_fuer(&camera));
                    }
                    let render_start = std::time::Instant::now();
                    let render_out = self.exec.backend.render_with_ui(
                        &camera,
                        &batches,
                        Some((&dl, &self.ui.atlas)),
                    );
                    let render_ms = render_start.elapsed().as_secs_f32() * 1000.0;
                    if let Err(e) = render_out {
                        eprintln!("render: {e}");
                        return AppResponse::Exit;
                    }
                    // Profiler-Türen (prof.*): Taktzeit als Frame, die zwei
                    // Abschnitte daneben. Fehler hier sind stumm — eine
                    // vergiftete Sperre darf den Editor nicht stoppen.
                    let frame_ms = tick_start.elapsed().as_secs_f64() * 1000.0;
                    let _ = self.ui.ctx.call(
                        "prof.frame",
                        serde_json::json!({ "ms": frame_ms.min(10_000.0) }),
                    );
                    // Absturz-Spur (absturz.*): jeder Rahmen als Krümel —
                    // der letzte Bericht nennt, was die letzten Sekunden
                    // liefen. Ebenfalls stumm.
                    let _ = self.ui.ctx.call(
                        "absturz.notiz",
                        serde_json::json!({
                            "notiz": format!("Rahmen {frame_ms:.1} ms")
                        }),
                    );
                    let _ = self.ui.ctx.call(
                        "prof.section",
                        serde_json::json!({
                            "name": "panels",
                            "ms": panels_ms.min(10_000.0),
                        }),
                    );
                    let _ = self.ui.ctx.call(
                        "prof.section",
                        serde_json::json!({
                            "name": "render",
                            "ms": render_ms.min(10_000.0),
                        }),
                    );
                    // Box AC: GPU-Pass-Dauern durch dieselbe
                    // Abschnittstür wie die CPU-Strecken — die Werte
                    // hängen etwa einen Frame nach.
                    if let Some((szene, overlay)) = self.exec.backend.gpu_pass_ms() {
                        let _ = self.ui.ctx.call(
                            "prof.section",
                            serde_json::json!({
                                "name": "gpu:szene",
                                "ms": szene.clamp(0.0, 10_000.0),
                            }),
                        );
                        // Treiber ohne Encoder-Stempel liefern keinen
                        // Overlay-Wert — dann bleibt der Abschnitt weg.
                        if let Some(overlay) = overlay {
                            let _ = self.ui.ctx.call(
                                "prof.section",
                                serde_json::json!({
                                    "name": "gpu:overlay",
                                    "ms": overlay.clamp(0.0, 10_000.0),
                                }),
                            );
                        }
                    }
                    // M19 Kiste 4: die Ketten-Pässe durch dieselbe
                    // Abschnittstür — läuft die Deferred-Kette, zeigt
                    // das Panel Millisekunden je Pass (`gpu:d-cull` …);
                    // die Vorwaertskette bleibt bei Box AC.
                    if let Some(bericht) = self.exec.backend.gpu_passbericht() {
                        for (name, ms) in bericht {
                            let _ = self.ui.ctx.call(
                                "prof.section",
                                serde_json::json!({
                                    "name": format!("gpu:{name}"),
                                    "ms": ms.clamp(0.0, 10_000.0),
                                }),
                            );
                        }
                    }
                    self.frames += 1;
                    if self.frames.is_multiple_of(120) {
                        eprintln!(
                            "editor: {} frames, {} resident, speed {:.0}",
                            self.frames,
                            self.handoff.stats().resident,
                            self.speed
                        );
                    }
                    AppResponse::Continue
                }
                PlatformEvent::Closing => AppResponse::Exit,
            }
        }
    }

    pub fn run_windowed(cells_dir: PathBuf, preset: &str, start: Start, ton: bool) -> Result<()> {
        let (seed_x0, seed_x1) = (start.seed_x.start, start.seed_x.end);
        // Welt backen.
        std::fs::remove_dir_all(&cells_dir).ok();
        std::fs::create_dir_all(&cells_dir).context("Zellen-Ordner")?;
        let clip = Clipmap::new(ClipmapConfig {
            base_cell: BASE_CELL,
            radius: 2,
            levels: 3,
        });
        let store = re_world::FileStore::new(&cells_dir);
        let blocks = seed_blocks(&store, &clip, seed_x0, seed_x1, -SEED_HALF_Z, SEED_HALF_Z);
        eprintln!(
            "Welt erzeugt: {blocks} Blöcke in {} — Flugstrecke {:.0} m",
            cells_dir.display(),
            (seed_x1 - seed_x0)
        );
        let mut app = EditorApp::new(cells_dir, preset, start)?;
        // Kasten "Ton": `--sound` oeffnet beim Boot das Ausgabegeraet —
        // ohne Feature `sound`, ohne Geraet oder bei Satzraten-Streit
        // bleibt alles stumm und wird auf stderr gemeldet (der Ton-
        // faller wirft niemals das Fenster hinaus).
        if ton {
            match app.ui.ctx.call("audio.geraet.an", serde_json::json!({})) {
                Ok(v) => eprintln!("sound: {v}"),
                Err(e) => eprintln!("sound: kein Ton — {e}"),
            }
        }
        let options = WindowOptions {
            title: "RE — Editor (scene view)".into(),
            width: 1280,
            height: 720,
        };
        run_app(&mut app, options).map_err(anyhow::Error::msg)
    }

    pub fn run_headless(
        cells_dir: PathBuf,
        frames: u32,
        out_path: PathBuf,
        start: Start,
    ) -> Result<()> {
        let Start {
            seed_x,
            kamera,
            gelaende,
            scene,
            scene_time,
            meer,
        } = start;
        let (seed_x0, seed_x1) = (seed_x.start, seed_x.end);
        std::fs::remove_dir_all(&cells_dir).ok();
        std::fs::create_dir_all(&cells_dir).context("Zellen-Ordner")?;
        let clip_cfg = ClipmapConfig {
            base_cell: BASE_CELL,
            radius: 2,
            levels: 3,
        };
        let mut clip = Clipmap::new(clip_cfg);
        let store = re_world::FileStore::new(&cells_dir);
        let blocks = seed_blocks(&store, &clip, seed_x0, seed_x1, -SEED_HALF_Z, SEED_HALF_Z);
        eprintln!(
            "Welt erzeugt: {blocks} Blöcke in {} — Flugstrecke {:.0} m",
            cells_dir.display(),
            (seed_x1 - seed_x0)
        );
        let codec: re_world::CellCodec<Chunk> = Arc::new(decode_chunk);
        let source = re_world::AsyncSource::new(re_world::FileStore::new(&cells_dir), codec, 4);
        let mut streamer = Streamer::new(
            source,
            StreamConfig {
                budget_bytes: 100_000,
                max_inflight: 64,
            },
        );
        let mut handoff = CellHandoff::<Chunk>::new(HandoffConfig {
            slots: 3,
            upload_limit_bytes: 4 * 1024 * 1024,
            retire_frames: 2,
        });
        let mut exec = ExecState::new(WgpuBackend::new());
        let seeded = move |key: CellKey| -> bool {
            let s = clip_cfg.cell_size(key.level);
            let gx0 = (seed_x0 / s).floor() as i64;
            let gx1 = (seed_x1 / s).floor() as i64;
            let gz0 = (-SEED_HALF_Z / s).floor() as i64;
            let gz1 = (SEED_HALF_Z / s).floor() as i64;
            key.x >= gx0 && key.x <= gx1 && key.y >= gz0 && key.y <= gz1
        };
        let outer = clip_cfg.cell_size(clip_cfg.levels - 1);
        let mut hlod = re_world::HlodSet::new(re_world::HlodConfig {
            cell_size: outer,
            take_over: clip_cfg.outer_radius(),
            fade_out: clip_cfg.outer_radius() * 8.0,
            hysteresis: 0.05,
        });
        let mut backend = WgpuBackend::new();
        backend.init().context("Backend-Init")?;
        let (w, h) = (960u32, 540u32);
        backend.resize(w, h);
        // M16 1c: Vorlagen-Beweisbilder sollen das Gelande zeigen. Die
        // Zellen-Hochladung braucht ein Geraet, das dasselbe Geraet wie
        // der Renderrueckruf zeigt (wie im Fensterpfad); ohne Rezept
        // bleibt alles beim bewiesenen Stand — Himmel und Meer wie seit
        // M14, kein einziger Byte anders.
        if gelaende {
            exec.backend.init().context("Gelaende-Backend-Init")?;
            exec.backend.resize(w, h);
        }

        // Szenen-Viewport (M8 Editor-Häutung): Kontext mit optionalem
        // Modell (`--scene`); ohne geladenes Projekt bleibt alles beim
        // reinen Terrain-Bild — der Idle-Beweis darf nicht wandern.
        let ctx = re_editor::EditorContext::new(Vec3::new(0.0, 80.0, 0.0));
        if let Some(pfad) = scene.as_deref() {
            load_scene(&ctx, pfad, scene_time)?;
        }

        let mut now = 0.0f64;
        let camera = match kamera {
            Some((ort, yaw, neigung)) => EditorCamera {
                position: ort,
                yaw,
                pitch: neigung,
                fov: None,
            },
            None => EditorCamera::new(Vec3::new(0.0, 80.0, 0.0)),
        };
        for _ in 0..frames {
            now += 1.0 / 60.0;
            let cam2 = Vec2::new(camera.position.x, camera.position.z);
            clip.set_center(cam2);
            let _ = hlod.update(cam2);
            streamer.set_now(now);
            streamer.sync_demand(
                clip.cells()
                    .iter()
                    .filter(|a| seeded(a.key))
                    .map(|a| (a.key, Priority(a.key.level, a.dist_base))),
            );
            let delta = streamer.drive();
            for (cell, chunk) in delta.loaded {
                handoff.enqueue(cell, chunk, BLOCK_BYTES as u64);
            }
            for cell in delta.evicted {
                handoff.evict(cell);
            }
            handoff.tick(&mut exec);
        }
        let materials = &MATERIALS;
        let hlod_quads = hlod_quad();
        let hlod_material = &HLOD_MATERIAL;
        let meer_material = &MEER_MATERIAL;
        let schaum_material = &SCHAUM_MATERIAL;
        // Kiste 4c: Opt-in-Meer — dasselbe gittergenaue Netz, das die
        // Tuer `meer.flaeche` meldet; ohne das Flag bleibt die
        // Batch-Liste und damit jedes Bild unangetastet.
        let meer_netz = match meer {
            Some((staerke, _, _)) => Some(meer_netz(staerke, now)?),
            None => None,
        };
        // Kiste 5a: die Schaumdecke als zweites Netz — nur mit dem
        // Zusatzflag; ohne es bleibt auch dieser Strom leer.
        let schaum_netz = match meer {
            Some((staerke, _, Some(schwelle))) => schaum_netz(staerke, now, schwelle)?,
            _ => None,
        };
        let cam = camera.camera(w, h);
        let mut batches: Vec<DrawBatch> = Vec::new();
        for cell in handoff.resident_cells() {
            let (Some(ids), Some(chunk)) = (exec.ids.get(&cell), exec.chunks.get(&cell)) else {
                continue;
            };
            let Some(&id) = ids.last() else {
                continue;
            };
            let size = BASE_CELL as f32;
            let world = glam::Mat4::from_translation(Vec3::new(
                cell.x as f32 * size,
                0.0,
                cell.y as f32 * size,
            ));
            batches.push(DrawBatch {
                mesh: &chunk.mesh,
                material: &materials[chunk.band],
                world,
                sprite: None,
                cell: Some(id),
                bones: None,
                terrain: false,
            });
        }
        for c in hlod.shown() {
            let ctr = hlod.config().cluster_center(c);
            let hh = height_at(ctr.x as f64, ctr.y as f64);
            let world = Mat4::from_scale_rotation_translation(
                Vec3::new(outer as f32, 1.0, outer as f32),
                glam::Quat::IDENTITY,
                Vec3::new(ctr.x, hh as f32 + 0.6, ctr.y),
            );
            batches.push(DrawBatch {
                mesh: &hlod_quads,
                material: hlod_material,
                world,
                sprite: None,
                cell: None,
                bones: None,
                terrain: false,
            });
        }
        // Szenen-Viewport: Projekt-Inhalte häuten mit (leer ohne --scene).
        let bone_table = ctx.scene_bone_table();
        let proj_doc = ctx.project.lock().expect("Projekt-Sperre");
        let scene_material = SCENE_MATERIAL;
        if let Some(proj) = proj_doc.project.as_ref() {
            batches.extend(re_editor::scene_view::scene_batches(
                proj,
                &scene_material,
                Some(&bone_table),
            ));
        }
        // Das Meer zuunterst in der Reihenfolge nicht — es liegt auf
        // dem Relief auf, weil die Masche die Hoehen des Backfeldes traegt.
        if let (Some(mesh), Some((_, linie, _))) = (meer_netz.as_ref(), meer) {
            batches.push(DrawBatch {
                mesh,
                material: meer_material,
                world: Mat4::from_translation(Vec3::new(0.0, linie as f32, 0.0)),
                sprite: None,
                cell: None,
                bones: None,
                terrain: false,
            });
        }
        // Kiste 5a: Schaum obenauf, gleiche Linie — eigenes Netz,
        // eigenes Material; ohne Flag war der Strom nie gebaut worden.
        if let Some(mesh) = schaum_netz.as_ref() {
            let linie = meer.map(|(_, l, _)| l).unwrap_or(0.0);
            batches.push(DrawBatch {
                mesh,
                material: schaum_material,
                world: Mat4::from_translation(Vec3::new(0.0, linie as f32, 0.0)),
                sprite: None,
                cell: None,
                bones: None,
                terrain: false,
            });
        }
        // Gischt-Bildpfad (M14-Nacharbeit, letzter Rest): die Ansicht holt
        // die Teilchen der Gischt-Sammlung ab — kamera-zugewandte Tafeln je
        // lebendes Teilchen. Eine leere Welt (jeder Goldstempel ruft keine
        // Gischt-Tür) liefert kein Batch, der Strom bleibt bitgenau stehen.
        {
            let buch = ctx.gischt.lock().expect("Gischt-Sperre");
            batches.extend(buch.tafeln_fuer(&cam));
        }
        let zeiger = if gelaende {
            &mut exec.backend
        } else {
            &mut backend
        };
        zeiger.render(&cam, &batches).context("render")?;
        let (rw, rh, rgba) = zeiger.readback_rgba().context("readback")?;
        if let Some(p) = out_path.parent() {
            std::fs::create_dir_all(p).ok();
        }
        let img = RgbaImage::from_raw(rw, rh, rgba).context("puffer")?;
        img.save(&out_path)
            .with_context(|| format!("PNG: {}", out_path.display()))?;
        eprintln!("letzter Frame -> {}", out_path.display());
        Ok(())
    }
}

// ── main ──────────────────────────────────────────────────────────────
/// Operators-Weg für dynamische Plugins (ADR-0007 Stufe 2): ohne das
/// Feature `dynamic` gibt es keinen Lader — dann ist `--plugin` ein
/// Fehler, kein stiller Nichtfall.
#[cfg(feature = "dynamic")]
fn lade_stufe2(ctx: &re_editor::EditorContext, pfade: &[PathBuf]) -> Result<()> {
    for p in pfade {
        // # Sicherheit: bewusste Operator-Entscheidung (Startzeile);
        // die Stufen-Wache und der Handshake stecken im Lader.
        unsafe { re_editor::dynplugin::lade_operator(p, ctx) }.map_err(anyhow::Error::msg)?;
    }
    Ok(())
}

#[cfg(not(feature = "dynamic"))]
fn lade_stufe2(_ctx: &re_editor::EditorContext, pfade: &[PathBuf]) -> Result<()> {
    if pfade.is_empty() {
        return Ok(());
    }
    anyhow::bail!("--plugin braucht das Feature `dynamic`: cargo build --features dynamic")
}

/// Operators-Weg für die Wasm-Sandkiste (ADR-0007 Stufe 3): ohne das
/// Feature `wasm` gibt es keinen Kafig — dann ist `--wasm-plugin` ein
/// Fehler, kein stiller Nichtfall (dieselbe Regel wie `--plugin`).
#[cfg(feature = "wasm")]
fn lade_stufe3(ctx: &re_editor::EditorContext, pfade: &[PathBuf]) -> Result<()> {
    for p in pfade {
        // # Sicherheit: bewusste Operator-Entscheidung (Startzeile) —
        // absoluter Pfad erlaubt, wer den Editor startet, bestimmt.
        // Die Sandkasten-Grenzen (kein FS/Netz, Kappen, Treibstoff)
        // stecken im Kafig selbst, nicht hier.
        re_editor::wasmplug::lade_operator(&p.display().to_string(), &ctx.wasm_zelle)
            .map_err(anyhow::Error::msg)?;
    }
    Ok(())
}

#[cfg(not(feature = "wasm"))]
fn lade_stufe3(_ctx: &re_editor::EditorContext, pfade: &[PathBuf]) -> Result<()> {
    if pfade.is_empty() {
        return Ok(());
    }
    anyhow::bail!("--wasm-plugin braucht das Feature `wasm`: cargo build --features wasm")
}

fn main() -> Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    // `--preset <name>` (default | ue5 | vfx) ist überall erlaubt — es wird
    // vor der Positionslesung herausgenommen. Ebenso `--scene <datei>` und
    // `--scene-time <t>` (M8 Editor-Häutung): Modell ins Projekt laden und
    // die Haut bei dieser Zeit abtippen — Beweiskanal für den Viewport.
    let mut argv = argv;
    let mut preset = "default".to_string();
    if let Some(i) = argv.iter().position(|a| a == "--preset") {
        let name = argv
            .get(i + 1)
            .cloned()
            .context("--preset braucht einen Namen (default | ue5 | vfx | anim)")?;
        argv.drain(i..i + 2);
        preset = name;
    }
    let mut scene: Option<PathBuf> = None;
    if let Some(i) = argv.iter().position(|a| a == "--scene") {
        let name = argv
            .get(i + 1)
            .cloned()
            .context("--scene braucht eine Datei")?;
        argv.drain(i..i + 2);
        scene = Some(PathBuf::from(name));
    }
    let mut scene_time = 0.0f32;
    if let Some(i) = argv.iter().position(|a| a == "--scene-time") {
        scene_time = argv
            .get(i + 1)
            .and_then(|s| s.parse().ok())
            .context("--scene-time braucht eine Zahl")?;
        argv.drain(i..i + 2);
    }
    // `--plugin <pfad>` (M11 Stufe 2, ADR-0007, Feature `dynamic`,
    // wiederholbar): Operators Weg, den Lader vor dem Audit zu füttern
    // — der Beweiskanal, dass dynamisch Angemeldetes durch dieselbe
    // Audit-Tür sichtbar wird. Beim normalen Boot ist die Tür
    // `plugin.load` der Weg für Mensch und Agentin.
    let mut plugin_pfade: Vec<PathBuf> = Vec::new();
    while let Some(i) = argv.iter().position(|a| a == "--plugin") {
        let name = argv
            .get(i + 1)
            .cloned()
            .context("--plugin braucht einen Pfad")?;
        argv.drain(i..i + 2);
        plugin_pfade.push(PathBuf::from(name));
    }
    // `--wasm-plugin <pfad>` (M11 Kasten "Wasm", ADR-0007 Stufe 3, Feature
    // `wasm`, wiederholbar): derselbe Beweiskanal wie `--plugin`, nur für
    // sandkastierte Fremd-Module (.wasm/.wat) — vor dem Audit in den
    // Kafig gelegt, damit die Audit-Tür sie als Anrufer sieht.
    let mut wasm_pfade: Vec<PathBuf> = Vec::new();
    while let Some(i) = argv.iter().position(|a| a == "--wasm-plugin") {
        let name = argv
            .get(i + 1)
            .cloned()
            .context("--wasm-plugin braucht einen Pfad")?;
        argv.drain(i..i + 2);
        wasm_pfade.push(PathBuf::from(name));
    }
    // `--sound` (M11 Kasten "Ton"): Fenster-/Live-Modus offnet beim Boot
    // das Ausgabegeraet (dafir muss der Editor mit Feature `sound` gebaut
    // sein). Frueh aus dem argv gedraht, damit die Beweispfade
    // (--ui-png, --headless) in ihren Positionen unverrueckt bleiben.
    let mut ton = false;
    if let Some(i) = argv.iter().position(|a| a == "--sound") {
        argv.remove(i);
        ton = true;
    }
    // `--meer [staerke]` (M14 Kasten 4c): das scrollende Spektralblatt
    // opt-in ins gestreamte Kopf-Bild legen — ohne den Schalter bleibt
    // jedes Bild bitgleich (Headless-Baseline 532b77796883b766...);
    // der See-Beweis wird als eigenes Bild gefuehrt, nicht als neuer
    // Default-Stempel. Vorgabe-Staerke 1.0; Hueter meldet die
    // Bibliothek ehrlich weiter.
    let mut meer: Option<f64> = None;
    if let Some(i) = argv.iter().position(|a| a == "--meer") {
        let folgt_zahl = argv
            .get(i + 1)
            .map(|s| s.parse::<f64>().is_ok())
            .unwrap_or(false);
        let staerke = if folgt_zahl {
            let v = argv[i + 1].parse::<f64>().unwrap_or(1.0);
            argv.splice(i..i + 2, []);
            v
        } else {
            argv.remove(i);
            1.0
        };
        meer = Some(staerke);
    }
    // `--meer-hoehe <m>`: Wasserlinie des Opt-in-Meeres (Vorgabe 0 =
    // Weltmeerhoehe). Das Demo-Relief hebt sich bis ~82 m — ein See
    // auf Talsohle braucht eine sichtbare Linie; ehrlich dokumentiert.
    let mut meer_hoehe = 0.0f64;
    if let Some(i) = argv.iter().position(|a| a == "--meer-hoehe") {
        if meer.is_none() {
            anyhow::bail!("--meer-hoehe wirkt nur zusammen mit --meer");
        }
        let v = argv
            .get(i + 1)
            .and_then(|s| s.parse::<f64>().ok())
            .ok_or_else(|| anyhow::anyhow!("--meer-hoehe braucht eine Zahl (Meter)"))?;
        argv.splice(i..i + 2, []);
        meer_hoehe = v;
    }
    // `--meer-schaum [schwelle]` (M14 Kasten 5a): die Weißen Hauben
    // zuschalten — wie `--meer-hoehe` wirkt es nur mit `--meer` und
    // bleibt opt-in (ohne Flag bleibt jedes Bild bitgleich). Es backt
    // das Schaumnetz der Tuer `meer.schaumnetz` als eigenen weissen
    // Netz-Strom: Jacobian-Schwelle des Feldes (Vorgabe 0.3), Netz-
    // schwelle 0.5, Scheitel 2 cm ueber der See.
    let mut meer_schaum: Option<f64> = None;
    if let Some(i) = argv.iter().position(|a| a == "--meer-schaum") {
        if meer.is_none() {
            anyhow::bail!("--meer-schaum wirkt nur zusammen mit --meer");
        }
        let folgt_zahl = argv
            .get(i + 1)
            .map(|s| s.parse::<f64>().is_ok())
            .unwrap_or(false);
        let schwelle = if folgt_zahl {
            let v = argv[i + 1].parse::<f64>().unwrap_or(0.3);
            argv.splice(i..i + 2, []);
            v
        } else {
            argv.remove(i);
            0.3
        };
        meer_schaum = Some(schwelle);
    }
    let mut meer = meer.map(|staerke| (staerke, meer_hoehe, meer_schaum));
    // M16 1c: Vorlagen-Rezept. Zeigt das `--scene`-Blatt ein Rezept von
    // `vorlage.bauen`, folgen Weltmaß, Gleichklang und Meer dem Auftrag
    // des Ziels — von Hand gesetzte Schalter (Operateur) gewinnen.
    // Ohne Rezept bleibt jede Zeile beim bewiesenen Stand.
    let mut strecke = SEED_AHEAD;
    let mut kamera: Option<(Vec3, f32, f32)> = None;
    if let Some(pfad) = scene.as_deref() {
        if pfad.extension().and_then(|e| e.to_str()) == Some("wbproj") {
            if let Ok(p) = re_core::project::Project::load(pfad) {
                if let Some(r) = p.rezept() {
                    strecke = r.halbe_strecke.max(BASE_CELL);
                    relief::setze_weltgleich(r.samen);
                    eprintln!(
                        "Vorlagen-Rezept: same {} · halbe Strecke {:.0} m · Meer {}",
                        r.samen,
                        strecke,
                        r.meer_hoehe
                            .map(|h| format!("{h:.0} m"))
                            .unwrap_or_else(|| "nein".into())
                    );
                    if meer.is_none() {
                        if let Some(h) = r.meer_hoehe {
                            // Staerke 8 = bewiesene Kette; Same und Budget
                            // kommen aus dem Rezept, nicht aus dem Feld.
                            meer = Some((8.0, h, None));
                        }
                    }
                    // Blick vom Westrand die Welt hinauf: was das Ziel
                    // an Welt zeigt, liegt dann im Bild — kleine Ziele
                    // zeigen ihre Kante, große ihre Strecke.
                    kamera = Some((
                        Vec3::new(-(strecke - BASE_CELL) as f32, 140.0, 0.0),
                        std::f32::consts::FRAC_PI_2,
                        -0.18,
                    ));
                }
            }
        }
    }
    // `--vorlage <ziel> <out.wbproj> [samen]` (M16 1c): die Schablone
    // als Datei — dieselben Tueren wie fuer die Agentin (project.new,
    // vorlage.bauen, project.save), nur ohne jedes Fenster. Die Datei
    // entsteht relativ zum Workspace (Vorgabe: aktuelles Verzeichnis).
    if argv.first().map(|s| s.as_str()) == Some("--vorlage") {
        let ziel = argv.get(1).cloned().context(
            "--vorlage braucht ein Ziel (desktop | web | steamdeck | switch-1 | switch-2 | ps4 | ps5 | xbox-one | xbox-series)",
        )?;
        let aus = argv
            .get(2)
            .cloned()
            .context("--vorlage braucht eine Ausgabedatei (.wbproj)")?;
        let samen: i64 = argv
            .get(3)
            .filter(|s| !s.starts_with("--"))
            .map(|s| {
                s.parse::<i64>()
                    .with_context(|| "samen braucht eine ganze Zahl")
            })
            .transpose()?
            .unwrap_or(0);
        let kur = argv
            .iter()
            .position(|s| s == "--kur")
            .and_then(|i| argv.get(i + 1))
            .cloned();
        let ctx = EditorContext::new(Vec3::ZERO);
        // Der Gleichklang des Feldes muss beim Kur-Bau schon sitzen: die
        // Boden-Hoehen, die wir ins Blatt backen, muss das Boot spaeter
        // mit demselben Samen wieder vorfinden.
        relief::setze_weltgleich(samen);
        let neu = ctx
            .call(
                "project.new",
                serde_json::json!({ "name": format!("Vorlage {ziel}"), "ziel": ziel }),
            )
            .map_err(|e| anyhow::anyhow!("project.new: {e}"))?;
        let bau = ctx
            .call("vorlage.bauen", serde_json::json!({ "samen": samen }))
            .map_err(|e| anyhow::anyhow!("vorlage.bauen: {e}"))?;
        let kurbericht = match &kur {
            Some(p) => Some(
                ctx.call("vorlage.kur", serde_json::json!({ "pfad": p }))
                    .map_err(|e| anyhow::anyhow!("vorlage.kur: {e}"))?,
            ),
            None => None,
        };
        let weg = ctx
            .call("project.save", serde_json::json!({ "path": aus }))
            .map_err(|e| anyhow::anyhow!("project.save: {e}"))?;
        println!(
            "{}",
            serde_json::to_string_pretty(
                &serde_json::json!({ "neu": neu, "bau": bau, "kur": kurbericht, "save": weg })
            )
            .context("vorlage-JSON")?
        );
        return Ok(());
    }
    // `--registry-audit` (M11 Box K, ADR-0007): Boot den Kompositions-
    // wurzel, frage das Audit der doppelten Adressierbarkeit ab und
    // melde Probleme als Exit-Fehler — der CI-Kanal für das Naht-Tor.
    if argv.first().map(|s| s.as_str()) == Some("--registry-audit") {
        let ctx = EditorContext::new(Vec3::ZERO);
        lade_stufe2(&ctx, &plugin_pfade)?;
        lade_stufe3(&ctx, &wasm_pfade)?;
        let report = ctx
            .call("editor.registry.audit", serde_json::json!({}))
            .map_err(|e| anyhow::anyhow!("audit-Werkzeug: {e}"))?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).context("audit-JSON")?
        );
        if report["ok"] != serde_json::json!(true) {
            anyhow::bail!("registry-audit rot — Panel-Türen oder Preset-Bindungen fehlen");
        }
        return Ok(());
    }
    if !plugin_pfade.is_empty() {
        anyhow::bail!(
            "--plugin läuft (noch) nur mit --registry-audit; \
             beim normalen Boot ist die Tür plugin.load der Weg"
        );
    }
    if !wasm_pfade.is_empty() {
        anyhow::bail!(
            "--wasm-plugin läuft (noch) nur mit --registry-audit; \
             beim normalen Boot ist die Tür plugin.wasm.load der Weg"
        );
    }
    if argv.first().map(|s| s.as_str()) == Some("--ui-png") {
        let out = PathBuf::from(
            argv.get(1)
                .cloned()
                .unwrap_or_else(|| "editor_ui.png".into()),
        );
        let w: u32 = argv.get(2).and_then(|s| s.parse().ok()).unwrap_or(1280);
        let h: u32 = argv.get(3).and_then(|s| s.parse().ok()).unwrap_or(720);
        if meer.is_some() {
            eprintln!(
                "Warnung: --meer wirkt nur im Fenster- und --headless-Modus; \
                 der ui-png-Rahmen bleibt das bewaehrte Bild."
            );
        }
        return run_ui_png(out, w, h, &preset, scene, scene_time);
    }
    if argv.first().map(|s| s.as_str()) == Some("--headless") {
        let frames: u32 = argv.get(1).and_then(|s| s.parse().ok()).unwrap_or(60);
        let out = PathBuf::from(argv.get(2).cloned().unwrap_or_else(|| "editor.png".into()));
        let cells = PathBuf::from(
            argv.get(3)
                .cloned()
                .unwrap_or_else(|| "editor_cells".into()),
        );
        #[cfg(feature = "window")]
        {
            let gelaende = kamera.is_some();
            return live::run_headless(
                cells,
                frames,
                out,
                live::Start {
                    seed_x: -strecke..strecke,
                    kamera,
                    gelaende,
                    scene,
                    scene_time,
                    meer,
                },
            );
        }
        #[cfg(not(feature = "window"))]
        {
            let _ = (cells, frames, out, meer);
            anyhow::bail!("window feature deaktiviert");
        }
    }
    let cells = PathBuf::from(
        argv.first()
            .cloned()
            .unwrap_or_else(|| "editor_cells".into()),
    );
    #[cfg(feature = "window")]
    {
        live::run_windowed(
            cells,
            &preset,
            live::Start {
                seed_x: -strecke..strecke,
                kamera,
                gelaende: false,
                scene,
                scene_time,
                meer,
            },
            ton,
        )
    }
    #[cfg(not(feature = "window"))]
    {
        let _ = cells;
        let _ = ton;
        let _ = meer;
        let _ = strecke;
        let _ = kamera;
        anyhow::bail!("window feature deaktiviert");
    }
}
