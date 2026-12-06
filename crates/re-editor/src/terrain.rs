//! Terrain-Editor (M11 Breite, Box T, Teil 1): Hoehtabelle als
//! Dokument, ein deterministischer Value-Noise-Kern mit Seed und
//! Pinsel-Edits ueber die Naht (ADR-0007).
//!
//! Doppelte Adressierbarkeit: Was das Terrain-Panel knopft, ist als
//! `terrain.*`-Werkzeug adressierbar — Panel, Konsole und Agentin nutzen
//! denselben Weg durch die Registry. Strukturelle Editen (Raster
//! anlegen, Rauschen fuellen, Pinsel, Einebnen, Demo, Laden) laufen
//! durch den Historien-Stapel und sind undo-sicher; Hoehen-Abfragen
//! sind Anfragen und schreiben bewusst keinen Historien-Eintrag.
//!
//! Der Kern ist reine CPU-Referenz (Paritaets-Doktrin): ein
//! SplitMix-artiger Ganzzahl-Hash auf Gitterpunkte, weiche
//! Zwischenwerte und fest definierte Faltung (fBm) — gleiche Zahlen in
//! Test, CI und Release-Bau auf jeder Plattform, ohne Geraet oder
//! Zufallsbibliothek. Gleicher Seed, gleiche Landschaft; das ist das
//! Versprechen der PCG-Seite (deterministic seeds).
//!
//! Die Viewport-Darstellung der Hoehentabelle und die Streu-Seite
//! (Foliage/PCG-Graph) sind bewusst noch offen und als eigene Schritte
//! gemerkt; dieser Kasten liefert das entwerfbare,
//! agentin-adressierbare Relief und seinen ehrlichen Kern.
//!
//! Sperr-Disziplin wie in [`crate::audio`] und [`crate::nav`]:
//! Dokument-Sperre immer frei, ehe Stapel-Sperre genommen wird — die
//! Reihenfolge bildet keinen Zyklus.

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

// ── Kern: Hash und Rauschen (CPU-Referenz) ─────────────────────────────

