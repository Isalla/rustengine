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
//! - Auswahl (Punkt, Rechteck, Kennung, gespeicherte Gruppen 1..=9),
//! - Befehle: der Navigations-A* plant jedem Ausgewählten einen Pfad —
//!   über mehrere Wegpunkte und optional in gehaltener Formation,
//! - ein Takt, der die Pfade abgeht (gleiche dt-Folge → gleicher Lauf),
//! - und die Handoff-Übergabe selbst: `rts.tauche` hängt die Kamera an
//!   eine Einheit (`re_world::ego`), `rts.ueberblick` gibt sie zurück.
//!
//! Alles ist Laufzeit — wie bei `behavior.*` und `prof.*` schreibt
//! dieser Kern niemals Historie. Die Schau (`rts.schau`) choreographiert
//! den Rundlauf als Skript aus Tür-Aufrufen mit Zeitstempeln und pumpt
//! ihn mit festem 1/60-Takt. Die Maus findet über `rts.klick` zur Scheibe:
//! derselbe Pixelstrahl-Kern wie das Durchklick-Picking des Editors, vom
//! Viewport-Rahmen bei Links-Klick und Zug gerufen und bei Rechtsklick
//! als Befehl; die Zifferntasten rufen die Gruppen. Ein Panel (`rts`)
//! legt dieselbe Schau auf den Knopf: Start, Stopp, Neu, Stand und
//! Ereignis-Ring — wieder nur durch diese Türen. docs/rts.md hält das fest.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_plugin::{
    EnginePlugin, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_world::ego::{ControlMode, EgoConfig, EgoHandoff, HandoffEvent};
use serde_json::{json, Value};

use crate::nav::NavGrid;
use crate::scene_view::pixel_strahl;
use crate::EditorCamera;

/// Gehgeschwindigkeit aller Einheiten (Meter pro Sekunde) — eine Zahl,
/// kein Feintuning: die Scheibe uebt den Rundlauf, nicht die Balance.
pub const SCHNITT: f64 = 2.0;

/// Groesse des Ereignis-Rings in der Scheibe.
const EREIGNIS_KAP: usize = 32;

/// Der feste Takt der Schau (Sekunden): die Welt läuft unter dem
/// Vorhang in gleicher Schrittweite wie im Test — Bildrate egal.
const SCHA_TAKT: f64 = 1.0 / 60.0;

/// Wie viel Wanderezeit ein Rahmen höchstens nachholen darf (Pause,
/// Ruckler): das hält die Uhr nah an der Wirklichkeit, ohne Sprengung.
const SCHA_RAHMEN_KAPPE: f64 = 0.25;

/// Hoechstzahl Schritte einer Choreographie.
const SCHA_SCHRITTE_KAP: usize = 64;

/// Welche Türen ein Schau-Schritt treten darf — `rts.schau` selbst
/// nicht (kein Vorhang hinter dem Vorhang), `rts.aufbau` nicht
/// (die Scheibe wechselt man nicht mitten im Stück).
const SCHA_TUEREN: [&str; 9] = [
    "rts.waehle",
    "rts.klick",
    "rts.gruppe",
    "rts.befehl",
    "rts.halt",
    "rts.takt",
    "rts.tauche",
    "rts.faden",
    "rts.ueberblick",
];

/// Ein Schritt der Choreographie: zur Zeit `zeit` die Tür `tuer`
/// mit `argumente` treten.
struct Schritt {
    zeit: f64,
    tuer: String,
    argumente: Value,
}

/// Eine laufende Schau: Skript (nach Zeit sortiert), Uhr, Zeiger auf
/// den nächsten Schritt und der Rest des festen Takts.
pub struct Schauspiel {
    skript: Vec<Schritt>,
    naechster: usize,
    uhr: f64,
    rest: f64,
}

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
    /// gespeicherte Auswahl-Gruppen (Kennung -> Roster) — wie in
    /// klassichen RTS die Zifferntasten.
    gruppen: BTreeMap<u32, BTreeSet<u32>>,
    /// die laufende Schau (Vorhang), `None` = Handbetrieb
    schau: Option<Schauspiel>,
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
            gruppen: BTreeMap::new(),
            schau: None,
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
    s.lock()
        .map_err(|_| "Scheiben-Sperre vergiftet".to_string())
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
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_rts_tools(&mut seam, self.scheibe.clone());
        panels.add_panel(
            &self.desc,
            re_plugin::PanelSpec {
                id: "rts".into(),
                title: "RTS-Schau".into(),
                capabilities: vec!["rts.stand".into(), "rts.schau".into(), "rts.aufbau".into()],
                default_visible: false,
            },
        )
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
        "gruppen": s.gruppen.iter().map(|(n, g)| json!({
            "nr": n, "groesse": g.len(),
        })).collect::<Vec<_>>(),
        "schau": s.schau.as_ref().map(|c| json!({
            "uhr": c.uhr, "schritt": c.naechster, "schritte": c.skript.len(),
        })),
        "ansicht": {
            "ansicht": ansicht,
            "blend": blend,
            "eingaben": eigner,
        },
        "ereignisse": s.ereignisse.iter().collect::<Vec<_>>(),
    })
}

/// Das Stück, das ohne Wort vorgegeben wird: Auswahl, Formation,
/// Eintauchen, Zurückgabe, zweiter Marsch, Rechtsklick-Befehl, Halt —
/// der ganze Rundlauf in einer Choreographie.
fn muster_skript() -> Vec<Schritt> {
    let roh: [(f64, &str, Value); 9] = [
        (
            0.2,
            "rts.waehle",
            json!({ "rechteck": [0.0, 0.0, 64.0, 64.0] }),
        ),
        (0.6, "rts.gruppe", json!({ "nr": 1 })),
        (
            1.0,
            "rts.befehl",
            json!({ "ziel": [40.0, 40.0], "formation": true }),
        ),
        (6.0, "rts.tauche", json!({ "id": 0 })),
        (9.0, "rts.ueberblick", json!({})),
        (10.0, "rts.waehle", json!({ "gruppe": 1 })),
        (
            10.4,
            "rts.befehl",
            json!({ "ziel": [40.0, 8.0], "folge": [[8.0, 40.0]] }),
        ),
        (
            12.0,
            "rts.klick",
            json!({
                "modus": "befehl",
                "kamera": [8.0, 20.0, -12.0],
                "gier": 0.0,
                "nick": -1.0,
                "feld": [800.0, 600.0],
                "pixel": [799.0, 599.0],
            }),
        ),
        (20.0, "rts.halt", json!({})),
    ];
    roh.into_iter()
        .map(|(zeit, tuer, argumente)| Schritt {
            zeit,
            tuer: tuer.to_string(),
            argumente,
        })
        .collect()
}

/// Takt-Zahl aus einem Argument-Objekt (0..=2 Sekunden).
fn gelt_dt(args: &Value) -> Result<f64, String> {
    args.get("dt")
        .and_then(|v| v.as_f64())
        .filter(|d| *d >= 0.0 && *d <= 2.0)
        .ok_or_else(|| "Parameter 'dt' (0..=2) fehlt".to_string())
}

/// Kennung aus einem Argument-Objekt.
fn gelt_id(args: &Value) -> Result<u32, String> {
    args.get("id")
        .and_then(|v| v.as_u64())
        .and_then(|z| u32::try_from(z).ok())
        .ok_or_else(|| "Parameter 'id' fehlt".to_string())
}

