//! VFX-Editor-Kern (M8 Box C): Effekt-Graph als Dokument, das hier
//! bearbeitet wird, plus Vorschau-Welt, die denselben deterministischen
//! Kern nutzt wie die Engine (`re_vfx`).
//!
//! Doppelte Adressierbarkeit (M11): Jede Editier-Aktion — Knoten
//! hinzufügen, kanten, validieren, abspielen, speichern — ist eine
//! Capability unter `vfx.*`. Das Panel malt, was die Registry meldet,
//! und ruft selbst nur Capabilities an; dieselben Werkzeuge kann die
//! Agentin (und später MCP) benutzen.
//!
//! Parität: Die Vorschau ist ein normales [`FxWorld`]-Exemplar — was
//! hier nach N Schritten an Teilchen steht, ist bytegleich mit jeder
//! anderen Welt, die dieselbe Kette spielt (Tor in den Tests).

use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_vfx::{ColorKey, ColorRamp, Curve, Emitter, FxGraph, FxWorld, Key, Module};
use serde_json::{json, Value};

use crate::workspace::Workspace;

/// Vorschau-Schrittweite des Live-Loops (fester Takt, wie die Sim).
pub const VORSCHAU_DT: f32 = 1.0 / 60.0;

/// Repräsentiert einen Knoten im Panel: Id, Theme-Schlüssel und ein
/// reiner Zahlen-Text (keine Labels — die kommen aus dem Theme).
#[derive(Clone, Debug)]
pub struct AnzeigeKnoten {
    pub id: u32,
    pub titel: String,
    pub text: String,
}

impl AnzeigeKnoten {
    fn aus(id: u32, m: &Module) -> Self {
        let (titel, text) = match m {
            Module::Emit(e) => (
                "module.emit",
                format!(
                    "rate {} · burst {} · life {}..{}",
                    e.rate, e.burst, e.life[0], e.life[1]
                ),
            ),
            Module::Gravity { g } => (
                "module.gravity",
                format!("g [{}, {}, {}]", g[0], g[1], g[2]),
            ),
            Module::Drag { per_step } => ("module.drag", format!("k {per_step}")),
            Module::Swirl { per_step } => ("module.swirl", format!("d {per_step}")),
            Module::ColorLerp { from, to } => (
                "module.color_lerp",
                format!("{}..{} -> {}..{}", from[0], from[3], to[0], to[3]),
            ),
            Module::SizeLerp { from, to } => ("module.size_lerp", format!("{from} -> {to}")),
            Module::ColorRamp { ramp } => (
                "module.color_ramp",
                format!("{} stützstellen", ramp.keys.len()),
            ),
            Module::SizeRamp { curve } => (
                "module.size_ramp",
                format!("{} stützstellen", curve.keys.len()),
            ),
        };
        Self {
            id,
            titel: titel.to_string(),
            text,
        }
    }
}

/// Der editierte Effekt: Graph-Dokument + Vorschau-Welt + Auswahl.
/// Handbedient über die Registry; `FxWorld` ist nicht `Debug`, darum
/// kein Derive — Beweiskanal ist `zustand()`.
pub struct VfxDoc {
    pub graph: FxGraph,
    preview: FxWorld,
    /// Laufende Vorschau-Plätze (zum gezielten Stoppen).
    aktiv: Vec<u32>,
    ausgewählt: Option<u32>,
}

impl Default for VfxDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl VfxDoc {
    pub fn new() -> Self {
        Self {
            graph: FxGraph::new(),
            preview: FxWorld::new(re_vfx::FxCfg::default()),
            aktiv: Vec::new(),
            ausgewählt: None,
        }
    }

    pub fn auswählen(&mut self, id: Option<u32>) {
        self.ausgewählt = id;
    }

    /// Knoten anhängen; die Id wird vom Graph vergeben.
    pub fn knoten_anhängen(&mut self, m: Module) -> u32 {
        let id = self.graph.add(m);
        self.ausgewählt = Some(id);
        id
    }