/// SplitMix64-Endstufe: bijekterer Integer-Mischer ohne Zustände.
fn mischen(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Deterministischer Gitterwert in [0, 1) fuer einen ganzzahligen
/// Gitterpunkt — die Basis des Value-Rauschens.
fn gitterwert(seed: u64, x: i64, y: i64) -> f32 {
    let gemischt = mischen(
        seed ^ (x as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (y as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F),
    );
    // Die oberen 24 Bit gleichmaessig auf [0, 1) bilden.
    ((gemischt >> 40) as f32) * (1.0 / 16_777_216.0)
}

/// Weiche Abstimmung ( smootherstep ): nimmt der Werteflaeche die
/// Kanten des geraden Gitters.
fn weiche(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Value-Rauschen einer Gitterposition in Einheitskoordinaten (0..1),
/// mit fester Zahl okaven (1..=6). Ergebnis in [-0.5, 0.5].
pub fn rauschen(seed: u64, okaven: u32, fx: f32, fz: f32) -> f32 {
    let okaven = okaven.clamp(1, 6);
    let mut summe = 0.0f32;
    let mut gewicht = 0.5f32;
    let mut normierung = 0.0f32;
    for o in 0..okaven {
        let skala = (1u32 << o) as f32;
        let gx = fx * skala * 8.0;
        let gz = fz * skala * 8.0;
        let ix = gx.floor();
        let iz = gz.floor();
        let tx = weiche(gx - ix);
        let tz = weiche(gz - iz);
        let a = gitterwert(seed, ix as i64, iz as i64);
        let b = gitterwert(seed, ix as i64 + 1, iz as i64);
        let c = gitterwert(seed, ix as i64, iz as i64 + 1);
        let d = gitterwert(seed, ix as i64 + 1, iz as i64 + 1);
        let oben = a + (b - a) * tx;
        let unten = c + (d - c) * tx;
        summe += (oben + (unten - oben) * tz - 0.5) * gewicht;
        normierung += gewicht;
        gewicht *= 0.5;
    }
    summe / normierung.max(1e-6)
}

// ── Dokument ────────────────────────────────────────────────────────────

/// Das Terrain-Dokument: quadratische Hoehtabelle mit Masche und den
/// Parametern, aus denen sie gefuellt wurde (fuers Nachfahren der
/// Agentin). Rein datenhaltig, klonbar fuer Undo.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerrainDoc {
    /// Kantenlaenge des Rasters in Stuetzpunkten (1..=128).
    pub seiten: u32,
    /// Welteinheiten pro Stuetzpunkt.
    pub masche: f32,
    /// Seed des Fuell-Laufs (0 = noch nicht gefuellt).
    pub seed: u64,
    /// Oktaven des Fuell-Laufs.
    pub okaven: u32,
    /// Hoehe in Welteinheiten, die der Kern zuordnen soll.
    pub hoehe: f32,
    /// Stuetzpunkte zeilenweise (erst x, dann z), seiten * seiten.
    pub stoetzpunkte: Vec<f32>,
}

impl Default for TerrainDoc {
    fn default() -> Self {
        Self {
            seiten: 0,
            masche: 1.0,
            seed: 0,
            okaven: 4,
            hoehe: 0.0,
            stoetzpunkte: Vec::new(),
        }
    }
}

impl TerrainDoc {
    /// Zahl der Stuetzpunkte.
    pub fn punkte(&self) -> usize {
        self.stoetzpunkte.len()
    }

    /// Fuelle die Tabelle aus Seed und Oktaven (Determinismus-Punkt).
    pub fn fuellen(&mut self) {
        if self.seiten == 0 || self.hoehe == 0.0 {
            self.stoetzpunkte = vec![0.0; (self.seiten * self.seiten) as usize];
            return;
        }
        let n = self.seiten;
        // Copy-Werte vorab lösen — die Iteratoren dürfen nicht `self`
        // selbst einfangen (FnMut-Verschiebung).
        let (seed, okaven, hoehe) = (self.seed, self.okaven, self.hoehe);
        self.stoetzpunkte = (0..n)
            .flat_map(move |cz| {
                (0..n).map(move |cx| {
                    let fx = cx as f32 / (n - 1).max(1) as f32;
                    let fz = cz as f32 / (n - 1).max(1) as f32;
                    rauschen(seed, okaven, fx, fz) * 2.0 * hoehe
                })
            })
            .collect();
    }

    /// Min, Max und Mittelwert — feste Iterationsordnung, damit die
    /// Zahlen plattformstabil bleiben.
    pub fn statistiken(&self) -> (f32, f32, f32) {
        if self.stoetzpunkte.is_empty() {
            return (0.0, 0.0, 0.0);
        }
        let mut min = f32::INFINITY;
        let mut max = f32::NEG_INFINITY;
        let mut summe = 0.0f64;
        for &h in &self.stoetzpunkte {
            if h < min {
                min = h;
            }
            if h > max {
                max = h;
            }
            summe += h as f64;
        }
        (min, max, (summe / self.stoetzpunkte.len() as f64) as f32)
    }

    /// Hoehe an einer Welt-Position (naechster Stuetzpunkt); `None`
    /// ausserhalb der Tabelle oder ohne Relief.
    pub fn hoehe_an(&self, punkt: [f32; 2]) -> Option<f32> {
        if self.seiten == 0 || self.masche <= 0.0 {
            return None;
        }
        let fx = (punkt[0] / self.masche).round();
        let fz = (punkt[1] / self.masche).round();
        if fx < 0.0 || fz < 0.0 || fx >= self.seiten as f32 || fz >= self.seiten as f32 {
            return None;
        }
        self.stoetzpunkte
            .get(fz as usize * self.seiten as usize + fx as usize)
            .copied()
    }

    /// Prüfbericht ohne zu aendern.
    pub fn pruefe(&self) -> Vec<String> {
        let mut probleme = Vec::new();
        if self.seiten == 0 {
            probleme.push("kein Relief — erst terrain.new oder terrain.demo".into());
        }
        if self.seiten > 128 {
            probleme.push("Relief zu gross (max. 128 x 128 Stuetzpunkte)".into());
        }
        if self.stoetzpunkte.len() != (self.seiten * self.seiten) as usize {
            probleme.push(format!(
                "Stuetzpunkte ({}) passen nicht zur Kantenlaenge ({})",
                self.stoetzpunkte.len(),
                self.seiten
            ));
        }
        if self.masche <= 0.0 {
            probleme.push("Masche muss positiv sein".into());
        }
        probleme
    }
}

pub type SharedTerrainDoc = Arc<Mutex<TerrainDoc>>;

fn lock_doc(d: &SharedTerrainDoc) -> Result<MutexGuard<'_, TerrainDoc>, String> {
    d.lock().map_err(|_| "Terrain-Sperre vergiftet".to_string())
}

fn lock_stack(
    k: &SharedCommandStack<EditorState>,
) -> Result<MutexGuard<'_, CommandStack<EditorState>>, String> {
    k.lock()
        .map_err(|_| "Historien-Sperre vergiftet".to_string())
}