/// Auswahlwerk — die Tür `rts.waehle`.
fn waehle_werk(sp: &mut Scheibe, args: &Value) -> Result<Value, String> {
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
        let radius = args.get("radius").and_then(|v| v.as_f64()).unwrap_or(2.0);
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
        neu = einheiten_im_rechteck(&sp.einheiten, [zahlen[0], zahlen[1], zahlen[2], zahlen[3]]);
    } else if args.get("gruppe").is_some() {
        let nr = args
            .get("gruppe")
            .and_then(|v| v.as_u64())
            .and_then(|z| u32::try_from(z).ok())
            .filter(|n| (1..=9).contains(n))
            .ok_or_else(|| "'gruppe' muss 1..=9 sein".to_string())?;
        let gemerkt = sp
            .gruppen
            .get(&nr)
            .ok_or_else(|| format!("Platz {nr} ist frei — nichts gerufen"))?
            .clone();
        // Verwaiste Kennungen (nach einem rts.aufbau) werden
        // still aussortiert — der Platz bleibt trotzdem belegbar.
        for id in gemerkt {
            if sp.einheiten.iter().any(|e| e.id == id) {
                neu.insert(id);
            }
        }
    } else {
        return Err("braucht 'ids', 'punkt', 'rechteck' oder 'gruppe'".to_string());
    }
    let anzahl = neu.len();
    sp.waehl = neu;
    Ok(json!({ "gewaehlt": anzahl }))
}

/// Gruppenwerk — die Tür `rts.gruppe`.
fn gruppe_werk(sp: &mut Scheibe, args: &Value) -> Result<Value, String> {
    match args.get("nr") {
        None => Ok(json!({
            "gruppen": sp.gruppen.iter().map(|(n, g)| json!({
                "nr": n, "groesse": g.len(),
            })).collect::<Vec<_>>(),
        })),
        Some(roh) => {
            let nr = roh
                .as_u64()
                .and_then(|z| u32::try_from(z).ok())
                .filter(|n| (1..=9).contains(n))
                .ok_or_else(|| "'nr' muss 1..=9 sein".to_string())?;
            if args.get("rufen").and_then(|v| v.as_bool()) == Some(true) {
                // Der Rufer (die Zifferntaste ohne Auswahl): der
                // belegte Platz wird zur Auswahl — ohne Belegung ist
                // der Ruf ehrlich leer.
                let beleg = sp
                    .gruppen
                    .get(&nr)
                    .ok_or_else(|| format!("gruppe {nr} ist leer"))?
                    .clone();
                let anzahl = beleg.len();
                sp.waehl = beleg;
                sp.melde(&format!("gruppe {nr}: {anzahl} gerufen"));
                return Ok(json!({
                    "nr": nr,
                    "gewaehlt": sp.waehl.iter().copied().collect::<Vec<_>>(),
                }));
            }
            if sp.waehl.is_empty() {
                return Err("niemand gewaehlt — nichts zu speichern".to_string());
            }
            let anzahl = sp.waehl.len();
            let gemerkt = sp.waehl.clone();
            sp.gruppen.insert(nr, gemerkt);
            sp.melde(&format!("gruppe {nr}: {anzahl} gemerkt"));
            Ok(json!({ "nr": nr, "groesse": anzahl }))
        }
    }
}

/// Befehlswerk — die Tür `rts.befehl`.
fn befehl_werk(sp: &mut Scheibe, args: &Value) -> Result<Value, String> {
    let ziel = args
        .get("ziel")
        .and_then(wert_vec2)
        .ok_or_else(|| "Parameter 'ziel' [x,z] fehlt".to_string())?;
    let mut beine = vec![ziel];
    if let Some(liste) = args.get("folge").and_then(|v| v.as_array()) {
        if liste.is_empty() {
            return Err("'folge' braucht mindestens einen Wegpunkt".to_string());
        }
        for roh in liste {
            beine.push(wert_vec2(roh).ok_or_else(|| "'folge' braucht [x,z]-Paare".to_string())?);
        }
    }
    let formation = args
        .get("formation")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if sp.waehl.is_empty() {
        return Err("niemand gewaehlt — erst rts.waehle".to_string());
    }
    marschiere(sp, &beine, formation, "befehl")
}

/// Der gemeinsame Marsch-Kern: jedem Ausgewaehlten ueber die Beine
/// einen A*-Pfad planen (erst Formations-Platz, bei Mauer davor der
/// nackte Wegpunkt) und legen. Meldet in Kennungsreihenfolge — die
/// Tuer `rts.befehl` ruft ihn, und der Rechtsklick-Befehl
/// (`rts.klick` mit `modus` "befehl") ruft denselben.
fn marschiere(
    sp: &mut Scheibe,
    beine: &[[f64; 2]],
    formation: bool,
    meldung: &str,
) -> Result<Value, String> {
    // Erst planen (unveraenderlicher Blick), dann legen:
    // der Roster laeuft in Kennungsreihenfolge, der Plan auch.
    let reihe: Vec<(u32, f64, f64)> = sp
        .einheiten
        .iter()
        .filter(|e| sp.waehl.contains(&e.id))
        .map(|e| (e.id, e.x, e.z))
        .collect();
    // Der Schwerpunkt der Auswahl — Ursprung der Relativordnung.
    let schwer = if formation {
        let n = reihe.len() as f64;
        [
            reihe.iter().map(|(_, x, _)| x).sum::<f64>() / n,
            reihe.iter().map(|(_, _, z)| z).sum::<f64>() / n,
        ]
    } else {
        [0.0, 0.0]
    };
    let mut plaene: Vec<(u32, Option<Vec<[f64; 2]>>)> = Vec::new();
    for (id, x, z) in &reihe {
        let abstand = if formation {
            [x - schwer[0], z - schwer[1]]
        } else {
            [0.0, 0.0]
        };
        let mut pfad: Vec<[f64; 2]> = Vec::new();
        let mut start = [*x, *z];
        let mut gescheitert = false;
        for bein in beine {
            // Erst der Formations-Platz, bei Mauer davor der
            // nackte Wegpunkt — beides feste Reihenfolge.
            let plaetze = [[bein[0] + abstand[0], bein[1] + abstand[1]], *bein];
            let mut geschaffte = None;
            for platz in &plaetze {
                if let Some(stueck) = sp.raster.find_path(
                    [start[0] as f32, start[1] as f32],
                    [platz[0] as f32, platz[1] as f32],
                ) {
                    geschaffte = Some((stueck, *platz));
                    break;
                }
            }
            match geschaffte {
                Some((stueck, platz)) => {
                    for (i, q) in stueck.into_iter().enumerate() {
                        // Der Anschluss an das vorige Bein wird
                        // nicht doppelt gegangen.
                        if i == 0 && !pfad.is_empty() {
                            continue;
                        }
                        pfad.push([q[0] as f64, q[1] as f64]);
                    }
                    start = platz;
                }
                None => {
                    gescheitert = true;
                    break;
                }
            }
        }
        plaene.push((*id, (!gescheitert).then_some(pfad)));
    }
    let mut geplant = 0usize;
    let mut unerreichtbar = Vec::new();
    for (id, pfad) in plaene {
        match pfad {
            Some(pfad) => {
                if let Some(e) = sp.einheiten.iter_mut().find(|e| e.id == id) {
                    e.pfad = pfad;
                }
                geplant += 1;
            }
            None => unerreichtbar.push(id),
        }
    }
    sp.melde(&format!(
        "{meldung}: {geplant} geplant, {} unerreichbar",
        unerreichtbar.len()
    ));
    Ok(json!({ "geplant": geplant, "unerreichbar": unerreichtbar }))
}

