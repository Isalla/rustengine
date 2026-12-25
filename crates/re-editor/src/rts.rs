//! RTS-Vertikale (Signatur-Kiste): die erste spielbare Scheibe, die den
//! ganzen Rundlauf uebt — von der Auswahl über den Befehl bis zum
//! Eintauchen in die Einheit und zurück.
//!
//! Die Signatur der Engine ist der nahtlose Blickwechsel: Strategie-
//! Übersichtsicht und Ego-Sicht auf derselben Welt, ohne Ladeschirm.
//! Dieses Modul hält den Spielkern, den dieser Wechsel braucht, als
//! reine CPU-Simulation hinter `rts.`-Türen:
//!
//! - ein Roster von Einheiten auf einem Navigations-Raster,
//! - Auswahl (Punkt, Rechteck, Kennung),
//! - Befehle: der Navigations-A* plant jedem Ausgewählten einen Pfad,
//! - ein Takt, der die Pfade abgeht (gleiche dt-Folge → gleicher Lauf),
//! - und die Handoff-Übergabe selbst: `rts.tauche` hängt die Kamera an
//!   eine Einheit (`re_world::ego`), `rts.ueberblick` gibt sie zurück.
//!
//! Alles ist Laufzeit — wie bei `behavior.*` und `prof.*` schreibt
//! dieser Kern niemals Historie. Die interaktive Hälfte (Mauszeiger im
//! Viewport, spielbarer Demo-Modus) liegt bewusst noch außerhalb;
//! docs/rts.md hält das ehrlich fest.

use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_plugin::{EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION};
use re_world::ego::{ControlMode, EgoConfig, EgoHandoff, HandoffEvent};
use serde_json::{json, Value};

use crate::nav::NavGrid;

/// Gehgeschwindigkeit aller Einheiten (Meter pro Sekunde) — eine Zahl,
/// kein Feintuning: die Scheibe uebt den Rundlauf, nicht die Balance.
pub const SCHNITT: f64 = 2.0;

/// Groesse des Ereignis-Rings in der Scheibe.
const EREIGNIS_KAP: usize = 32;

/// Eine Einheit der Scheibe.
#[derive(Clone, Debug)]
pub struct Einheit {
    pub id: u32,
    pub name: String,
    pub x: f64,
    pub z: f64,
    /// Der laufende Marschpfad (naechster Punkt zuerst); leer = steht.
    pub pfad: Vec<[f64; 2]>,
}

impl Einheit {
    fn unterwegs(&self) -> bool {
        !self.pfad.is_empty()
    }
}

/// Die Scheibe: Raster, Roster, Auswahl und die Handoff-Uebergabe.
pub struct Scheibe {
    raster: NavGrid,
    einheiten: Vec<Einheit>,
    waehl: BTreeSet<u32>,
    naechste_id: u32,
    takt: u64,
    /// Die Uebergabe lebt, sobald zum ersten Mal getaucht wurde; ihr
    /// Anker traegt die freie Strategie-Kamera.
    ego: Option<EgoHandoff>,
    /// Die Einheit, der die Ego-Kamera folgt.
    ego_einheit: Option<u32>,
    ereignisse: VecDeque<String>,
}

impl Default for Scheibe {
    fn default() -> Self {
        Self {
            raster: NavGrid::new(64, 64, 1.0, [0.0, 0.0]),
            einheiten: Vec::new(),
            waehl: BTreeSet::new(),
            naechste_id: 0,
            takt: 0,
            ego: None,
            ego_einheit: None,
            ereignisse: VecDeque::new(),
        }
    }
}

impl Scheibe {
    /// Eine Einheit aufnehmen; liefert ihre Kennung.
    pub fn hinzufuegen(&mut self, name: &str, x: f64, z: f64) -> u32 {
        let id = self.naechste_id;
        self.naechste_id += 1;
        self.einheiten.push(Einheit {
            id,
            name: name.to_string(),
            x,
            z,
            pfad: Vec::new(),
        });
        id
    }