// ── Undo-Befehl ──────────────────────────────────────────────────────────

/// Dokument von `vorher` auf `nachher` setzen (und zurueck).
pub struct TerrainEditCommand {
    doc: SharedTerrainDoc,
    vorher: Box<TerrainDoc>,
    nachher: Box<TerrainDoc>,
    beschreibung: String,
}

impl Command<EditorState> for TerrainEditCommand {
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
pub fn terrain_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-terrain-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "terrain.".into(),
        summary: "Terrain-Editor: Hoehtabelle mit deterministischem \
                  Value-Noise-Kern und Pinsel-Edits"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): `terrain.*`-Werkzeuge und das
/// Terrain-Panel ueber die Naht.
pub struct TerrainPlugin {
    desc: PluginDescriptor,
    doc: SharedTerrainDoc,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
}

impl TerrainPlugin {
    pub fn new(
        doc: SharedTerrainDoc,
        workspace: Arc<Workspace>,
        state: SharedEditorState,
        stack: SharedCommandStack<EditorState>,
    ) -> Self {
        Self {
            desc: terrain_descriptor(),
            doc,
            workspace,
            state,
            stack,
        }
    }
}

impl EnginePlugin for TerrainPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_terrain_tools(
            &mut seam,
            self.doc.clone(),
            self.workspace.clone(),
            self.state.clone(),
            self.stack.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "terrain".into(),
                title: "Terrain".into(),
                capabilities: vec!["terrain.get".into(), "terrain.demo".into()],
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
    doc: &SharedTerrainDoc,
    state: &SharedEditorState,
    stack: &SharedCommandStack<EditorState>,
    beschreibung: &str,
    was: impl FnOnce(&mut TerrainDoc) -> Result<Value, String>,
) -> Result<Value, String> {
    let vorher = lock_doc(doc)?.clone();
    let mut nachher = vorher.clone();
    let ergebnis = was(&mut nachher)?;
    execute(
        stack,
        state,
        TerrainEditCommand {
            doc: doc.clone(),
            vorher: Box::new(vorher),
            nachher: Box::new(nachher),
            beschreibung: beschreibung.into(),
        },
    )?;
    Ok(ergebnis)
}

/// Demo-Relief: 64 x 64 mit gutartiger Kuestenlandschaft.
fn demo_doc() -> TerrainDoc {
    let mut doc = TerrainDoc {
        seiten: 64,
        masche: 2.0,
        seed: 20_261_206,
        okaven: 4,
        hoehe: 6.0,
        stoetzpunkte: Vec::new(),
    };
    doc.fuellen();
    doc
}