/// Haltwerk — die Tür `rts.halt`.
/// Die Roster-Ordnung ist das Gesetz: Einheiten im Welt-Rechteck
/// `[x0,z0,x1,z1]` (Ecken gleichgültig) in Kennungsordnung.
fn einheiten_im_rechteck(einheiten: &[Einheit], eckig: [f64; 4]) -> BTreeSet<u32> {
    let (x0, x1) = (eckig[0].min(eckig[2]), eckig[0].max(eckig[2]));
    let (z0, z1) = (eckig[1].min(eckig[3]), eckig[1].max(eckig[3]));
    einheiten
        .iter()
        .filter(|e| e.x >= x0 && e.x <= x1 && e.z >= z0 && e.z <= z1)
        .map(|e| e.id)
        .collect()
}

/// Dieselbe Kamera wie im Viewport, aus Daten gebaut: Position, Gier,
/// Nick und ein optional eigener Oeffnungswinkel — nacktes `fov` = 0
/// bedeutet Editor-Standard (wie `EditorCamera::fov_wirksam`).
fn kamera_aus_argen(args: &Value) -> Result<EditorCamera, String> {
    let position = args
        .get("kamera")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 3)
        .and_then(|a| {
            let z: Vec<f64> = a.iter().filter_map(|v| v.as_f64()).collect();
            (z.len() == 3 && z.iter().all(|v| v.is_finite())).then_some(z)
        })
        .ok_or("'kamera' braucht [x,y,z] als endliche Zahlen")?;
    let gier = args
        .get("gier")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let nick = args
        .get("nick")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite())
        .unwrap_or(-0.9);
    let fov = args
        .get("fov")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite() && *v > 0.0)
        .map(|v| v as f32);
    Ok(EditorCamera {
        position: glam::Vec3::new(position[0] as f32, position[1] as f32, position[2] as f32),
        yaw: gier as f32,
        pitch: nick as f32,
        fov,
    })
}

/// Ein Viewport-Pixel auf den Boden (y = 0): derselbe
/// Pixelstrahl-Kern wie das Durchklick-Picking — exakt invertiert,
/// was der Rahmen malt. `None`, wenn der Strahl den Boden nicht trifft.
fn pixel_auf_boden(
    cam: &EditorCamera,
    breite: f32,
    hoehe: f32,
    pixel: [f32; 2],
) -> Option<[f64; 2]> {
    let d = pixel_strahl(cam, breite, hoehe, pixel[0], pixel[1])?;
    let richtung = glam::Vec3::from_array(d);
    if richtung.y.abs() < 1e-6 {
        return None;
    }
    let t = -cam.position.y / richtung.y;
    if !t.is_finite() || t <= 0.0 {
        return None;
    }
    let treffer = cam.position + richtung * t;
    Some([treffer.x as f64, treffer.z as f64])
}

fn klick_werk(sp: &mut Scheibe, args: &Value) -> Result<Value, String> {
    let cam = kamera_aus_argen(args)?;
    let (breite, hoehe) = args
        .get("feld")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 2)
        .and_then(|a| {
            let z: Vec<f64> = a.iter().filter_map(|v| v.as_f64()).collect();
            (z.len() == 2 && z.iter().all(|v| v.is_finite() && *v > 0.0)).then_some(z)
        })
        .map(|z| (z[0] as f32, z[1] as f32))
        .ok_or("'feld' braucht [breite,hoehe] > 0")?;
    if sp.einheiten.is_empty() {
        return Err("keine Scheibe — erst rts.aufbau rufen".to_string());
    }
    // Modus "befehl" ist der Rechtsklick: derselbe Strahl, aber die
    // Auswahl marschiert — der Rest bleibt die Auswahl-Hand.
    let befehl = match args.get("modus").and_then(|v| v.as_str()) {
        None | Some("waehle") => false,
        Some("befehl") => true,
        Some(anderer) => {
            return Err(format!(
                "unbekannter 'modus' {anderer:?} — 'waehle' oder 'befehl'"
            ))
        }
    };
    if let Some(eckig) = args
        .get("rechteck")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 4)
    {
        let zahlen: Vec<f32> = eckig
            .iter()
            .filter_map(|v| v.as_f64())
            .map(|v| v as f32)
            .collect();
        if zahlen.len() != 4 {
            return Err("'rechteck' braucht [px0,py0,px1,py1]".to_string());
        }
        let a = pixel_auf_boden(&cam, breite, hoehe, [zahlen[0], zahlen[1]])
            .ok_or("die erste Ecke trifft den Boden nicht")?;
        let b = pixel_auf_boden(&cam, breite, hoehe, [zahlen[2], zahlen[3]])
            .ok_or("die zweite Ecke trifft den Boden nicht")?;
        if befehl {
            // Ein gezogener Rechtskasten befiehlt zum Zielwinkel.
            if sp.waehl.is_empty() {
                return Err("niemand gewaehlt — erst links waehlen".to_string());
            }
            let out = marschiere(sp, &[b], true, "rechtsklick")?;
            return Ok(json!({ "befehl": out, "boden": [b] }));
        }
        let neu = einheiten_im_rechteck(&sp.einheiten, [a[0], a[1], b[0], b[1]]);
        let anzahl = neu.len();
        sp.waehl = neu;
        sp.melde(&format!("rechteck: {anzahl} gewaehlt"));
        return Ok(json!({
            "gewaehlt": sp.waehl.iter().copied().collect::<Vec<_>>(),
            "ecke": [a, b],
        }));
    }
    let pixel = args
        .get("pixel")
        .and_then(|v| v.as_array())
        .filter(|a| a.len() == 2)
        .and_then(|a| {
            let z: Vec<f32> = a
                .iter()
                .filter_map(|v| v.as_f64())
                .map(|v| v as f32)
                .collect();
            (z.len() == 2 && z.iter().all(|v| v.is_finite())).then_some([z[0], z[1]])
        })
        .ok_or("'pixel' [x,y] oder 'rechteck' [px0,py0,px1,py1] verlangt")?;
    let radius = args.get("radius").and_then(|v| v.as_f64()).unwrap_or(1.5);
    if !(radius.is_finite() && radius > 0.0 && radius <= 64.0) {
        return Err("'radius' muss in (0..=64] liegen".to_string());
    }
    let boden = pixel_auf_boden(&cam, breite, hoehe, pixel);
    let id = boden.and_then(|p| {
        sp.einheiten
            .iter()
            .filter(|e| {
                let dx = e.x - p[0];
                let dz = e.z - p[1];
                (dx * dx + dz * dz).sqrt() <= radius
            })
            .min_by(|a, b| {
                let da = (a.x - p[0]) * (a.x - p[0]) + (a.z - p[1]) * (a.z - p[1]);
                let db = (b.x - p[0]) * (b.x - p[0]) + (b.z - p[1]) * (b.z - p[1]);
                da.total_cmp(&db).then(a.id.cmp(&b.id))
            })
            .map(|e| e.id)
    });
    if befehl {
        if sp.waehl.is_empty() {
            return Err("niemand gewaehlt — erst links waehlen".to_string());
        }
        // Getroffene Einheit fuehrt: die Auswahl marschiert zu ihr;
        // sonst gilt der nackte Bodenpunkt.
        let ziel = id
            .and_then(|id| sp.einheiten.iter().find(|e| e.id == id))
            .map(|e| [e.x, e.z])
            .or(boden)
            .ok_or("der Strahl trifft den Boden nicht")?;
        let out = marschiere(sp, &[ziel], true, "rechtsklick")?;
        return Ok(json!({ "befehl": out, "boden": boden, "id": id }));
    }
    match id {
        Some(id) => {
            sp.waehl = [id].into_iter().collect();
            sp.melde(&format!("klick: einheit {id} gewaehlt"));
            Ok(json!({
                "gewaehlt": [id],
                "boden": boden,
                "id": id,
            }))
        }
        None => {
            sp.waehl.clear();
            sp.melde("klick: daneben — die Auswahl ist leer");
            Ok(json!({ "gewaehlt": [], "boden": boden }))
        }
    }
}