    /// Knoten ersetzen (Editor: Pinsel auf bestehenden Knoten).
    pub fn knoten_setzen(&mut self, id: u32, m: Module) -> Result<(), String> {
        let k = self
            .graph
            .nodes
            .iter_mut()
            .find(|n| n.id == id)
            .ok_or_else(|| format!("kein Knoten {id}"))?;
        k.module = m;
        Ok(())
    }

    /// Knoten entfernen — samt aller Kanten, die an ihm hängen.
    pub fn knoten_entfernen(&mut self, id: u32) -> Result<(), String> {
        let vor = self.graph.nodes.len();
        self.graph.nodes.retain(|n| n.id != id);
        if self.graph.nodes.len() == vor {
            return Err(format!("kein Knoten {id}"));
        }
        self.graph.links.retain(|l| l.from != id && l.to != id);
        if self.ausgewählt == Some(id) {
            self.ausgewählt = None;
        }
        Ok(())
    }

    pub fn verknüpfen(&mut self, from: u32, to: u32) {
        self.graph.link(from, to);
    }

    pub fn entknüpfen(&mut self, from: u32, to: u32) {
        self.graph.links.retain(|l| !(l.from == from && l.to == to));
    }

    /// Kompiliert den Graph, ohne ihn zu spielen — Fehlermeldung statt
    /// Panic, damit das Panel sie zeigen kann.
    pub fn validieren(&self) -> Result<usize, String> {
        self.graph
            .compile()
            .map(|kette| kette.len())
            .map_err(|e| e.to_string())
    }

    /// Vorschau starten: dieselbe `play_graph`-Pforte wie die Engine.
    pub fn abspielen(&mut self) -> Result<u32, String> {
        let platz = self
            .preview
            .play_graph(&self.graph)
            .map_err(|e| e.to_string())?;
        self.aktiv.push(platz);
        Ok(platz)
    }

    pub fn stoppen(&mut self, id: Option<u32>) -> usize {
        match id {
            Some(p) => {
                self.preview.stop(p);
                self.aktiv.retain(|a| *a != p);
                1
            }
            None => {
                let n = self.aktiv.len();
                for p in self.aktiv.drain(..) {
                    self.preview.stop(p);
                }
                n
            }
        }
    }

    pub fn schritt(&mut self, dt: f32) -> usize {
        self.preview.step(dt);
        self.preview.instances().len()
    }

    pub fn teilchen(&self) -> usize {
        self.preview.instances().len()
    }

    /// Knoten in Anzeigereihenfolge: wandernd vom Emitter, wenn der
    /// Graph läuft; sonst Speicherfolge. Das Panel sortiert nie selbst.
    pub fn anzeige(&self) -> Vec<AnzeigeKnoten> {
        let reihenfolge = match self.graph.compile() {
            Ok(kette) => {
                let mut ids: Vec<u32> = Vec::with_capacity(kette.len());
                let mut cur: Option<u32> = self
                    .graph
                    .nodes
                    .iter()
                    .find(|n| matches!(n.module, Module::Emit(_)))
                    .map(|n| n.id);
                while let Some(c) = cur {
                    ids.push(c);
                    cur = self.graph.links.iter().find(|l| l.from == c).map(|l| l.to);
                }
                // Nur nehmen, wenn der Walk wirklich alle Knoten trägt.
                if ids.len() == self.graph.nodes.len() {
                    Some(ids)
                } else {
                    None
                }
            }
            Err(_) => None,
        };
        match reihenfolge {
            Some(ids) => ids
                .into_iter()
                .filter_map(|id| {
                    self.graph
                        .nodes
                        .iter()
                        .find(|n| n.id == id)
                        .map(|n| AnzeigeKnoten::aus(id, &n.module))
                })
                .collect(),
            None => self
                .graph
                .nodes
                .iter()
                .map(|n| AnzeigeKnoten::aus(n.id, &n.module))
                .collect(),
        }
    }