/// Pinsel auf die Tabelle: anheben, absenken oder mitteln innerhalb
/// eines Kreises; liefert die Zahl der beruehrten Stuetzpunkte.
fn pinsel(
    doc: &mut TerrainDoc,
    modus: &str,
    cx: u32,
    cz: u32,
    radius: u32,
    staerke: f32,
) -> Result<usize, String> {
    if doc.seiten == 0 {
        return Err("kein Relief — erst terrain.new oder terrain.demo".into());
    }
    if !(1..=32).contains(&radius) {
        return Err("Radius muss zwischen 1 und 32 liegen".into());
    }
    if !staerke.is_finite() || staerke <= 0.0 || staerke > 100.0 {
        return Err("Staerke muss in (0, 100] liegen".into());
    }
    if cx >= doc.seiten || cz >= doc.seiten {
        return Err(format!("Pinsel liegt ausserhalb des Reliefs ({cx},{cz})"));
    }
    let n = doc.seiten;
    let mut beruehrt = 0usize;
    let minx = cx.saturating_sub(radius);
    let maxx = (cx + radius).min(n - 1);
    let minz = cz.saturating_sub(radius);
    let maxz = (cz + radius).min(n - 1);
    // Vorher-Kopie fuers Mitteln (nicht in-place verfälschen).
    let vorher = doc.stoetzpunkte.clone();
    for z in minz..=maxz {
        for x in minx..=maxx {
            let dx = x as f32 - cx as f32;
            let dz = z as f32 - cz as f32;
            let rand = radius as f32;
            if (dx * dx + dz * dz).sqrt() > rand {
                continue;
            }
            let i = (z * n + x) as usize;
            match modus {
                "anheben" => doc.stoetzpunkte[i] += staerke,
                "absenken" => doc.stoetzpunkte[i] -= staerke,
                "gleichen" => {
                    // Mittelwert der Nachbarschaft (Von-Neumann-Stern).
                    let mut summe = 0.0f64;
                    let mut nachbarn = 0u32;
                    for (ox, oz) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1), (0, 0)] {
                        let nx = x as i64 + ox;
                        let nz = z as i64 + oz;
                        if nx < 0 || nz < 0 || nx >= n as i64 || nz >= n as i64 {
                            continue;
                        }
                        summe += vorher[(nz * n as i64 + nx) as usize] as f64;
                        nachbarn += 1;
                    }
                    let mittel = (summe / nachbarn.max(1) as f64) as f32;
                    doc.stoetzpunkte[i] += (mittel - doc.stoetzpunkte[i]) * staerke.min(1.0);
                }
                other => {
                    return Err(format!(
                        "unbekannter Pinselmodus '{other}' (anheben|absenken|gleichen)"
                    ))
                }
            }
            beruehrt += 1;
        }
    }
    Ok(beruehrt)
}