fn halt_werk(sp: &mut Scheibe) -> Result<Value, String> {
    let waehl = sp.waehl.clone();
    let mut angehalten = 0usize;
    for e in &mut sp.einheiten {
        if waehl.contains(&e.id) && !e.pfad.is_empty() {
            e.pfad.clear();
            angehalten += 1;
        }
    }
    sp.melde(&format!("halt: {angehalten} angehalten"));
    Ok(json!({ "angehalten": angehalten }))
}

/// Taktwerk — die Tür `rts.takt`.
fn takt_werk(sp: &mut Scheibe, dt: f64) -> Result<Value, String> {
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
}

/// Tauchwerk — die Tür `rts.tauche`.
fn tauche_werk(sp: &mut Scheibe, id: u32) -> Result<Value, String> {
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
        .get_or_insert(EgoHandoff::new(EgoConfig { duration: 1.2 }, anker));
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
}

/// Fadenwerk — die Tür `rts.faden`.
fn faden_werk(sp: &mut Scheibe, dt: f64) -> Result<Value, String> {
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
}

/// Ueberblickswerk — die Tür `rts.ueberblick`.
fn ueberblick_werk(sp: &mut Scheibe) -> Result<Value, String> {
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
}

/// Eine Schau-Tür im Innern treten (dieselbe Regel wie durch die Naht).
fn tuer_werk(sp: &mut Scheibe, tuer: &str, args: &Value) -> Result<Value, String> {
    match tuer {
        "rts.waehle" => waehle_werk(sp, args),
        "rts.klick" => klick_werk(sp, args),
        "rts.gruppe" => gruppe_werk(sp, args),
        "rts.befehl" => befehl_werk(sp, args),
        "rts.halt" => halt_werk(sp),
        "rts.takt" => takt_werk(sp, gelt_dt(args)?),
        "rts.tauche" => tauche_werk(sp, gelt_id(args)?),
        "rts.faden" => faden_werk(sp, gelt_dt(args)?),
        "rts.ueberblick" => ueberblick_werk(sp),
        other => Err(format!("'{other}' ist keine Scha-Tuer")),
    }
}

/// Vorhang auf: das Skript lesen, prüfen und in Zeitordnung bringen.
fn schauspiel_bauen(args: &Value) -> Result<Schauspiel, String> {
    let liste: &Vec<Value> = match args {
        Value::Bool(true) => {
            return Ok(Schauspiel {
                skript: muster_skript(),
                naechster: 0,
                uhr: 0.0,
                rest: 0.0,
            })
        }
        Value::Array(liste) => liste,
        _ => return Err("'start' braucht true (Musterstueck) oder eine Schritteliste".to_string()),
    };
    if liste.is_empty() || liste.len() > SCHA_SCHRITTE_KAP {
        return Err(format!(
            "ein Scha-Stueck braucht 1..={SCHA_SCHRITTE_KAP} Schritte"
        ));
    }
    let mut skript = Vec::with_capacity(liste.len());
    for roh in liste {
        let zeit = roh
            .get("zeit")
            .and_then(|v| v.as_f64())
            .filter(|z| z.is_finite() && *z >= 0.0)
            .ok_or("jeder Schritt braucht 'zeit' (>= 0)")?;
        let tuer = roh
            .get("tuer")
            .and_then(|v| v.as_str())
            .filter(|t| SCHA_TUEREN.contains(t))
            .ok_or_else(|| {
                format!(
                    "'tuer' muss eine Scha-Tuer sein: {}",
                    SCHA_TUEREN.join(", ")
                )
            })?
            .to_string();
        let argumente = roh.get("argumente").cloned().unwrap_or_else(|| json!({}));
        if !argumente.is_object() {
            return Err("'argumente' muss ein Objekt sein".to_string());
        }
        skript.push(Schritt {
            zeit,
            tuer,
            argumente,
        });
    }
    // Feste Reihenfolge: Gleichstand hält die Eingabereihenfolge
    // (sort_by_key ist stabil — kein Münzwurf im Ablaufplan).
    skript.sort_by(|a, b| a.zeit.total_cmp(&b.zeit));
    Ok(Schauspiel {
        skript,
        naechster: 0,
        uhr: 0.0,
        rest: 0.0,
    })
}

/// Ein Rahmen der Schau: Uhr und Welt fortschreiten (fester Takt),
/// reife Schritte treten, und am Ende still den Vorhang fallen lassen.
fn schaupumpe(sp: &mut Scheibe, dt: f64) -> Result<Value, String> {
    let mut schau = sp
        .schau
        .take()
        .ok_or_else(|| "keine Schau — erst rts.schau {start}".to_string())?;
    schau.uhr += dt;
    schau.rest += dt;
    let tret = if schau.rest >= SCHA_TAKT {
        let n = (schau.rest / SCHA_TAKT).floor() as usize;
        schau.rest -= n as f64 * SCHA_TAKT;
        n
    } else {
        0
    };
    for _ in 0..tret {
        takt_werk(sp, SCHA_TAKT)?;
        // Der Faden spinnt nur, wenn eine Blendung läuft — sonst still.
        if sp.ego.is_some() {
            faden_werk(sp, SCHA_TAKT)?;
        }
    }
    let mut getreten = 0usize;
    loop {
        if schau.naechster >= schau.skript.len() {
            break;
        }
        if schau.skript[schau.naechster].zeit > schau.uhr {
            break;
        }
        let tuer = schau.skript[schau.naechster].tuer.clone();
        let argumente = schau.skript[schau.naechster].argumente.clone();
        schau.naechster += 1;
        // Ein Schritt, der fehlschlägt, meldet ehrlich und lässt
        // das Stück weiterspielen — die Choreographie ist Daten.
        match tuer_werk(sp, &tuer, &argumente) {
            Ok(_) => getreten += 1,
            Err(e) => sp.melde(&format!("schau {tuer}: {e}")),
        }
    }
    // Zu Ende ist das Stück, wenn jeder Schritt getreten ist und die
    // Welt zur Ruhe kommt: kein Pfad mehr offen, keine Blende mehr offen.
    let ruhig = sp.einheiten.iter().all(|e| e.pfad.is_empty())
        && sp.ego.as_ref().is_none_or(|ego| !ego.is_transitioning());
    let fertig = schau.naechster >= schau.skript.len() && ruhig;
    let (uhr, schritt, schritte) = (schau.uhr, schau.naechster, schau.skript.len());
    if fertig {
        sp.melde(&format!("schau: vorhang zu, {schritt} schritte"));
    } else {
        sp.schau = Some(schau);
    }
    Ok(json!({
        "lauft": !fertig,
        "uhr": uhr,
        "schritt": schritt,
        "schritte": schritte,
        "getreten": getreten,
    }))
}