    /// Kompletter Stand für das Panel und die Capability `vfx.get`.
    pub fn zustand(&self) -> Value {
        json!({
            "knoten": self.graph.nodes.len(),
            "kanten": self.graph.links.len(),
            "selected": self.ausgewählt,
            "teilchen": self.teilchen(),
            "plaetze": self.aktiv.len(),
            "graph": serde_json::to_value(&self.graph).unwrap_or(Value::Null),
            "zeige": self.anzeige().iter().map(|k| json!({
                "id": k.id, "titel": k.titel, "text": k.text,
            })).collect::<Vec<_>>(),
            "kanten_ids": self.graph.links.iter()
                .map(|l| json!([l.from, l.to])).collect::<Vec<_>>(),
        })
    }
}

pub type SharedVfxDoc = Arc<Mutex<VfxDoc>>;

fn lock(doc: &SharedVfxDoc) -> Result<MutexGuard<'_, VfxDoc>, String> {
    doc.lock().map_err(|_| "VFX-Sperre vergiftet".to_string())
}

/// Zahlenfeld-Helper: `{ "g": [0.0, -9.81, 0.0] }` → Option<[f32;3]>.
fn vektor3(args: &Value, key: &str) -> Option<[f32; 3]> {
    let a = args.get(key)?.as_array()?;
    if a.len() != 3 {
        return None;
    }
    let mut out = [0.0f32; 3];
    for (i, v) in a.iter().enumerate() {
        out[i] = v.as_f64()? as f32;
    }
    Some(out)
}

fn paar(args: &Value, key: &str) -> Option<[f32; 2]> {
    let a = args.get(key)?.as_array()?;
    if a.len() != 2 {
        return None;
    }
    Some([a[0].as_f64()? as f32, a[1].as_f64()? as f32])
}

fn farbe4(args: &Value, key: &str) -> Option<[f32; 4]> {
    let a = args.get(key)?.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let mut out = [0.0f32; 4];
    for (i, v) in a.iter().enumerate() {
        out[i] = v.as_f64()? as f32;
    }
    Some(out)
}