    /// Ereignis in den Ring legen (aeltestes weicht).
    pub fn melde(&mut self, text: &str) {
        if self.ereignisse.len() == EREIGNIS_KAP {
            self.ereignisse.pop_front();
        }
        self.ereignisse.push_back(text.to_string());
    }

    /// Einen Takt gehen: alle Pfade abarbeiten; liefert die Kennungen
    /// der Einheiten, die in diesem Takt ankamen. Gleiche `dt`-Folge →
    /// gleiche Welt (Determinismus-Doktrin, feste Roster-Reihenfolge).
    pub fn gehe(&mut self, dt: f64) -> Vec<u32> {
        self.takt += 1;
        let schritt = SCHNITT * dt;
        let mut ankuenfte = Vec::new();
        for e in &mut self.einheiten {
            if e.pfad.is_empty() {
                continue;
            }
            while !e.pfad.is_empty() {
                let ziel = e.pfad[0];
                let dx = ziel[0] - e.x;
                let dz = ziel[1] - e.z;
                let entfernung = (dx * dx + dz * dz).sqrt();
                if entfernung <= schritt {
                    e.x = ziel[0];
                    e.z = ziel[1];
                    e.pfad.remove(0);
                } else {
                    e.x += dx / entfernung * schritt;
                    e.z += dz / entfernung * schritt;
                    break;
                }
            }
            if e.pfad.is_empty() {
                ankuenfte.push(e.id);
            }
        }
        ankuenfte
    }

    /// Die Ansicht, die die Uebergabe gerade zeigt: Wort, Blende
    /// 0..=1 und wem die Eingaben gerade gehören.
    pub fn ansicht(&self) -> (&'static str, f64, &'static str) {
        match &self.ego {
            None => ("ueberblick", 1.0, "kamera"),
            Some(ego) => {
                let ansicht = match ego.mode() {
                    ControlMode::Strategy if ego.is_transitioning() => "ueberblendung",
                    ControlMode::Strategy => "ueberblick",
                    ControlMode::Ego if ego.is_transitioning() => "ueberblendung",
                    ControlMode::Ego => "ego",
                };
                let eigner = match ego.input_owner() {
                    re_world::ego::InputOwner::Camera => "kamera",
                    re_world::ego::InputOwner::Unit => "einheit",
                };
                (ansicht, ego.progress(), eigner)
            }
        }
    }
}

/// Shared-Handle fuer Tueren und spaetere Panel-Hand.
pub type SharedScheibe = Arc<Mutex<Scheibe>>;

fn lock_scheibe(s: &SharedScheibe) -> Result<MutexGuard<'_, Scheibe>, String> {
    s.lock().map_err(|_| "Scheiben-Sperre vergiftet".to_string())
}

/// Die selbstauskunftende Naht fuer dieses Plugin (ADR-0007).
pub fn rts_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-rts-editor".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "rts.".into(),
        summary: "RTS-Vertikale: Auswahl, Befehle, Takt und die \
                  Strategie-Ego-Uebergabe als spielbarer Rundlauf"
            .into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): die `rts.`-Werkzeuge.
pub struct RtsPlugin {
    desc: PluginDescriptor,
    scheibe: SharedScheibe,
}

impl RtsPlugin {
    pub fn new(scheibe: SharedScheibe) -> Self {
        Self {
            desc: rts_descriptor(),
            scheibe,
        }
    }
}

impl EnginePlugin for RtsPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels: _,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_rts_tools(&mut seam, self.scheibe.clone());
        Ok(())
    }
}

fn wert_vec2(w: &Value) -> Option<[f64; 2]> {
    let a = w.as_array()?;
    if a.len() != 2 {
        return None;
    }
    let x = a[0].as_f64()?;
    let z = a[1].as_f64()?;
    if !x.is_finite() || !z.is_finite() {
        return None;
    }
    Some([x, z])
}