/// Das Schaustück selbst — die Tür `rts.schau`: Vorhang auf (`start`),
/// zu (`stop`), ein Rahmen weiterspinnen (`rahmen`) oder Stand ablesen.
fn schau_werk(sp: &mut Scheibe, args: &Value) -> Result<Value, String> {
    if let Some(dt) = args.get("rahmen") {
        let dt = dt
            .as_f64()
            .filter(|d| d.is_finite() && *d >= 0.0 && *d <= 2.0)
            .ok_or_else(|| "'rahmen' braucht eine Zahl 0..=2".to_string())?;
        if sp.schau.is_none() {
            return Ok(json!({ "lauft": false }));
        }
        return schaupumpe(sp, dt.min(SCHA_RAHMEN_KAPPE));
    }
    if args.get("stop").and_then(|v| v.as_bool()) == Some(true) {
        let schau = sp
            .schau
            .take()
            .ok_or_else(|| "keine Schau — der Vorhang haengt schon".to_string())?;
        sp.melde(&format!(
            "schau: vorhang zu bei {:.1}s, {} von {} schritten",
            schau.uhr,
            schau.naechster,
            schau.skript.len()
        ));
        return Ok(json!({ "lauft": false, "uhr": schau.uhr }));
    }
    if args.get("start").is_some() {
        if sp.schau.is_some() {
            return Err("die schau laeuft schon — erst rts.schau {stop}".to_string());
        }
        let start = args.get("start").unwrap_or(&Value::Null);
        let stueck = schauspiel_bauen(start)?;
        let schritte = stueck.skript.len();
        sp.schau = Some(stueck);
        sp.melde(&format!("schau: vorhang auf, {schritte} schritte"));
        return Ok(json!({ "lauft": true, "schritte": schritte }));
    }
    match &sp.schau {
        Some(schau) => Ok(json!({
            "lauft": true,
            "uhr": schau.uhr,
            "schritt": schau.naechster,
            "schritte": schau.skript.len(),
        })),
        None => Ok(json!({ "lauft": false })),
    }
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
                            "'einheiten' braucht eine Liste von hoechstens 64 Einheiten".to_string()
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
                    if x < 0.0 || z < 0.0 || x > spalten as f64 * zelle || z > zeilen as f64 * zelle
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
                 default 2.0), 'rechteck' [x0,z0,x1,z1] oder 'gruppe' (1..=9)",
                json!({ "typ": "object", "felder": {
                    "ids": { "typ": "array" },
                    "punkt": { "typ": "array" },
                    "rechteck": { "typ": "array" },
                    "gruppe": { "typ": "integer" },
                    "radius": { "typ": "number" }
                } }),
            ),
            move |args| {
                let mut sp = lock_scheibe(&s)?;
                waehle_werk(&mut sp, &args)
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.befehl",
                "Marschbefehl an alle Ausgewaehlten: 'ziel' [x,z], optional \
                 'folge' [[x,z],..] als weitere Wegpunkte und 'formation' \
                 (true = jedem seine Relativordnung zum Schwerpunkt halten) \
                 — der Navigations-A* plant jedem einen Pfad",
                json!({ "typ": "object", "felder": {
                    "ziel": { "typ": "array" },
                    "folge": { "typ": "array" },
                    "formation": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let mut sp = lock_scheibe(&s)?;
                befehl_werk(&mut sp, &args)
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.klick",
                "Maus-Picking auf der Scheibe: Kamera ('kamera' [x,y,z], \
                 'gier', 'nick', optional 'fov') und Viewport-'feld' \
                 [breite,hoehe]; 'pixel' [x,y] waehlt die naechste Einheit \
                 (default 'radius' 1.5) oder legt leer, 'rechteck' \
                 [px0,py0,px1,py1] waehlt im Zug-Kasten — derselbe \
                 Pixelstrahl-Kern wie das Editor-Picking. 'modus' \
                 \"befehl\" ist der Rechtsklick: die Auswahl marschiert \
                 zum getroffenen Punkt (Formation)",
                json!({ "typ": "object", "felder": {
                    "kamera": { "typ": "array" },
                    "gier": { "typ": "number" },
                    "nick": { "typ": "number" },
                    "fov": { "typ": "number" },
                    "feld": { "typ": "array" },
                    "pixel": { "typ": "array" },
                    "rechteck": { "typ": "array" },
                    "radius": { "typ": "number" },
                    "modus": { "typ": "string" }
                } }),
            ),
            move |args| {
                let mut sp = lock_scheibe(&s)?;
                klick_werk(&mut sp, &args)
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.gruppe",
                "Auswahl-Pluetze wie die Zifferntasten: 'nr' (1..=9) legt die \
                 aktuelle Auswahl ab — ohne 'nr' die belegten Pluetze; mit \
                 'rufen' true ruft sie die belegte Gruppe als Auswahl zurueck",
                json!({ "typ": "object", "felder": {
                    "nr": { "typ": "integer" },
                    "rufen": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let mut sp = lock_scheibe(&s)?;
                gruppe_werk(&mut sp, &args)
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::simple(
                "rts.halt",
                "Halt fuer alle Ausgewaehlten: die laufenden Pfade werden gelegt",
            ),
            move |_| {
                let mut sp = lock_scheibe(&s)?;
                halt_werk(&mut sp)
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
                let dt = gelt_dt(&args)?;
                let mut sp = lock_scheibe(&s)?;
                takt_werk(&mut sp, dt)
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
                let id = gelt_id(&args)?;
                let mut sp = lock_scheibe(&s)?;
                tauche_werk(&mut sp, id)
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
                let dt = gelt_dt(&args)?;
                let mut sp = lock_scheibe(&s)?;
                faden_werk(&mut sp, dt)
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
                ueberblick_werk(&mut sp)
            },
        );
    }
    {
        let s = scheibe.clone();
        seam.register(
            ToolSpec::new(
                "rts.schau",
                "Das Schaustueck: 'start' true (Musterstueck) oder eine Liste \
                 {zeit,tuer,argumente} — 'rahmen' dt spinnt den Vorhang weiter \
                 (fester 1/60-Takt), 'stop' true schliesst ihn; ohne alles der Stand",
                json!({ "typ": "object", "felder": {
                    "start": { "typ": "boolean" },
                    "rahmen": { "typ": "number" },
                    "stop": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let mut sp = lock_scheibe(&s)?;
                schau_werk(&mut sp, &args)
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
            "rts.klick",
            "rts.befehl",
            "rts.gruppe",
            "rts.halt",
            "rts.takt",
            "rts.tauche",
            "rts.faden",
            "rts.ueberblick",
            "rts.schau",
        ] {
            assert!(ctx.has(tuer), "fehlt: {tuer}");
        }
        let report = ctx.call("editor.registry.audit", json!({})).unwrap();
        assert_eq!(report["ok"], json!(true), "{report}");
        // Das Panel meldet sich durch dasselbe Tor wie die Tueren, und
        // das Audit verlangt ihm mindestens eine rufbare Tuer ab.
        assert!(
            report["panels"].as_array().unwrap().contains(&json!("rts")),
            "{report}"
        );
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
        let b = ctx
            .call("rts.befehl", json!({ "ziel": [40.0, 40.0] }))
            .unwrap();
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
        assert!(
            (x - 40.0).abs() < 1.5 && (z - 40.0).abs() < 1.5,
            "zielnah: {x},{z}"
        );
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
        let b = ctx
            .call("rts.befehl", json!({ "ziel": [28.0, 16.0] }))
            .unwrap();
        assert_eq!(b["geplant"], json!(0));
        assert_eq!(b["unerreichbar"][0], json!(0));
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert!(stand["raster"]["verriegelt"].as_u64().unwrap() > 0);
    }

    #[test]
    fn gruppen_merken_und_rufen_wie_die_zifferntasten() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // Belegen und speichern.
        ctx.call("rts.waehle", json!({ "ids": [0, 1] })).unwrap();
        let g = ctx.call("rts.gruppe", json!({ "nr": 3 })).unwrap();
        assert_eq!(g["groesse"], json!(2));
        // Andere Auswahl, dann rufen: die alte Ordnung kommt zurück.
        ctx.call("rts.waehle", json!({ "ids": [2] })).unwrap();
        let r = ctx.call("rts.waehle", json!({ "gruppe": 3 })).unwrap();
        assert_eq!(r["gewaehlt"], json!(2));
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["gewaehlt"], json!([0, 1]));
        assert_eq!(stand["gruppen"][0]["nr"], json!(3));
        // Ein leerer Platz und Unsinn werden ehrlich abgewiesen.
        assert!(ctx.call("rts.waehle", json!({ "gruppe": 7 })).is_err());
        assert!(ctx.call("rts.gruppe", json!({ "nr": 0 })).is_err());
        assert!(ctx.call("rts.gruppe", json!({ "nr": 10 })).is_err());
        assert!(ctx
            .call("rts.waehle", json!({ "ids": [0] }))
            .and_then(|_| ctx.call("rts.gruppe", json!({})))
            .is_ok());
    }

    #[test]
    fn halt_legt_den_weg_nieder() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        ctx.call("rts.waehle", json!({ "ids": [0] })).unwrap();
        ctx.call("rts.befehl", json!({ "ziel": [48.0, 48.0] }))
            .unwrap();
        ctx.call("rts.takt", json!({ "dt": 0.1 })).unwrap();
        let h = ctx.call("rts.halt", json!({})).unwrap();
        assert_eq!(h["angehalten"], json!(1));
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["einheiten"][0]["unterwegs"], json!(false));
        // Der nächste Takt bewegt niemanden mehr.
        let ort = (
            stand["einheiten"][0]["x"].as_f64().unwrap(),
            stand["einheiten"][0]["z"].as_f64().unwrap(),
        );
        ctx.call("rts.takt", json!({ "dt": 0.5 })).unwrap();
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(
            (
                stand["einheiten"][0]["x"].as_f64().unwrap(),
                stand["einheiten"][0]["z"].as_f64().unwrap()
            ),
            ort
        );
    }

    #[test]
    fn formation_haelt_die_ordnung_auf_dem_marsch() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        ctx.call("rts.waehle", json!({ "rechteck": [0.0, 0.0, 64.0, 64.0] }))
            .unwrap();
        let vorher: Vec<(f64, f64)> = ctx.call("rts.stand", json!({})).unwrap()["einheiten"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| (e["x"].as_f64().unwrap(), e["z"].as_f64().unwrap()))
            .collect();
        let b = ctx
            .call(
                "rts.befehl",
                json!({ "ziel": [40.0, 40.0], "formation": true }),
            )
            .unwrap();
        assert_eq!(b["geplant"], json!(3));
        for _ in 0..600 {
            ctx.call("rts.takt", json!({ "dt": 0.1 })).unwrap();
        }
        let jetzt: Vec<(f64, f64)> = ctx.call("rts.stand", json!({})).unwrap()["einheiten"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| (e["x"].as_f64().unwrap(), e["z"].as_f64().unwrap()))
            .collect();
        // Dieselben Paare, derselbe Abstand (Zellkante als Toleranz):
        // der Verband ist geordnet angekommen, nicht als Knuel.
        for i in 0..jetzt.len() {
            for k in i + 1..jetzt.len() {
                let d_old = ((vorher[i].0 - vorher[k].0).powi(2)
                    + (vorher[i].1 - vorher[k].1).powi(2))
                .sqrt();
                let d_new =
                    ((jetzt[i].0 - jetzt[k].0).powi(2) + (jetzt[i].1 - jetzt[k].1).powi(2)).sqrt();
                assert!(
                    (d_new - d_old).abs() < 2.0,
                    "einheit {i}/{k}: {d_old} -> {d_new}"
                );
            }
        }
    }

    #[test]
    fn folge_geht_ueber_jeden_wegpunkt() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        ctx.call("rts.waehle", json!({ "ids": [0] })).unwrap();
        let b = ctx
            .call(
                "rts.befehl",
                json!({ "ziel": [40.0, 8.0], "folge": [[40.0, 40.0]] }),
            )
            .unwrap();
        assert_eq!(b["geplant"], json!(1));
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert!(stand["einheiten"][0]["pfad"].as_u64().unwrap() > 2);
        let mut passierte_ecke = false;
        for _ in 0..600 {
            ctx.call("rts.takt", json!({ "dt": 0.1 })).unwrap();
            let stand = ctx.call("rts.stand", json!({})).unwrap();
            let e = &stand["einheiten"][0];
            let x = e["x"].as_f64().unwrap();
            let z = e["z"].as_f64().unwrap();
            if (x - 40.0).abs() <= 1.5 && z > 10.0 && z < 38.0 {
                passierte_ecke = true;
            }
        }
        assert!(passierte_ecke, "die Ecke (40,8) muss begangen sein");
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["einheiten"][0]["unterwegs"], json!(false));
        let x = stand["einheiten"][0]["x"].as_f64().unwrap();
        let z = stand["einheiten"][0]["z"].as_f64().unwrap();
        assert!(
            (x - 40.0).abs() < 1.5 && (z - 40.0).abs() < 1.5,
            "zielnah: {x},{z}"
        );
        // Leere Ketten und Muell-Ketten sind ehrliche Absagen.
        assert!(ctx
            .call("rts.befehl", json!({ "ziel": [40.0, 40.0], "folge": [] }))
            .is_err());
        assert!(ctx
            .call(
                "rts.befehl",
                json!({ "ziel": [40.0, 40.0], "folge": [[1.0]] })
            )
            .is_err());
    }

    #[test]
    fn schau_tanzt_nach_der_vorgabe() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // Vor dem Start laeuft nichts; ein Rahmen ohne Stueck ist ein
        // friedlicher Nichtstuer (der Editor pumpt ihn jeden Rahmen).
        assert_eq!(
            ctx.call("rts.schau", json!({})).unwrap()["lauft"],
            json!(false)
        );
        assert_eq!(
            ctx.call("rts.schau", json!({ "rahmen": 0.1 })).unwrap()["lauft"],
            json!(false)
        );
        // Eigene Choreographie: auswaehlen, marschieren, halten — je zu Zeit.
        let start = ctx
            .call(
                "rts.schau",
                json!({ "start": [
                    { "zeit": 0.1, "tuer": "rts.waehle", "argumente": { "ids": [0] } },
                    { "zeit": 0.5, "tuer": "rts.befehl", "argumente": { "ziel": [40.0, 40.0] } },
                    { "zeit": 3.0, "tuer": "rts.halt" },
                ] }),
            )
            .unwrap();
        assert_eq!(start["schritte"], json!(3));
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["schau"]["schritte"], json!(3));
        // Nach einer Sekunde: marschiert, niemand haelt.
        for _ in 0..10 {
            ctx.call("rts.schau", json!({ "rahmen": 0.1 })).unwrap();
        }
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["gewaehlt"], json!([0]));
        assert_eq!(stand["einheiten"][0]["unterwegs"], json!(true));
        // Nach vier Sekunden: der Halt ist getreten, der Vorhang gefallen.
        for _ in 0..30 {
            ctx.call("rts.schau", json!({ "rahmen": 0.1 })).unwrap();
        }
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert!(stand["schau"].is_null());
        assert_eq!(stand["einheiten"][0]["unterwegs"], json!(false));
        assert!(stand["ereignisse"].as_array().unwrap().iter().any(|e| e
            .as_str()
            .unwrap_or_default()
            .starts_with("schau: vorhang zu")));
    }

    #[test]
    fn muster_schau_spielt_durch_und_faellt_selbst() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        let start = ctx.call("rts.schau", json!({ "start": true })).unwrap();
        assert_eq!(start["schritte"], json!(9));
        let mut fertig = false;
        for _ in 0..3000 {
            let p = ctx.call("rts.schau", json!({ "rahmen": 0.1 })).unwrap();
            if p["lauft"] == json!(false) {
                fertig = true;
                break;
            }
        }
        assert!(fertig, "die Schau muss von selbst zu Ende gehen");
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert!(stand["schau"].is_null());
        assert_eq!(stand["ansicht"]["ansicht"], json!("ueberblick"));
        let texts: Vec<&str> = stand["ereignisse"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e.as_str().unwrap_or_default())
            .collect();
        assert!(texts.iter().any(|t| t.starts_with("getaucht")));
        assert!(texts.iter().any(|t| t.contains("zurueck zum ueberblick")));
        assert!(texts.iter().any(|t| t.starts_with("rechtsklick:")));
        assert!(texts.iter().any(|t| t.starts_with("halt:")));
    }

    #[test]
    fn zwei_schau_laeufe_sind_bytegleich() {
        let vortrag = json!({ "start": [
            { "zeit": 0.1, "tuer": "rts.waehle", "argumente": { "rechteck": [0.0, 0.0, 64.0, 64.0] } },
            { "zeit": 0.5, "tuer": "rts.befehl", "argumente": { "ziel": [40.0, 40.0], "formation": true } },
            { "zeit": 2.0, "tuer": "rts.tauche", "argumente": { "id": 1 } },
            { "zeit": 5.0, "tuer": "rts.ueberblick" },
        ] });
        let lauf = || {
            let ctx = welt();
            ctx.call("rts.aufbau", json!({})).unwrap();
            ctx.call("rts.schau", vortrag.clone()).unwrap();
            for i in 0..200 {
                // Unebene Rahmenfolge: die Uhr muss mit dem Rest umgehen.
                let dt = if i % 3 == 0 { 0.05 } else { 0.1 };
                ctx.call("rts.schau", json!({ "rahmen": dt })).unwrap();
            }
            serde_json::to_vec(&ctx.call("rts.stand", json!({})).unwrap()).unwrap()
        };
        assert_eq!(lauf(), lauf());
    }

    #[test]
    fn schau_wehrt_unsinn_ab_und_hoert_auf() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // Fremde Tuer, Unzeit, Vorhang hinter dem Vorhang, leeres Stueck.
        assert!(ctx
            .call(
                "rts.schau",
                json!({ "start": [{ "zeit": 1.0, "tuer": "editor.ping" }] })
            )
            .is_err());
        assert!(ctx
            .call(
                "rts.schau",
                json!({ "start": [{ "zeit": -1.0, "tuer": "rts.halt" }] })
            )
            .is_err());
        assert!(ctx
            .call(
                "rts.schau",
                json!({ "start": [{ "zeit": 1.0, "tuer": "rts.schau" }] })
            )
            .is_err());
        assert!(ctx.call("rts.schau", json!({ "start": [] })).is_err());
        // Zweimal starten geht nicht; von Hand schliessen geht zweimal nicht.
        ctx.call(
            "rts.schau",
            json!({ "start": [{ "zeit": 0.2, "tuer": "rts.waehle", "argumente": { "ids": [0] } }] }),
        )
        .unwrap();
        assert!(ctx.call("rts.schau", json!({ "start": true })).is_err());
        let s = ctx.call("rts.schau", json!({ "stop": true })).unwrap();
        assert_eq!(s["lauft"], json!(false));
        assert!(ctx.call("rts.schau", json!({ "stop": true })).is_err());
        // Ein fehlgeschlagener Schritt meldet ehrlich und spinnt weiter:
        // der Rueckgabe ohne Uebergabe folgt die Auswahl trotzdem.
        ctx.call(
            "rts.schau",
            json!({ "start": [
                { "zeit": 0.05, "tuer": "rts.ueberblick" },
                { "zeit": 0.05, "tuer": "rts.waehle", "argumente": { "ids": [2] } },
            ] }),
        )
        .unwrap();
        ctx.call("rts.schau", json!({ "rahmen": 0.2 })).unwrap();
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["gewaehlt"], json!([2]));
        assert!(stand["ereignisse"].as_array().unwrap().iter().any(|e| e
            .as_str()
            .unwrap_or_default()
            .starts_with("schau rts.ueberblick")));
    }

    #[test]
    fn rundlauf_von_der_uebersicht_in_die_einheit_und_zurueck() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // 1. Auswaehlen und befehligen.
        ctx.call("rts.waehle", json!({ "punkt": [8.0, 8.0], "radius": 1.0 }))
            .unwrap();
        ctx.call("rts.befehl", json!({ "ziel": [30.0, 8.0] }))
            .unwrap();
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
            ctx.call("rts.befehl", json!({ "ziel": [48.0, 48.0] }))
                .unwrap();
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
        ctx.call("rts.befehl", json!({ "ziel": [5.0, 5.0] }))
            .unwrap();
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
        assert!(frisch
            .call("rts.befehl", json!({ "ziel": [1.0, 1.0] }))
            .is_err());
    }

    /// Blick-Achse: Kamera ueber (8, ?, -12), 45 Grad nach unten auf
    /// (8, 0, 8) — der Spaeher liegt genau in der Bildmitte.
    fn blick_kamera() -> EditorCamera {
        EditorCamera {
            position: glam::Vec3::new(8.0, 20.0, -12.0),
            yaw: 0.0,
            pitch: -std::f32::consts::FRAC_PI_4,
            fov: None,
        }
    }

    fn blick_argen() -> Value {
        json!({
            "kamera": [8.0, 20.0, -12.0],
            "gier": 0.0,
            "nick": -std::f32::consts::FRAC_PI_4 as f64,
            "feld": [800.0, 600.0],
        })
    }

    #[test]
    fn klick_trifft_den_blick_aufs_feld() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // Bildmitte: der Strahl faellt auf (8,8) — dort steht der Spaeher.
        let mut argen = blick_argen();
        argen["pixel"] = json!([400.0, 300.0]);
        let v = ctx.call("rts.klick", argen.clone()).unwrap();
        assert_eq!(v["id"], json!(0));
        assert_eq!(v["gewaehlt"], json!([0]));
        let boden = v["boden"].as_array().unwrap();
        assert!((boden[0].as_f64().unwrap() - 8.0).abs() < 0.05);
        assert!((boden[1].as_f64().unwrap() - 8.0).abs() < 0.05);
        // Zweimal derselbe Klick: bytegleich (deterministischer Kern).
        let zweiter = ctx.call("rts.klick", argen).unwrap();
        assert_eq!(
            serde_json::to_vec(&v).unwrap(),
            serde_json::to_vec(&zweiter).unwrap()
        );
        // Ecke: ein Bodenpunkt weit weg von jeder Einheit — leer.
        let mut argen = blick_argen();
        argen["pixel"] = json!([799.0, 599.0]);
        let v = ctx.call("rts.klick", argen).unwrap();
        assert!(v.get("id").is_none());
        assert_eq!(v["gewaehlt"], json!([]));
        assert_eq!(
            ctx.call("rts.stand", json!({})).unwrap()["gewaehlt"],
            json!([])
        );
    }

    #[test]
    fn zug_kasten_waehlt_alles_im_rahmen() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // Zug-Kasten um die drei Roster-Punkte: dieselbe Umkehr-
        // projektion, die der Viewport malt, mit Rand von 40 Pixeln.
        let cam = blick_kamera();
        let pixel: Vec<[f32; 2]> = [(8.0f32, 8.0), (16.0, 8.0), (8.0, 16.0)]
            .iter()
            .map(|(x, z)| {
                crate::scene_view::pixel_aus_welt(&cam, 800.0, 600.0, [*x, 0.0, *z])
                    .expect("sichtbar")
            })
            .collect();
        let xs: Vec<f32> = pixel.iter().map(|p| p[0]).collect();
        let ys: Vec<f32> = pixel.iter().map(|p| p[1]).collect();
        let (x0, x1) = (
            xs.iter().cloned().min_by(f32::total_cmp).unwrap() - 40.0,
            xs.iter().cloned().max_by(f32::total_cmp).unwrap() + 40.0,
        );
        let (y0, y1) = (
            ys.iter().cloned().min_by(f32::total_cmp).unwrap() - 40.0,
            ys.iter().cloned().max_by(f32::total_cmp).unwrap() + 40.0,
        );
        let mut argen = blick_argen();
        argen["rechteck"] = json!([x0, y0, x1, y1]);
        let v = ctx.call("rts.klick", argen).unwrap();
        assert_eq!(v["gewaehlt"], json!([0, 1, 2]));
    }

    #[test]
    fn gruppenruf_liest_den_belegten_platz() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // Belegen: drei waehlen, in Platz 3 legen.
        ctx.call("rts.waehle", json!({ "ids": [0, 1, 2] })).unwrap();
        let gelegt = ctx.call("rts.gruppe", json!({ "nr": 3 })).unwrap();
        assert_eq!(gelegt["groesse"], json!(3));
        // Leer geklickt — die Auswahl ist fort, der Platz bleibt.
        ctx.call("rts.waehle", json!({ "ids": [] })).unwrap();
        // Ohne Auswahl legt der nackte 'nr'-Ruf weiterhin nichts (alte
        // Regel), und ein leerer Platz wird ehrlich abgesagt.
        assert!(ctx.call("rts.gruppe", json!({ "nr": 4 })).is_err());
        assert!(ctx
            .call("rts.gruppe", json!({ "nr": 7, "rufen": true }))
            .is_err());
        // Der Ruf holt sie zurueck, in Kennungsordnung.
        let gerufen = ctx
            .call("rts.gruppe", json!({ "nr": 3, "rufen": true }))
            .unwrap();
        assert_eq!(gerufen["gewaehlt"], json!([0, 1, 2]));
        assert_eq!(
            ctx.call("rts.stand", json!({})).unwrap()["gewaehlt"],
            json!([0, 1, 2])
        );
        // Der Rufer ueberschreibt die Auswahl — auch eine fremde.
        ctx.call("rts.waehle", json!({ "ids": [1] })).unwrap();
        let fremd = ctx
            .call("rts.gruppe", json!({ "nr": 3, "rufen": true }))
            .unwrap();
        assert_eq!(fremd["gewaehlt"], json!([0, 1, 2]));
    }

    #[test]
    fn rechtsklick_befiehlt_der_auswahl_den_marsch() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // Erste links waehlen, dann rechts auf den Spaeher klicken:
        // die Auswahl marschiert zu ihm — die Auswahl selbst bleibt.
        ctx.call("rts.waehle", json!({ "ids": [1, 2] })).unwrap();
        let mut argen = blick_argen();
        argen["pixel"] = json!([400.0, 300.0]);
        argen["modus"] = json!("befehl");
        let v = ctx.call("rts.klick", argen.clone()).unwrap();
        assert_eq!(v["befehl"]["geplant"], json!(2));
        assert_eq!(v["id"], json!(0));
        let stand = ctx.call("rts.stand", json!({})).unwrap();
        assert_eq!(stand["gewaehlt"], json!([1, 2]));
        assert!(stand["einheiten"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["id"] == json!(1) || e["id"] == json!(2))
            .all(|e| e["unterwegs"] == json!(true)));
        // Zweimal derselbe Rechtsklick: bytegleiche Antwort (der Kern
        // plant fest; der Takt laeuft dazu, nicht der Klick).
        let zweiter = ctx.call("rts.klick", argen).unwrap();
        assert_eq!(
            serde_json::to_vec(&v).unwrap(),
            serde_json::to_vec(&zweiter).unwrap()
        );
        // Ein paar Takte: die Marschierten kommen dem Ziel naeher.
        let vorher: Vec<f64> = ctx.call("rts.stand", json!({})).unwrap()["einheiten"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["id"] != json!(0))
            .map(|e| {
                let dx = e["x"].as_f64().unwrap() - 8.0;
                let dz = e["z"].as_f64().unwrap() - 8.0;
                (dx * dx + dz * dz).sqrt()
            })
            .collect();
        for _ in 0..20 {
            ctx.call("rts.takt", json!({ "dt": 0.25 })).unwrap();
        }
        let nachher: Vec<f64> = ctx.call("rts.stand", json!({})).unwrap()["einheiten"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["id"] != json!(0))
            .map(|e| {
                let dx = e["x"].as_f64().unwrap() - 8.0;
                let dz = e["z"].as_f64().unwrap() - 8.0;
                (dx * dx + dz * dz).sqrt()
            })
            .collect();
        assert!(nachher.iter().zip(&vorher).all(|(n, v)| n < v));
    }

    #[test]
    fn rechtsklick_absagen_sind_ehrlich() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        let mut argen = blick_argen();
        argen["pixel"] = json!([400.0, 300.0]);
        argen["modus"] = json!("befehl");
        // Ohne Auswahl hat der Rechtsklick niemandem etwas zu sagen.
        assert!(ctx.call("rts.klick", argen.clone()).is_err());
        // Ein unbekannter Modus ist eine Absage, kein Schweigen.
        let mut fremd = argen.clone();
        fremd["modus"] = json!("zaubern");
        assert!(ctx.call("rts.klick", fremd).is_err());
        // Der Rechtsklick ins Leere: kein Treffer im Radius, aber der
        // Bodenpunkt gilt — die Auswahl marschiert dahin.
        ctx.call("rts.waehle", json!({ "ids": [0] })).unwrap();
        let ziel =
            crate::scene_view::pixel_aus_welt(&blick_kamera(), 800.0, 600.0, [40.0, 0.0, 40.0])
                .expect("sichtbar");
        argen["pixel"] = json!([ziel[0], ziel[1]]);
        let v = ctx.call("rts.klick", argen).unwrap();
        assert_eq!(v["befehl"]["geplant"], json!(1));
        assert!(v["id"].is_null());
    }

    #[test]
    fn klick_aus_der_schau_und_ehrliche_absage() {
        let ctx = welt();
        ctx.call("rts.aufbau", json!({})).unwrap();
        // rts.klick ist eine Scha-Tuer: auch die Schau darf die Maus fuehren.
        let mut schritt = blick_argen();
        schritt["pixel"] = json!([400.0, 300.0]);
        ctx.call(
            "rts.schau",
            json!({ "start": [
                { "zeit": 0.1, "tuer": "rts.klick", "argumente": schritt },
            ] }),
        )
        .unwrap();
        ctx.call("rts.schau", json!({ "rahmen": 0.2 })).unwrap();
        assert_eq!(
            ctx.call("rts.stand", json!({})).unwrap()["gewaehlt"],
            json!([0])
        );
        // Ehrliche Absagen: ohne Kamera, ohne Feldmass, ohne Klick.
        assert!(ctx
            .call(
                "rts.klick",
                json!({ "feld": [800.0, 600.0], "pixel": [1.0, 1.0] })
            )
            .is_err());
        assert!(ctx
            .call(
                "rts.klick",
                json!({ "kamera": [0.0, 20.0, 0.0], "feld": [0.0, 600.0], "pixel": [1.0, 1.0] })
            )
            .is_err());
        assert!(ctx
            .call(
                "rts.klick",
                json!({ "kamera": [0.0, 20.0, 0.0], "feld": [800.0, 600.0] })
            )
            .is_err());
        // Eine Welt ohne Scheibe hat nichts anzuklicken.
        let frisch = welt();
        assert!(frisch
            .call(
                "rts.klick",
                json!({ "kamera": [0.0, 20.0, 0.0], "feld": [800.0, 600.0], "pixel": [1.0, 1.0] })
            )
            .is_err());
    }
}