/// Modul aus Capability-Argumenten bauen: entweder ein volles
/// `modul`-Objekt (Serde-Form von `Module`, damit die Agentin exakte
/// Dokumente schicken kann) oder ein `typ` plus Felder — diese Form
/// benutzen die Manifest-Knöpfe mit statischen Argumenten.
pub fn modul_aus_args(args: &Value) -> Result<Module, String> {
    if let Some(m) = args.get("modul") {
        return serde_json::from_value::<Module>(m.clone()).map_err(|e| format!("modul: {e}"));
    }
    let typ = args
        .get("typ")
        .and_then(|v| v.as_str())
        .ok_or("weder 'modul' noch 'typ' gegeben")?;
    let out = match typ {
        "emit" => {
            let basis = Emitter::default();
            Module::Emit(Emitter {
                origin: vektor3(args, "origin").unwrap_or(basis.origin),
                axis: vektor3(args, "axis").unwrap_or(basis.axis),
                spread: args
                    .get("spread")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(basis.spread),
                speed: paar(args, "speed").unwrap_or(basis.speed),
                life: paar(args, "life").unwrap_or(basis.life),
                rate: args
                    .get("rate")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(basis.rate),
                burst: args
                    .get("burst")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32)
                    .unwrap_or(basis.burst),
            })
        }
        "gravity" => Module::Gravity {
            g: vektor3(args, "g").unwrap_or([0.0, -9.81, 0.0]),
        },
        "drag" => Module::Drag {
            per_step: args
                .get("per_step")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32)
                .unwrap_or(0.02),
        },
        "swirl" => Module::Swirl {
            per_step: args
                .get("per_step")
                .and_then(|v| v.as_f64())
                .map(|v| v as f32)
                .unwrap_or(0.05),
        },
        "color_lerp" => Module::ColorLerp {
            from: farbe4(args, "from").unwrap_or([1.0, 1.0, 1.0, 1.0]),
            to: farbe4(args, "to").unwrap_or([1.0, 0.0, 0.0, 0.0]),
        },
        "size_lerp" => Module::SizeLerp {
            from: paar(args, "range")
                .map(|p| p[0])
                .or_else(|| args.get("from").and_then(|v| v.as_f64()).map(|v| v as f32))
                .unwrap_or(1.0),
            to: paar(args, "range")
                .map(|p| p[1])
                .or_else(|| args.get("to").and_then(|v| v.as_f64()).map(|v| v as f32))
                .unwrap_or(0.1),
        },
        "color_ramp" => {
            let keys = args
                .get("keys")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let mut out = Vec::with_capacity(keys.len());
            for k in &keys {
                let a = k
                    .as_array()
                    .ok_or("farbe-stütze muss [t, r, g, b, a] sein")?;
                if a.len() != 5 {
                    return Err("farbe-stütze muss [t, r, g, b, a] sein".to_string());
                }
                let mut c = [0.0f32; 4];
                for i in 0..4 {
                    c[i] = a[i + 1].as_f64().ok_or("wert nicht numerisch")? as f32;
                }
                out.push(ColorKey {
                    t: a[0].as_f64().ok_or("t nicht numerisch")? as f32,
                    color: c,
                });
            }
            Module::ColorRamp {
                ramp: ColorRamp { keys: out },
            }
        }
        "size_ramp" => {
            let keys = args
                .get("keys")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let mut out = Vec::with_capacity(keys.len());
            for k in &keys {
                let a = k.as_array().ok_or("größe-stütze muss [t, wert] sein")?;
                if a.len() != 2 {
                    return Err("größe-stütze muss [t, wert] sein".to_string());
                }
                out.push(Key {
                    t: a[0].as_f64().ok_or("t nicht numerisch")? as f32,
                    value: a[1].as_f64().ok_or("wert nicht numerisch")? as f32,
                });
            }
            Module::SizeRamp {
                curve: Curve { keys: out },
            }
        }
        other => return Err(format!("unbekannter knoten-typ '{other}'")),
    };
    Ok(out)
}

/// Hängt die VFX-Werkzeuge an die Registry — Panel, Agentin und MCP
/// teilen exakt diesen Weg.
/// Die selbstauskunftende Naht für dieses Plugin (ADR-0007): Id,
/// Eigen-Präfix `vfx.`, Mindest-API.
pub fn vfx_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-vfx".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "vfx.".into(),
        summary: "VFX-Graph-Editor: Effekte als Knoten, Vorschau pixelgleich zur Engine".into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): wirft die `vfx.*`-Werkzeuge und
/// das VFX-Panel über die Naht auf die Docks des Gastgebers.
pub struct VfxPlugin {
    desc: PluginDescriptor,
    doc: SharedVfxDoc,
    workspace: Arc<Workspace>,
}

impl VfxPlugin {
    pub fn new(doc: SharedVfxDoc, workspace: Arc<Workspace>) -> Self {
        Self {
            desc: vfx_descriptor(),
            doc,
            workspace,
        }
    }
}

impl EnginePlugin for VfxPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_vfx_tools(&mut seam, self.doc.clone(), self.workspace.clone());
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "vfx".into(),
                title: "VFX-Graph".into(),
                capabilities: vec!["vfx.get".into(), "vfx.play".into()],
                default_visible: true,
            },
        )
    }
}