/// Haengt die Terrain-Werkzeuge an die Naht.
pub fn register_terrain_tools(
    seam: &mut Seam,
    doc: SharedTerrainDoc,
    workspace: Arc<Workspace>,
    state: SharedEditorState,
    stack: SharedCommandStack<EditorState>,
) {
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple(
                "terrain.get",
                "Relief-Parameter, Statistik und Problemliste",
            ),
            move |_| {
                let doc = lock_doc(&d)?;
                let (min, max, mittel) = doc.statistiken();
                // Miniaturprofil für die Panel-Karte: höchstens 48×48
                // Samples, auf [-1, 1] normiert; Amplitude daneben.
                let (raster, amplitude) = if doc.seiten == 0 || doc.stoetzpunkte.is_empty() {
                    (Vec::new(), 0.0f32)
                } else {
                    let n = doc.seiten.min(48);
                    let skala = doc
                        .stoetzpunkte
                        .iter()
                        .fold(0.0f32, |m, &h| m.max(h.abs()))
                        .max(1e-6);
                    let zeilen: Vec<Value> = (0..n)
                        .map(|j| {
                            let z = (j * doc.seiten) / n;
                            Value::Array(
                                (0..n)
                                    .map(|i| {
                                        let x = (i * doc.seiten) / n;
                                        json!(
                                            doc.stoetzpunkte[(z * doc.seiten + x) as usize] / skala
                                        )
                                    })
                                    .collect(),
                            )
                        })
                        .collect();
                    (zeilen, skala)
                };
                Ok(json!({
                    "seiten": doc.seiten,
                    "masche": doc.masche,
                    "seed": doc.seed,
                    "okaven": doc.okaven,
                    "hoehe": doc.hoehe,
                    "punkte": doc.punkte(),
                    "min": min,
                    "max": max,
                    "mittel": mittel,
                    "amplitude": amplitude,
                    "raster": raster,
                    "probleme": doc.pruefe(),
                }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.new",
                "Relief anlegen und fuellen: 'seiten' (1..=128), 'masche', 'seed', \
                 'okaven' (1..=6), 'hoehe'",
                json!({ "typ": "object", "felder": {
                    "seiten": { "typ": "integer" },
                    "masche": { "typ": "number" },
                    "seed": { "typ": "integer" },
                    "okaven": { "typ": "integer" },
                    "hoehe": { "typ": "number" }
                } }),
            ),
            move |args| {
                let seiten = args
                    .get("seiten")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'seiten' fehlt")? as u32;
                if !(1..=128).contains(&seiten) {
                    return Err("seiten muss zwischen 1 und 128 liegen".into());
                }
                let masche =
                    args.get("masche")
                        .and_then(|v| v.as_f64())
                        .filter(|v| *v > 0.0)
                        .ok_or("Parameter 'masche' fehlt (positiv)")? as f32;
                let seed = args.get("seed").and_then(|v| v.as_u64()).unwrap_or(0);
                let okaven = args.get("okaven").and_then(|v| v.as_u64()).unwrap_or(4) as u32;
                if !(1..=6).contains(&okaven) {
                    return Err("okaven muss zwischen 1 und 6 liegen".into());
                }
                let hoehe = args.get("hoehe").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                edit(&d, &st, &k, "Relief anlegen", move |doc| {
                    doc.seiten = seiten;
                    doc.masche = masche;
                    doc.seed = seed;
                    doc.okaven = okaven;
                    doc.hoehe = hoehe;
                    doc.fuellen();
                    let (min, max, _) = doc.statistiken();
                    Ok(json!({ "seiten": seiten, "punkte": doc.punkte(), "min": min, "max": max }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.fill",
                "Bestehendes Relief (neu) fuellen: optionale 'seed' und 'okaven'",
                json!({ "typ": "object", "felder": {
                    "seed": { "typ": "integer" },
                    "okaven": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let seed = args.get("seed").and_then(|v| v.as_u64());
                let okaven = args
                    .get("okaven")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32);
                if let Some(o) = okaven {
                    if !(1..=6).contains(&o) {
                        return Err("okaven muss zwischen 1 und 6 liegen".into());
                    }
                }
                edit(&d, &st, &k, "Relief fuellen", move |doc| {
                    if doc.seiten == 0 {
                        return Err("kein Relief — erst terrain.new oder terrain.demo".into());
                    }
                    if let Some(s) = seed {
                        doc.seed = s;
                    }
                    if let Some(o) = okaven {
                        doc.okaven = o;
                    }
                    doc.fuellen();
                    let (min, max, _) = doc.statistiken();
                    Ok(json!({ "seed": doc.seed, "min": min, "max": max }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::new(
                "terrain.brush",
                "Pinsel: 'modus' (anheben|absenken|gleichen), 'x', 'z', 'radius', 'staerke'",
                json!({ "typ": "object", "felder": {
                    "modus": { "typ": "string" },
                    "x": { "typ": "integer" },
                    "z": { "typ": "integer" },
                    "radius": { "typ": "integer" },
                    "staerke": { "typ": "number" }
                } }),
            ),
            move |args| {
                let modus = args
                    .get("modus")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'modus' fehlt")?
                    .to_string();
                let x = args
                    .get("x")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'x' fehlt")? as u32;
                let z = args
                    .get("z")
                    .and_then(|v| v.as_u64())
                    .ok_or("Parameter 'z' fehlt")? as u32;
                let radius = args.get("radius").and_then(|v| v.as_u64()).unwrap_or(3) as u32;
                let staerke = args.get("staerke").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
                if !matches!(modus.as_str(), "anheben" | "absenken" | "gleichen") {
                    return Err(format!(
                        "unbekannter Pinselmodus '{modus}' (anheben|absenken|gleichen)"
                    ));
                }
                let modus_kopie = modus.clone();
                edit(&d, &st, &k, &format!("Pinsel {modus}"), move |doc| {
                    let beruehrt = pinsel(doc, &modus_kopie, x, z, radius, staerke)?;
                    let (min, max, mittel) = doc.statistiken();
                    Ok(json!({
                        "beruehrte_punkte": beruehrt,
                        "min": min,
                        "max": max,
                        "mittel": mittel,
                    }))
                })
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple("terrain.flatten", "Relief auf Meereshöhe einebnen"),
            move |_| {
                edit(&d, &st, &k, "Relief einebnen", move |doc| {
                    doc.stoetzpunkte.fill(0.0);
                    Ok(json!({ "punkte": doc.punkte() }))
                })
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::new(
                "terrain.height",
                "Hoehe an Welt-Position 'punkt' [x, z] — aendert nichts",
                json!({ "typ": "object", "felder": { "punkt": { "typ": "array" } } }),
            ),
            move |args| {
                let v = args
                    .get("punkt")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 2)
                    .ok_or("Parameter 'punkt' fehlt (erwartet [x, z])")?;
                let x = v[0].as_f64().ok_or("'punkt'[0] keine Zahl")? as f32;
                let z = v[1].as_f64().ok_or("'punkt'[1] keine Zahl")? as f32;
                let doc = lock_doc(&d)?;
                match doc.hoehe_an([x, z]) {
                    Some(h) => Ok(json!({ "hoehe": h })),
                    None => Ok(json!({ "hoehe": null, "hinweis": "ausserhalb oder kein Relief" })),
                }
            },
        );
    }
    {
        let d = doc.clone();
        seam.register(
            ToolSpec::simple("terrain.validate", "Relief pruefen — aendert nichts"),
            move |_| {
                let probleme = lock_doc(&d)?.pruefe();
                Ok(json!({ "ok": probleme.is_empty(), "probleme": probleme }))
            },
        );
    }
    {
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        seam.register(
            ToolSpec::simple(
                "terrain.demo",
                "Demo-Relief (64 x 64, fester Seed) einsetzen",
            ),
            move |_| {
                let neuer = demo_doc();
                let punkte = neuer.punkte();
                edit(&d, &st, &k, "Demo-Relief einsetzen", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({ "punkte": punkte }))
            },
        );
    }
    {
        let d = doc.clone();
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "terrain.save",
                "Relief als JSON in den Workspace schreiben: 'path'",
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
        let (d, st, k) = (doc.clone(), state.clone(), stack.clone());
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "terrain.load",
                "Relief aus dem Workspace laden (ersetzt den Stand, undo-sicher): 'path'",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|err| format!("lesen: {err}"))?;
                let neuer: TerrainDoc =
                    serde_json::from_str(&text).map_err(|err| format!("parsen: {err}"))?;
                let probleme = neuer.pruefe();
                if !probleme.is_empty() {
                    return Err(format!("Datei ungueltig: {}", probleme.join(", ")));
                }
                let punkte = neuer.punkte();
                edit(&d, &st, &k, "Relief laden", move |doc| {
                    *doc = neuer.clone();
                    Ok(json!({ "akzeptiert": true }))
                })?;
                Ok(json!({ "punkte": punkte }))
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
    fn kern_produziert_gleichartigen_bereich_und_ist_deterministisch() {
        let a = demo_doc();
        let b = demo_doc();
        assert_eq!(
            a.stoetzpunkte, b.stoetzpunkte,
            "gleicher Seed, gleiche Tabelle"
        );
        let (min, max, _mittel) = a.statistiken();
        assert!(min < -1.0 && max > 1.0, "Reliefhoehe {min}..{max}");
        assert!(max <= a.hoehe + f32::EPSILON && min >= -a.hoehe - f32::EPSILON);
        // Rauschen bleibt stets im versprochenen Intervall.
        for i in 0..64u32 {
            for j in 0..64u32 {
                let v = rauschen(7, 5, i as f32 / 64.0, j as f32 / 64.0);
                assert!((-0.5..=0.5).contains(&v), "Rauschen {v} ausserhalb");
            }
        }
    }

    #[test]
    fn terrain_werkzeuge_sind_da_und_audit_kennt_das_panel() {
        let ctx = ctx();
        for name in [
            "terrain.get",
            "terrain.new",
            "terrain.fill",
            "terrain.brush",
            "terrain.flatten",
            "terrain.height",
            "terrain.validate",
            "terrain.demo",
            "terrain.save",
            "terrain.load",
        ] {
            assert!(ctx.has(name), "fehlt: {name}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        assert!(report["panels"]
            .as_array()
            .unwrap()
            .contains(&json!("terrain")));
    }

    #[test]
    fn anfragen_schreiben_keine_historie_und_undo_stellt_leer() {
        let ctx = ctx();
        ctx.call("terrain.demo", json!({})).unwrap();
        let h = ctx
            .call("terrain.height", json!({ "punkt": [2.0, 2.0] }))
            .unwrap();
        assert!(h["hoehe"].as_f64().is_some(), "{h}");
        let v = ctx.call("terrain.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(true), "{v}");
        // Nur das Demo-Edit steht in der Historie.
        let hist = ctx.call("editor.history", json!({})).unwrap();
        assert_eq!(hist["anzahl"], json!(1), "{hist}");
        ctx.call("editor.undo", json!({})).unwrap();
        assert_eq!(
            ctx.call("terrain.get", json!({})).unwrap()["punkte"],
            json!(0)
        );
    }

    #[test]
    fn pinsel_wirkt_und_ist_undo_sicher() {
        let ctx = ctx();
        ctx.call(
            "terrain.new",
            json!({ "seiten": 16, "masche": 1.0, "seed": 9, "okaven": 3, "hoehe": 4.0 }),
        )
        .unwrap();
        let vorher = ctx.call("terrain.get", json!({})).unwrap();
        let out = ctx
            .call(
                "terrain.brush",
                json!({ "modus": "anheben", "x": 8, "z": 8, "radius": 2, "staerke": 3.0 }),
            )
            .unwrap();
        assert!(out["beruehrte_punkte"].as_u64().unwrap() > 0, "{out}");
        assert!(out["max"].as_f64().unwrap() > vorher["max"].as_f64().unwrap());
        ctx.call("editor.undo", json!({})).unwrap();
        let nach = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(vorher["max"], nach["max"]);
    }

    #[test]
    fn pinsel_gleicht_aus_und_meckert_falsche_parameter() {
        let ctx = ctx();
        ctx.call("terrain.demo", json!({})).unwrap();
        let vorher = ctx.call("terrain.get", json!({})).unwrap();
        let aus = ctx
            .call(
                "terrain.brush",
                json!({ "modus": "gleichen", "x": 32, "z": 32, "radius": 30, "staerke": 1.0 }),
            )
            .unwrap();
        assert!(
            aus["max"].as_f64().unwrap() <= vorher["max"].as_f64().unwrap() + 1e-6,
            "Mitteln vergroessert den Extremwert nicht"
        );
        // Radius ausserhalb des Rahmens: ehrlicher Fehler, keine Historie.
        let hist_vor = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        let err = ctx.call(
            "terrain.brush",
            json!({ "modus": "anheben", "x": 0, "z": 0, "radius": 99, "staerke": 1.0 }),
        );
        assert!(err.is_err(), "{err:?}");
        let hist_nach = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(
            hist_vor, hist_nach,
            "fehlgeschlagener Pinsel schreibt nicht"
        );
    }

    #[test]
    fn validierung_meldet_leeres_und_unpassendes_relief() {
        let ctx = ctx();
        let v = ctx.call("terrain.validate", json!({})).unwrap();
        assert_eq!(v["ok"], json!(false));
        assert!(v["probleme"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p.as_str().unwrap().contains("kein Relief")));
    }

    #[test]
    fn fuellen_mit_neuem_seed_ist_anders_und_gleich_determiniert() {
        let ctx = ctx();
        ctx.call(
            "terrain.new",
            json!({ "seiten": 32, "masche": 1.0, "seed": 1, "okaven": 4, "hoehe": 5.0 }),
        )
        .unwrap();
        let a = ctx.call("terrain.get", json!({})).unwrap();
        ctx.call("terrain.fill", json!({ "seed": 2 })).unwrap();
        let b = ctx.call("terrain.get", json!({})).unwrap();
        assert_ne!(a["min"], b["min"], "neuer Seed, neues Relief");
        ctx.call("terrain.fill", json!({ "seed": 1 })).unwrap();
        let c = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(a["min"], c["min"], "alter Seed, altes Relief");
    }

    #[test]
    fn speichern_und_laden_ist_verlustfrei() {
        let ctx = ctx();
        ctx.call(
            "terrain.new",
            json!({ "seiten": 24, "masche": 2.0, "seed": 42, "okaven": 5, "hoehe": 7.0 }),
        )
        .unwrap();
        ctx.call(
            "terrain.brush",
            json!({ "modus": "anheben", "x": 12, "z": 12, "radius": 4, "staerke": 2.0 }),
        )
        .unwrap();
        let vor = ctx.call("terrain.get", json!({})).unwrap();
        let name = format!("terrain-test-{}.json", std::process::id());
        ctx.call("terrain.save", json!({ "path": &name })).unwrap();
        ctx.call("terrain.flatten", json!({})).unwrap();
        assert_eq!(
            ctx.call("terrain.get", json!({})).unwrap()["max"],
            json!(0.0)
        );
        ctx.call("terrain.load", json!({ "path": &name })).unwrap();
        let nach = ctx.call("terrain.get", json!({})).unwrap();
        assert_eq!(vor["min"], nach["min"]);
        assert_eq!(vor["max"], nach["max"]);
        assert_eq!(vor["punkte"], nach["punkte"]);
        let pfad = ctx.workspace.resolve(&name).unwrap();
        let _ = std::fs::remove_file(&pfad);
    }
}