fn stand_json(s: &Scheibe) -> Value {
    let (ansicht, blend, eigner) = s.ansicht();
    json!({
        "takt": s.takt,
        "raster": {
            "spalten": s.raster.columns,
            "zeilen": s.raster.rows,
            "zelle": s.raster.cell,
            "verriegelt": s.raster.blocked_count(),
        },
        "einheiten": s.einheiten.iter().map(|e| json!({
            "id": e.id,
            "name": e.name,
            "x": e.x,
            "z": e.z,
            "unterwegs": e.unterwegs(),
            "pfad": e.pfad.len(),
        })).collect::<Vec<_>>(),
        "gewaehlt": s.waehl.iter().collect::<Vec<_>>(),
        "ansicht": {
            "ansicht": ansicht,
            "blend": blend,
            "eingaben": eigner,
        },
        "ereignisse": s.ereignisse.iter().collect::<Vec<_>>(),
    })
}

/// Haengt die RTS-Werkzeuge an die Naht.
pub fn register_rts_tools(seam: &mut Seam, scheibe: SharedScheibe) {
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.aufbau",
                "Die Scheibe neu legen: 'raster' {spalten,zeilen,zelle,\
                 riegel:[[x0,z0,x1,z1],..]} und 'einheiten' [{name,x,z},..] —\
                 ohne Argumente steht die Musterscheibe (64×64, drei Einheiten)",
                json!({ "typ": "object", "felder": {
                    "raster": { "typ": "object" },
                    "einheiten": { "typ": "array" }
                } }),
            ),
            move |args| {
                let raster = args.get("raster");
                let spalten = raster
                    .and_then(|r| r.get("spalten"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(64);
                let zeilen = raster
                    .and_then(|r| r.get("zeilen"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(64);
                let zelle = raster
                    .and_then(|r| r.get("zelle"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0);
                if !(4..=512).contains(&spalten) || !(4..=512).contains(&zeilen) {
                    return Err("Raster muss 4..=512 Spalten und Zeilen haben".to_string());
                }
                if !(zelle.is_finite() && (0.25..=10.0).contains(&zelle)) {
                    return Err("'zelle' muss in 0.25..=10 liegen".to_string());
                }
                let mut neu = Scheibe {
                    raster: NavGrid::new(spalten as u32, zeilen as u32, zelle as f32, [0.0, 0.0]),
                    ..Default::default()
                };
                if let Some(iegel) = raster
                    .and_then(|r| r.get("riegel"))
                    .and_then(|v| v.as_array())
                {
                    for balken in iegel {
                        let zahlen: Vec<u32> = balken
                            .as_array()
                            .filter(|a| a.len() == 4)
                            .map(|a| {
                                a.iter()
                                    .filter_map(|z| z.as_u64().and_then(|z| u32::try_from(z).ok()))
                                    .collect()
                            })
                            .filter(|v: &Vec<u32>| v.len() == 4)
                            .unwrap_or_default();
                        if zahlen.len() != 4 {
                            return Err("riegel braucht [x0,z0,x1,z1] als ganze Zahlen".to_string());
                        }
                        neu.raster
                            .block_rect([zahlen[0], zahlen[1]], [zahlen[2], zahlen[3]]);
                    }
                }
                let liste: Vec<Value> = match args.get("einheiten") {
                    Some(liste) => liste
                        .as_array()
                        .filter(|a| a.len() <= 64)
                        .cloned()
                        .ok_or_else(|| {
                            "'einheiten' braucht eine Liste von hoechstens 64 Einheiten"
                                .to_string()
                        })?,
                    None => vec![
                        json!({ "name": "Spaeher", "x": 8.0, "z": 8.0 }),
                        json!({ "name": "Bauer", "x": 16.0, "z": 8.0 }),
                        json!({ "name": "Schmied", "x": 8.0, "z": 16.0 }),
                    ],
                };
                for roh in &liste {
                    let name = roh
                        .get("name")
                        .and_then(|v| v.as_str())
                        .filter(|t| !t.is_empty() && t.chars().count() <= 24)
                        .ok_or_else(|| "Einheit braucht 'name' (1..=24 Zeichen)".to_string())?;
                    let x = roh
                        .get("x")
                        .and_then(|v| v.as_f64())
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| format!("Einheit '{name}' braucht endliches 'x'"))?;
                    let z = roh
                        .get("z")
                        .and_then(|v| v.as_f64())
                        .filter(|v| v.is_finite())
                        .ok_or_else(|| format!("Einheit '{name}' braucht endliches 'z'"))?;
                    if x < 0.0
                        || z < 0.0
                        || x > spalten as f64 * zelle
                        || z > zeilen as f64 * zelle
                    {
                        return Err(format!("Einheit '{name}' liegt ausserhalb des Rasters"));
                    }
                    neu.hinzufuegen(name, x, z);
                }
                let anzahl = neu.einheiten.len();
                *lock_scheibe(&s)? = neu;
                Ok(json!({ "einheiten": anzahl, "spalten": spalten, "zeilen": zeilen }))
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::simple(
                "rts.stand",
                "Den Stand der Scheibe: Raster, Roster, Auswahl, Ansicht, Ereignisse",
            ),
            move |_| {
                let sp = lock_scheibe(&s)?;
                Ok(stand_json(&sp))
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.waehle",
                "Auswaehlen: 'ids' [..], 'punkt' [x,z] (mit 'radius', \
                 default 2.0) oder 'rechteck' [x0,z0,x1,z1]",
                json!({ "typ": "object", "felder": {
                    "ids": { "typ": "array" },
                    "punkt": { "typ": "array" },
                    "rechteck": { "typ": "array" },
                    "radius": { "typ": "number" }
                } }),
            ),
            move |args| {
                let mut sp = lock_scheibe(&s)?;
                let mut neu = BTreeSet::new();
                if let Some(ids) = args.get("ids").and_then(|v| v.as_array()) {
                    for roh in ids {
                        let id = roh
                            .as_u64()
                            .and_then(|z| u32::try_from(z).ok())
                            .ok_or_else(|| "'ids' verlangt ganze Kennungen".to_string())?;
                        if !sp.einheiten.iter().any(|e| e.id == id) {
                            return Err(format!("Einheit {id} existiert nicht"));
                        }
                        neu.insert(id);
                    }
                } else if let Some(punkt) = args.get("punkt").and_then(wert_vec2) {
                    let radius = args
                        .get("radius")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(2.0);
                    if !(radius.is_finite() && radius > 0.0 && radius <= 64.0) {
                        return Err("'radius' muss in (0..=64] liegen".to_string());
                    }
                    for e in &sp.einheiten {
                        let dx = e.x - punkt[0];
                        let dz = e.z - punkt[1];
                        if (dx * dx + dz * dz).sqrt() <= radius {
                            neu.insert(e.id);
                        }
                    }
                } else if let Some(eckig) = args
                    .get("rechteck")
                    .and_then(|v| v.as_array())
                    .filter(|a| a.len() == 4)
                {
                    let zahlen: Vec<f64> = eckig.iter().filter_map(|z| z.as_f64()).collect();
                    if zahlen.len() != 4 || !zahlen.iter().all(|z| z.is_finite()) {
                        return Err("'rechteck' braucht [x0,z0,x1,z1]".to_string());
                    }
                    let (x0, x1) = (zahlen[0].min(zahlen[2]), zahlen[0].max(zahlen[2]));
                    let (z0, z1) = (zahlen[1].min(zahlen[3]), zahlen[1].max(zahlen[3]));
                    for e in &sp.einheiten {
                        if e.x >= x0 && e.x <= x1 && e.z >= z0 && e.z <= z1 {
                            neu.insert(e.id);
                        }
                    }
                } else {
                    return Err("braucht 'ids', 'punkt' oder 'rechteck'".to_string());
                }
                let anzahl = neu.len();
                sp.waehl = neu;
                Ok(json!({ "gewaehlt": anzahl }))
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.befehl",
                "Marschbefehl an alle Ausgewaehlten: 'ziel' [x,z] — der \
                 Navigations-A* plant jedem einen Pfad",
                json!({ "typ": "object", "felder": { "ziel": { "typ": "array" } } }),
            ),
            move |args| {
                let ziel = args
                    .get("ziel")
                    .and_then(wert_vec2)
                    .ok_or_else(|| "Parameter 'ziel' [x,z] fehlt".to_string())?;
                let mut sp = lock_scheibe(&s)?;
                if sp.waehl.is_empty() {
                    return Err("niemand gewaehlt — erst rts.waehle".to_string());
                }
                // Erst planen (unveraenderlicher Blick), dann legen:
                // der Roster laeuft in Kennungsreihenfolge, der Plan auch.
                let plaene: Vec<(u32, Option<Vec<[f32; 2]>>)> = sp
                    .einheiten
                    .iter()
                    .filter(|e| sp.waehl.contains(&e.id))
                    .map(|e| {
                        let pfad = sp
                            .raster
                            .find_path([e.x as f32, e.z as f32], [ziel[0] as f32, ziel[1] as f32]);
                        (e.id, pfad)
                    })
                    .collect();
                let mut geplant = 0usize;
                let mut unerreichtbar = Vec::new();
                for (id, pfad) in plaene {
                    match pfad {
                        Some(pfad) => {
                            if let Some(e) = sp.einheiten.iter_mut().find(|e| e.id == id) {
                                e.pfad = pfad.into_iter().map(|p| [p[0] as f64, p[1] as f64]).collect();
                            }
                            geplant += 1;
                        }
                        None => unerreichtbar.push(id),
                    }
                }
                sp.melde(&format!(
                    "befehl: {geplant} geplant, {} unerreichbar",
                    unerreichtbar.len()
                ));
                Ok(json!({ "geplant": geplant, "unerreichbar": unerreichtbar }))
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.takt",
                "Einen Takt gehen: 'dt' (0..=2 Sekunden) — alle Pfade \
                 werden abgelaufen, Ankünfte gemeldet",
                json!({ "typ": "object", "felder": { "dt": { "typ": "number" } } }),
            ),
            move |args| {
                let dt = args
                    .get("dt")
                    .and_then(|v| v.as_f64())
                    .filter(|d| *d >= 0.0 && *d <= 2.0)
                    .ok_or_else(|| "Parameter 'dt' (0..=2) fehlt".to_string())?;
                let mut sp = lock_scheibe(&s)?;
                let ankuenfte = sp.gehe(dt);
                for id in &ankuenfte {
                    let name = sp
                        .einheiten
                        .iter()
                        .find(|e| e.id == *id)
                        .map(|e| e.name.clone())
                        .unwrap_or_default();
                    sp.melde(&format!("{name} ist angekommen"));
                }
                // In Ego-Sicht folgt die Uebergabe ihrer Einheit nach.
                let ziel = match sp.ego_einheit {
                    Some(id) => sp.einheiten.iter().find(|e| e.id == id).map(|e| [e.x, e.z]),
                    None => None,
                };
                if let Some(ort) = ziel {
                    if let Some(ego) = sp.ego.as_mut() {
                        if ego.mode() == ControlMode::Ego {
                            ego.set_unit_position(glam::Vec2::new(ort[0] as f32, ort[1] as f32));
                        }
                    }
                }
                Ok(json!({ "takt": sp.takt, "angekommen": ankuenfte }))
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.tauche",
                "In eine Einheit eintauchen: 'id' — die Kamera gleitet \
                 von der Übersicht an sie heran (re-world-Handoff)",
                json!({ "typ": "object", "felder": { "id": { "typ": "integer" } } }),
            ),
            move |args| {
                let id = args
                    .get("id")
                    .and_then(|v| v.as_u64())
                    .and_then(|z| u32::try_from(z).ok())
                    .ok_or_else(|| "Parameter 'id' fehlt".to_string())?;
                let mut sp = lock_scheibe(&s)?;
                let (ort, name) = match sp.einheiten.iter().find(|e| e.id == id) {
                    Some(e) => ([e.x, e.z], e.name.clone()),
                    None => return Err(format!("Einheit {id} existiert nicht")),
                };
                let anker = glam::Vec2::new(
                    sp.raster.columns as f32 * sp.raster.cell / 2.0,
                    sp.raster.rows as f32 * sp.raster.cell / 2.0,
                );
                let ego = sp
                    .ego
                    .get_or_insert_with(|| EgoHandoff::new(EgoConfig { duration: 1.2 }, anker));
                ego.set_unit_position(glam::Vec2::new(ort[0] as f32, ort[1] as f32));
                let blende = ego.attach();
                sp.ego_einheit = Some(id);
                sp.melde(&format!("getaucht: {name}"));
                let (ansicht, blend, _) = sp.ansicht();
                Ok(json!({
                    "getaucht": id,
                    "ueberblendung": blende,
                    "ansicht": ansicht,
                    "blend": blend,
                }))
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.faden",
                "Die Uebergabe weiterspinnen: 'dt' (0..=2) — liefert das \
                 Ereignis ('angesetzt'/'entlassen'), wenn eine Blende endet",
                json!({ "typ": "object", "felder": { "dt": { "typ": "number" } } }),
            ),
            move |args| {
                let dt = args
                    .get("dt")
                    .and_then(|v| v.as_f64())
                    .filter(|d| *d >= 0.0 && *d <= 2.0)
                    .ok_or_else(|| "Parameter 'dt' (0..=2) fehlt".to_string())?;
                let mut sp = lock_scheibe(&s)?;
                let ego = sp
                    .ego
                    .as_mut()
                    .ok_or_else(|| "keine Uebergabe — erst rts.tauche".to_string())?;
                let mut ereignis = Value::Null;
                if let Some(ev) = ego.update(dt) {
                    let wort = match ev {
                        HandoffEvent::Attached => "angesetzt",
                        HandoffEvent::Released => "entlassen",
                    };
                    ereignis = json!(wort);
                }
                let (ansicht, blend, eigner) = sp.ansicht();
                if ereignis.is_string() {
                    sp.melde(ereignis.as_str().unwrap_or_default());
                }
                Ok(json!({
                    "ereignis": ereignis,
                    "ansicht": ansicht,
                    "blend": blend,
                    "eingaben": eigner,
                }))
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::simple(
                "rts.ueberblick",
                "Zurueck zur Strategiekamera: die Blende gleitet an den freien Anker",
            ),
            move |_| {
                let mut sp = lock_scheibe(&s)?;
                let blende = match sp.ego.as_mut() {
                    Some(ego) => ego.release(),
                    None => return Err("keine Uebergabe — nichts abzugeben".to_string()),
                };
                sp.ego_einheit = None;
                sp.melde("zurueck zum ueberblick");
                let (ansicht, blend, eigner) = sp.ansicht();
                Ok(json!({
                    "ueberblendung": blende,
                    "ansicht": ansicht,
                    "blend": blend,
                    "eingaben": eigner,
                }))
            },
        );
    }
}

// ── Tests ──────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EditorContext;

    fn welt() -> EditorContext {
        EditorContext::new(glam::Vec3::ZERO)
    }

    #[test]
    fn rts_werkzeuge_sind_da_und_das_audit_gruen_bleibt() {
        let ctx = welt();
        for tuer in [
            "rts.aufbau",
            "rts.stand",
            "rts.waehle",
            "rts.befehl",
            "rts.takt",
            "rts.tauche",
            "rts.faden",
            "rts.ueberblick",
        ] {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
    }

    #[test]
    fn musterscheibe_steht_mit_roster_und_ohne_wahl() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["einheiten"].as_array().unwrap().len(), 3);
        assert!(stand["gewaehlt"].as_array().unwrap().is_empty());
        assert_eq!(stand["ansicht"]["ansicht"], json!("ueberblick"));
        assert_eq!(stand["raster"]["spalten"], json!(64));
    }

    #[test]
    fn auswahl_kennt_punkt_rechteck_und_kennung() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        let p = ctx
            .call("rts.waehle", json!({ "punkt": [8.0, 8.0], "radius": 1.0 }))
            .unwrap();
        assert_eq!(p["gewaehlt"], json!(1), "nur der Spaeher");
        let r = ctx
            .call("rts.waehle", json!({ "rechteck": [0.0, 0.0, 20.0, 20.0] }))
            .unwrap();
        assert_eq!(r["gewaehlt"], json!(3));
        let k = ctx.call("rts.waehle", json!({ "ids": [2] })).unwrap();
        assert_eq!(k["gewaehlt"], json!(1));
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["gewaehlt"][0], json!(2));
        assert!(ctx.call("rts.waehle", json!({ "ids": [99] })).is_err());
        assert!(ctx.call("rts.waehle", json!({})).is_err());
        assert!(ctx
            .call("rts.waehle", json!({ "punkt": [1.0], "radius": 2.0 }))
            .is_err());
    }

    #[test]
    fn befehl_marschiert_und_kommt_an() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        ctx.call("rts.waehle", json!({ "ids": [0] })).unwrap();
        let b = ctx.call("rts.befehl", json!({ "ziel": [40.0, 40.0] })).unwrap();
        assert_eq!(b["geplant"], json!(1));
        assert!(b["unerreichbar"].as_array().unwrap().is_empty());
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["einheiten"][0]["unterwegs"], json!(true));
        // 32×√2 m Diagonalpfad bei 2 m/s — nach 60 Sekunden Takt um Takt
        // muss der Weg zu Ende sein.
        for _ in 0..600 {
            ctx.call("rts.takt", json!({ "dt": 0.1 })).unwrap();
        }
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["einheiten"][0]["unterwegs"], json!(false));
        let x = stand["einheiten"][0]["x"].as_f64().unwrap();
        let z = stand["einheiten"][0]["z"].as_f64().unwrap();
        assert!((x - 40.0).abs() < 1.5 && (z - 40.0).abs() < 1.5, "zielnah: {x},{z}");
        let meldungen = stand["ereignisse"].as_array().unwrap();
        assert!(
            meldungen
                .iter()
                .any(|m| m.as_str().unwrap().contains("angekommen")),
            "{meldungen:?}"
        );
    }

    #[test]
    fn riegel_machen_das_ziel_zur_kunst() {
        let ctx = welt();
        ctx.call(
            "rts.aufbau",
            json!({
                "raster": { "spalten": 32, "zeilen": 32, "riegel": [[15, 0, 16, 31]] },
                "einheiten": [{ "name": "Grenzgaenger", "x": 4.0, "z": 16.0 }]
            }),
        )
        .unwrap();
        ctx.call("rts.waehle", json!({ "ids": [0] })).unwrap();
        // Ueber die ganze zugemauerte Wand: kein Pfad.
        let b = ctx.call("rts.befehl", json!({ "ziel": [28.0, 16.0] })).unwrap();
        assert_eq!(b["geplant"], json!(0));
        assert_eq!(b["unerreichbar"][0], json!(0));
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert!(stand["raster"]["verriegelt"].as_u64().unwrap() > 0);
    }

    #[test]
    fn rundlauf_von_der_uebersicht_in_die_einheit_und_zurueck() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // 1. Auswaehlen und befehligen.
        ctx.call("rts.waehle", json!({ "punkt": [8.0, 8.0], "radius": 1.0 }))
            .unwrap();
        ctx.call("rts.befehl", json!({ "ziel": [30.0, 8.0] })).unwrap();
        // 2. Eintauchen, die Blende faden bis der Eingabehalter wechselt.
        let t = ctx.call("rts.tauche", json!({ "id": 0 })).unwrap();
        assert_eq!(t["ueberblendung"], json!(true));
        assert_eq!(t["ansicht"], json!("ueberblendung"));
        let mut angesetzt = false;
        for _ in 0..20 {
            ctx.call("rts.takt", json!({ "dt": 0.1 })).unwrap();
            let f = ctx.call("rts.faden", json!({ "dt": 0.1 })).unwrap();
            if f["ereignis"] == json!("angesetzt") {
                assert_eq!(f["ansicht"], json!("ego"));
                angesetzt = true;
                break;
            }
        }
        assert!(angesetzt, "die Blende muss sich ansetzen");
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["ansicht"]["ansicht"], json!("ego"));
        assert_eq!(stand["ansicht"]["eingaben"], json!("einheit"));
        // 3. Zurueck zur Übersicht — dieselbe Welt, kein Neubau.
        let z = ctx.call("rts.ueberblick", json!({})).unwrap();
        assert_eq!(z["ansicht"], json!("ueberblendung"));
        let mut entlassen = false;
        for _ in 0..20 {
            let f = ctx.call("rts.faden", json!({ "dt": 0.1 })).unwrap();
            if f["ereignis"] == json!("entlassen") {
                entlassen = true;
                break;
            }
        }
        assert!(entlassen, "die Blende muss sich entlassen");
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["ansicht"]["ansicht"], json!("ueberblick"));
        assert_eq!(stand["ansicht"]["eingaben"], json!("kamera"));
        assert_eq!(stand["einheiten"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn zwei_laeufe_sind_bytegleich() {
        let a = welt();
        let b = welt();
        for ctx in [&a, &b] {
            ctx.call("rts.aufbau", json!({})).unwrap();
            ctx.call("rts.waehle", json!({ "rechteck": [0.0, 0.0, 64.0, 64.0] }))
                .unwrap();
            ctx.call("rts.befehl", json!({ "ziel": [48.0, 48.0] })).unwrap();
            for _ in 0..50 {
                ctx.call("rts.takt", json!({ "dt": 0.1 })).unwrap();
            }
        }
        assert_eq!(
            a.call("rts.stand", json!({})).unwrap(),
            b.call("rts.stand", json!({})).unwrap()
        );
    }

    #[test]
    fn rts_schreibt_niemals_historie_und_meckt_ehrlich() {
        let ctx = welt();
        let vor = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        ctx.call("rts.aufbau", json!({})).unwrap();
        ctx.call("rts.waehle", json!({ "ids": [1] })).unwrap();
        ctx.call("rts.befehl", json!({ "ziel": [5.0, 5.0] })).unwrap();
        ctx.call("rts.takt", json!({ "dt": 0.1 })).unwrap();
        let nach = ctx.call("editor.history", json!({})).unwrap()["anzahl"]
            .as_u64()
            .unwrap();
        assert_eq!(vor, nach, "Simulation ist kein Dokument");
        // Ehrliche Absagen.
        assert!(ctx.call("rts.takt", json!({})).is_err());
        assert!(ctx.call("rts.takt", json!({ "dt": -1.0 })).is_err());
        assert!(ctx.call("rts.takt", json!({ "dt": 99.0 })).is_err());
        assert!(ctx.call("rts.tauche", json!({ "id": 77 })).is_err());
        assert!(ctx
            .call("rts.aufbau", json!({ "raster": { "spalten": 2 } }))
            .is_err());
        assert!(ctx
            .call(
                "rts.aufbau",
                json!({ "einheiten": [{ "name": "", "x": 1.0, "z": 1.0 }] })
            )
            .is_err());
        // Eine frische Welt ohne Uebergabe sagt bei faden und ueberblick Nein.
        let frisch = welt();
        frisch.call("rts.aufbau", json!({})).unwrap();
        assert!(frisch.call("rts.faden", json!({ "dt": 0.1 })).is_err());
        assert!(frisch.call("rts.ueberblick", json!({})).is_err());
        assert!(frisch.call("rts.befehl", json!({ "ziel": [1.0, 1.0] })).is_err());
    }
}