/// Alle Editier-Werkzeuge des VFX-Panels an die Naht anmelden
/// (doppelte Adressierbarkeit: was das Panel malt, ruft die Agentin).
pub fn register_vfx_tools(seam: &mut Seam, doc: SharedVfxDoc, workspace: Arc<Workspace>) {
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::simple("vfx.get", "Graph, Auswahl und Vorschau-Stand"),
            move |_| Ok(lock(&d)?.zustand()),
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.node.add",
                "Knoten anhängen: 'typ' plus Felder oder volles 'modul'-Objekt",
                json!({ "typ": "object", "felder": { "typ": { "typ": "string" } } }),
            ),
            move |args| {
                let m = modul_aus_args(&args)?;
                let id = lock(&d)?.knoten_anhängen(m);
                Ok(json!({ "id": id }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.node.set",
                "Knoten ersetzen (Id bleibt, Kanten bleiben)",
                json!({ "typ": "object", "felder": { "id": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = args
                    .get("id")
                    .and_then(|v| v.as_u64())
                    .ok_or("'id' fehlt")? as u32;
                let m = modul_aus_args(&args)?;
                lock(&d)?.knoten_setzen(id, m)?;
                Ok(json!({ "ok": true, "id": id }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.node.remove",
                "Knoten und seine Kanten löschen",
                json!({ "typ": "object", "felder": { "id": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = args
                    .get("id")
                    .and_then(|v| v.as_u64())
                    .ok_or("'id' fehlt")? as u32;
                lock(&d)?.knoten_entfernen(id)?;
                Ok(json!({ "ok": true }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.link",
                "Pin an Pin knüpfen (from → to)",
                json!({ "typ": "object", "felder": {
                    "from": { "typ": "integer" }, "to": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let from = args
                    .get("from")
                    .and_then(|v| v.as_u64())
                    .ok_or("'from' fehlt")? as u32;
                let to = args
                    .get("to")
                    .and_then(|v| v.as_u64())
                    .ok_or("'to' fehlt")? as u32;
                lock(&d)?.verknüpfen(from, to);
                Ok(json!({ "ok": true }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.unlink",
                "Kante lösen",
                json!({ "typ": "object", "felder": {
                    "from": { "typ": "integer" }, "to": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let from = args
                    .get("from")
                    .and_then(|v| v.as_u64())
                    .ok_or("'from' fehlt")? as u32;
                let to = args
                    .get("to")
                    .and_then(|v| v.as_u64())
                    .ok_or("'to' fehlt")? as u32;
                lock(&d)?.entknüpfen(from, to);
                Ok(json!({ "ok": true }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.select",
                "Knoten auswählen (ohne Id: Auswahl leeren)",
                json!({ "typ": "object", "felder": { "id": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = args.get("id").and_then(|v| v.as_u64()).map(|v| v as u32);
                lock(&d)?.auswählen(id);
                Ok(json!({ "selected": id }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::simple("vfx.validate", "Graph kompilieren, ohne zu spielen"),
            move |_| match lock(&d)?.validieren() {
                Ok(lenge) => Ok(json!({ "ok": true, "kette": lenge })),
                Err(e) => Err(e),
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::simple("vfx.play", "Graph in der Vorschau abspielen"),
            move |_| {
                let platz = lock(&d)?.abspielen()?;
                Ok(json!({ "platz": platz }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.stop",
                "Vorschau-Platz stillstellen (ohne Id: alle)",
                json!({ "typ": "object", "felder": { "id": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = args.get("id").and_then(|v| v.as_u64()).map(|v| v as u32);
                let n = lock(&d)?.stoppen(id);
                Ok(json!({ "gestoppt": n }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.step",
                "Vorschau einen festen Takt weiterschalten",
                json!({ "typ": "object", "felder": { "dt": { "typ": "number" } } }),
            ),
            move |args| {
                let dt = args
                    .get("dt")
                    .and_then(|v| v.as_f64())
                    .map(|v| v as f32)
                    .unwrap_or(VORSCHAU_DT);
                let n = lock(&d)?.schritt(dt);
                Ok(json!({ "teilchen": n }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "vfx.save",
                "Graph als JSON-Dokument in den Workspace schreiben",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let text = serde_json::to_string_pretty(&lock(&d)?.graph)
                    .map_err(|e| format!("serialisieren: {e}"))?;
                std::fs::write(&pfad, text).map_err(|e| format!("schreiben: {e}"))?;
                Ok(json!({ "ok": true, "pfad": raw }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "vfx.load",
                "Graph-Dokument laden (nur gültige Graphen ersetzen den Stand)",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = workspace.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|e| format!("lesen: {e}"))?;
                let graph: FxGraph =
                    serde_json::from_str(&text).map_err(|e| format!("parsen: {e}"))?;
                graph.compile().map_err(|e| format!("ungültig: {e}"))?;
                let mut doc = lock(&d)?;
                doc.graph = graph;
                doc.auswählen(None);
                Ok(json!({ "ok": true, "knoten": doc.graph.nodes.len() }))
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::CapabilityRegistry;

    fn registry() -> (CapabilityRegistry, SharedVfxDoc, Arc<Workspace>) {
        let mut reg = CapabilityRegistry::new();
        let doc: SharedVfxDoc = Arc::new(Mutex::new(VfxDoc::new()));
        let ws = Arc::new(Workspace::new(std::env::temp_dir()));
        {
            use re_plugin::DirectDock;
            let mut dock = DirectDock(&mut reg);
            let mut seam = Seam::new(&mut dock, vfx_descriptor());
            register_vfx_tools(&mut seam, Arc::clone(&doc), ws.clone());
        }
        (reg, doc, ws)
    }

    fn brunnen() -> Value {
        json!({ "typ": "emit", "rate": 60.0, "burst": 8, "life": [0.8, 1.6] })
    }

    #[test]
    fn vfx_werkzeuge_sind_adressierbar() {
        let (reg, _, _) = registry();
        for name in [
            "vfx.get",
            "vfx.node.add",
            "vfx.node.set",
            "vfx.node.remove",
            "vfx.link",
            "vfx.unlink",
            "vfx.select",
            "vfx.validate",
            "vfx.play",
            "vfx.stop",
            "vfx.step",
            "vfx.save",
            "vfx.load",
        ] {
            assert!(reg.has(name), "fehlt: {name}");
        }
    }

    #[test]
    fn bearbeiten_ueber_registry_und_vorschau() {
        let (reg, _, _) = registry();
        let e = reg.call("vfx.node.add", brunnen()).unwrap()["id"]
            .as_u64()
            .unwrap();
        let g = reg
            .call("vfx.node.add", json!({ "typ": "gravity" }))
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        reg.call("vfx.link", json!({ "from": e, "to": g })).unwrap();
        assert_eq!(
            reg.call("vfx.validate", json!({})).unwrap()["kette"],
            json!(2)
        );
        // Ohne Kante wäre es ein Verwaisungsfehler.
        reg.call("vfx.unlink", json!({ "from": e, "to": g }))
            .unwrap();
        assert!(reg.call("vfx.validate", json!({})).is_err());
        reg.call("vfx.link", json!({ "from": e, "to": g })).unwrap();
        reg.call("vfx.play", json!({})).unwrap();
        let mut teilchen = 0.0;
        for _ in 0..30 {
            teilchen = reg.call("vfx.step", json!({ "dt": 1.0 / 60.0 })).unwrap()["teilchen"]
                .as_f64()
                .unwrap();
        }
        assert!(teilchen > 0.0, "Vorschau muss Teilchen zeigen");
        reg.call("vfx.stop", json!({})).unwrap();
    }

    #[test]
    fn ungueltiges_dokument_veraendert_den_stand_nicht() {
        let (reg, _, _) = registry();
        reg.call("vfx.node.add", brunnen()).unwrap();
        let vorher = reg.call("vfx.get", json!({})).unwrap()["knoten"].clone();
        // Kaputter Graph: zwei Emittenten.
        let kaputt = json!({ "nodes": [
            { "id": 0, "module": { "Emit": Emitter::default() } },
            { "id": 1, "module": { "Emit": Emitter::default() } }
        ], "links": [] });
        let text = serde_json::to_string(&kaputt).unwrap();
        let pfad = std::env::temp_dir().join(format!("re_vfx_kaputt_{}.json", std::process::id()));
        std::fs::write(&pfad, &text).unwrap();
        let err = reg.call("vfx.load", json!({ "path": pfad.to_str().unwrap() }));
        let _ = std::fs::remove_file(&pfad);
        assert!(err.is_err(), "Graph mit zwei Emittenten muss ablehnen");
        assert_eq!(reg.call("vfx.get", json!({})).unwrap()["knoten"], vorher);
    }

    #[test]
    fn speichern_und_laden_ist_verlustfrei() {
        let (reg, _, _) = registry();
        let e = reg.call("vfx.node.add", brunnen()).unwrap()["id"]
            .as_u64()
            .unwrap();
        let r = reg
            .call(
                "vfx.node.add",
                json!({ "typ": "color_ramp", "keys": [
                    [0.0, 1.0, 0.6, 0.1, 1.0], [0.55, 0.9, 0.1, 0.05, 0.8], [1.0, 0.05, 0.05, 0.1, 0.0]
                ] }),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        reg.call("vfx.link", json!({ "from": e, "to": r })).unwrap();
        let name = format!("re_vfx_dok_{}.json", std::process::id());
        reg.call("vfx.save", json!({ "path": &name })).unwrap();
        // Stand löschen, dann laden: muss identisch zurückkommen.
        let zwischen = reg.call("vfx.get", json!({})).unwrap();
        reg.call("vfx.node.remove", json!({ "id": r })).unwrap();
        reg.call("vfx.node.remove", json!({ "id": e })).unwrap();
        assert_eq!(reg.call("vfx.get", json!({})).unwrap()["knoten"], json!(0));
        reg.call("vfx.load", json!({ "path": &name })).unwrap();
        let wieder = reg.call("vfx.get", json!({})).unwrap();
        assert_eq!(wieder["graph"], zwischen["graph"], "Dokument-Rundreise");
        let _ = std::fs::remove_file(std::env::temp_dir().join(&name));
    }

    #[test]
    fn vorschau_spiegelt_die_engine_bytegenau() {
        // Zwei Wege, derselbe Kern: Registry-Editor gegen direkte Kette.
        let (reg, doc, _) = registry();
        let e = reg.call("vfx.node.add", brunnen()).unwrap()["id"]
            .as_u64()
            .unwrap();
        let s = reg
            .call(
                "vfx.node.add",
                json!({ "typ": "size_ramp", "keys": [[0.0, 0.4], [1.0, 0.02]] }),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        reg.call("vfx.link", json!({ "from": e, "to": s })).unwrap();
        reg.call("vfx.play", json!({})).unwrap();

        let mut direkt = FxWorld::new(re_vfx::FxCfg::default());
        direkt.play(vec![
            Module::Emit(Emitter {
                rate: 60.0,
                burst: 8,
                life: [0.8, 1.6],
                ..Emitter::default()
            }),
            Module::SizeRamp {
                curve: Curve {
                    keys: vec![
                        Key { t: 0.0, value: 0.4 },
                        Key {
                            t: 1.0,
                            value: 0.02,
                        },
                    ],
                },
            },
        ]);

        for _ in 0..40 {
            reg.call("vfx.step", json!({ "dt": 1.0 / 60.0 })).unwrap();
            direkt.step(1.0 / 60.0);
        }
        let editor = doc.lock().unwrap().preview.charge_bytes().to_vec();
        assert!(!editor.is_empty());
        assert_eq!(
            editor,
            direkt.charge_bytes(),
            "Editor-Vorschau = Engine-Kern"
        );
    }
}
