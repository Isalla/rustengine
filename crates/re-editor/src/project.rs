//! Worldbuilder-Projekt-Loader (M4e): `.wbproj`-Dateien laden, speichern
//! und als Dokument halten. Der Zustand (Pfad, Dirty-Flag) lebt im
//! [`ProjectDoc`] — der Inhalt ist ein `re_core::Project`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::{CapabilityRegistry, ToolSpec};
use re_core::material::Material;
use re_core::primitives::{self, PrimitiveKind};
use re_core::project::{Project, VorlageRezept, Welt, Ziel};
use re_core::scene::{Node, NodeKind};
use re_core::transform::Transform;
use serde_json::json;

use crate::workspace::Workspace;
use crate::SharedEditorState;

/// Dokument-Wrapper um ein `Project` mit Pfad und Dirty-Flag.
#[derive(Clone)]
pub struct ProjectDoc {
    pub project: Option<Project>,
    pub path: Option<PathBuf>,
    pub dirty: bool,
}

impl ProjectDoc {
    pub fn new_empty() -> Self {
        Self {
            project: None,
            path: None,
            dirty: false,
        }
    }

    pub fn new_with(project: Project) -> Self {
        Self {
            project: Some(project),
            path: None,
            dirty: true,
        }
    }

    pub fn new_named(name: impl Into<String>) -> Self {
        Self {
            project: Some(Project::new(name)),
            path: None,
            dirty: true,
        }
    }

    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let p = Project::load(path.as_ref())?;
        Ok(Self {
            project: Some(p),
            path: Some(path.as_ref().to_path_buf()),
            dirty: false,
        })
    }

    pub fn save(&mut self, path: Option<&Path>) -> anyhow::Result<PathBuf> {
        let target = path
            .map(PathBuf::from)
            .or_else(|| self.path.clone())
            .ok_or_else(|| anyhow::anyhow!("kein Speicherpfad gesetzt"))?;
        let proj = self
            .project
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("kein Projekt geladen"))?;
        proj.save(&target)?;
        self.path = Some(target.clone());
        self.dirty = false;
        Ok(target)
    }

    pub fn close(&mut self) {
        self.project = None;
        self.path = None;
        self.dirty = false;
    }

    pub fn name(&self) -> Option<String> {
        self.project.as_ref().map(|p| p.name.clone())
    }

    pub fn is_loaded(&self) -> bool {
        self.project.is_some()
    }
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn mesh_count(&self) -> usize {
        self.project
            .as_ref()
            .map(|p| p.library.meshes.len())
            .unwrap_or(0)
    }

    pub fn material_count(&self) -> usize {
        self.project
            .as_ref()
            .map(|p| p.library.materials.len())
            .unwrap_or(0)
    }

    pub fn node_count(&self) -> usize {
        self.project
            .as_ref()
            .map(|p| p.scene.nodes.len())
            .unwrap_or(0)
    }

    pub fn fingerprint(&self) -> Option<String> {
        self.project.as_ref().map(|p| p.fingerprint())
    }
}

pub type SharedProjectDoc = Arc<Mutex<ProjectDoc>>;

fn lock(doc: &SharedProjectDoc) -> Result<MutexGuard<'_, ProjectDoc>, String> {
    doc.lock()
        .map_err(|_| "Projekt-Sperre vergiftet".to_string())
}

pub fn register_project_tools(
    reg: &mut CapabilityRegistry,
    doc: SharedProjectDoc,
    ws: Arc<Workspace>,
    state: SharedEditorState,
) {
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::new(
                "project.new",
                "Neues Projekt anlegen — optional mit Zielplattform (ziel) und Füllung (welt) der Vorlage",
                json!({ "typ": "object", "felder": {
                    "name": { "typ": "string" },
                    "ziel": { "typ": "string", "enum": Ziel::ALLE.iter().map(|z| z.schluessel()).collect::<Vec<_>>() },
                    "welt": { "typ": "string", "enum": Welt::ALLE.iter().map(|w| w.schluessel()).collect::<Vec<_>>() },
                } }),
            ),
            move |args| {
                let mut doc = lock(&d)?;
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("untitled");
                let ziel = match args.get("ziel") {
                    Some(v) => {
                        let s = v.as_str().ok_or("ziel erwartet einen Text-Schlüssel")?;
                        Ziel::from_schluessel(s)
                            .ok_or_else(|| format!("ziel '{s}' unbekannt — möglich: {}", Ziel::alle_schluessel()))?
                    }
                    None => Ziel::default(),
                };
                let welt = match args.get("welt") {
                    Some(v) => {
                        let s = v.as_str().ok_or("welt erwartet einen Text-Schlüssel")?;
                        Welt::from_schluessel(s).ok_or_else(|| {
                            format!("welt '{s}' unbekannt — möglich: {}", Welt::alle_schluessel())
                        })?
                    }
                    None => Welt::default(),
                };
                let mut project = Project::new(name);
                project.ziel = ziel;
                project.welt = welt;
                doc.project = Some(project);
                doc.path = None;
                doc.dirty = true;
                Ok(json!({ "ok": true, "name": name, "ziel": ziel.schluessel(), "welt": welt.schluessel() }))
            },
        );
    }
    {
        // ── M16 Erste Welt: Neues Projekt als ein Ruf ──────────────────
        // Datei → Neues Projekt (Menüpunkt je Ziel) und Agentin rufen
        // dieselbe Tür: neues Blatt mit Ziel, Welt-Rezept, kuratiertem
        // Primitive-Ensemble auf dem Relief und bewiesenem Kamerablick.
        // Kein Dateilader, kein External — darum auf jedem Ziel offen.
        let (d, s) = (doc.clone(), state.clone());
        reg.register(
            ToolSpec::new(
                "project.start",
                "Neues Projekt mit kleiner Startwelt anlegen: 'ziel' (Pflicht), optional 'name' \
                 und 'samen' (Vorgabe 0) — legt Rezept des Ziels ins Blatt (halbe Strecke aus \
                 dem Welt-Budget, Meer), stellt das kuratierte Starter-Ensemble aus \
                 Engine-Primitiven aufs Relief (Y eingebacken wie bei scene.spawn/auf_boden) \
                 und setzt die Anblick-Kamera vom Westrand; ersetzt das offene Blatt wie \
                 project.new. Der Relief-Gleichklang springt auf den Samen: das bereits \
                 gebackene Höhenfeld des laufenden Fensters stammt noch vom Boot-Samen",
                json!({ "typ": "object", "felder": {
                    "ziel": { "typ": "string", "enum": Ziel::ALLE.iter().map(|z| z.schluessel()).collect::<Vec<_>>() },
                    "name": { "typ": "string" },
                    "samen": { "typ": "integer" }
                } }),
            ),
            move |args| project_start(&d, &s, &args),
        );
    }
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::new(
                "project.vorlage.set",
                "Zielplattform und/oder Füllung des offenen Projekts ändern — derselbe Schalter wie im Einstell-Fenster (M16-Vorlage)",
                json!({ "typ": "object", "felder": {
                    "ziel": { "typ": "string", "enum": Ziel::ALLE.iter().map(|z| z.schluessel()).collect::<Vec<_>>() },
                    "welt": { "typ": "string", "enum": Welt::ALLE.iter().map(|w| w.schluessel()).collect::<Vec<_>>() },
                } }),
            ),
            move |args| {
                let mut doc = lock(&d)?;
                if args.get("ziel").is_none() && args.get("welt").is_none() {
                    return Err(
                        "mindestens ein Feld gesetzt sein — ziel und/oder welt".to_string(),
                    );
                }
                let (z, w) = {
                    let p = doc
                        .project
                        .as_mut()
                        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
                    if let Some(v) = args.get("ziel") {
                        let s = v.as_str().ok_or("ziel erwartet einen Text-Schlüssel")?;
                        p.ziel = Ziel::from_schluessel(s).ok_or_else(|| {
                            format!("ziel '{s}' unbekannt — möglich: {}", Ziel::alle_schluessel())
                        })?;
                    }
                    if let Some(v) = args.get("welt") {
                        let s = v.as_str().ok_or("welt erwartet einen Text-Schlüssel")?;
                        p.welt = Welt::from_schluessel(s).ok_or_else(|| {
                            format!("welt '{s}' unbekannt — möglich: {}", Welt::alle_schluessel())
                        })?;
                        // M16 1c: eine leere Welt behält kein Welt-Rezept.
                        if p.welt == Welt::Leer {
                            p.set_rezept(None);
                        }
                    }
                    (p.ziel.schluessel(), p.welt.schluessel())
                };
                doc.dirty = true;
                Ok(json!({ "ok": true, "ziel": z, "welt": w }))
            },
        );
    }
    {
        let d = doc.clone();
        let w = ws.clone();
        reg.register(
            ToolSpec::new(
                "project.load",
                "Projekt aus Datei laden (innerhalb des Workspace)",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let path = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("Parameter 'path' fehlt")?;
                let path = w.resolve(path)?;
                let loaded = ProjectDoc::load(path).map_err(|e| e.to_string())?;
                let mut doc = lock(&d)?;
                *doc = loaded;
                Ok(json!({ "ok": true, "name": doc.name(), "pfad": doc.path }))
            },
        );
    }
    {
        let d = doc.clone();
        let w = ws.clone();
        reg.register(
            ToolSpec::new(
                "project.save",
                "Projekt speichern (Pfad optional, sonst zuletzt geladener; Workspace-intern)",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let p = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .map(|raw| w.resolve(raw))
                    .transpose()?;
                let mut doc = lock(&d)?;
                let target = doc.save(p.as_deref()).map_err(|e| e.to_string())?;
                Ok(json!({ "ok": true, "pfad": target }))
            },
        );
    }
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::simple("project.close", "Aktuelles Projekt schließen"),
            move |_| {
                let mut doc = lock(&d)?;
                doc.close();
                Ok(json!({ "ok": true }))
            },
        );
    }
    {
        // ── M16 Erste Welt: die leere Karte ────────────────────────────
        // Datei → Neue Scene: Inhalt und Rezept weg, Ziel und Name bleiben
        // — die bewiesene leere Welt im selben Projekt.
        let d = doc.clone();
        reg.register(
            ToolSpec::simple(
                "scene.neu",
                "Leere Scene im offenen Projekt anlegen: Knoten, Bibliothek und Rezept weg, \
                 Name und Ziel bleiben — der Weg zur leeren Karte (Datei → Neue Scene)",
            ),
            move |args| {
                if let Some(fremd) = args.as_object().and_then(|m| m.keys().next()) {
                    return Err(format!(
                        "unbekannter schlüssel '{fremd}' — scene.neu nimmt keine Argumente"
                    ));
                }
                let mut doc = lock(&d)?;
                let p = doc
                    .project
                    .as_mut()
                    .ok_or("kein Projekt geladen — erst project.new oder project.start")?;
                let (name, ziel) = (p.name.clone(), p.ziel);
                let mut neu = Project::new(name.clone());
                neu.ziel = ziel;
                let welt = neu.welt.schluessel().to_string();
                *p = neu;
                doc.dirty = true;
                Ok(json!({ "ok": true, "name": name, "ziel": ziel.schluessel(), "welt": welt }))
            },
        );
    }
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::simple(
                "project.info",
                "Projekt-Überblick: Name, Pfad, Dirty, Zähler — dazu Ziel und Füllung der Vorlage",
            ),
            move |_| {
                let doc = lock(&d)?;
                Ok(json!({
                    "geladen": doc.is_loaded(),
                    "name": doc.name(),
                    "pfad": doc.path,
                    "dirty": doc.is_dirty(),
                    "ziel": doc.project.as_ref().map(|p| p.ziel.schluessel()),
                    "ziel_label": doc.project.as_ref().map(|p| p.ziel.label()),
                    "welt": doc.project.as_ref().map(|p| p.welt.schluessel()),
                    "rezept": doc
                        .project
                        .as_ref()
                        .and_then(|p| p.rezept())
                        .and_then(|r| serde_json::to_value(r).ok()),
                    "meshes": doc.mesh_count(),
                    "materialien": doc.material_count(),
                    "knoten": doc.node_count(),
                }))
            },
        );
    }
}

// ── M16 Erste Welt: das Starter-Ensemble ──────────────────────────────

/// Ein Element des Starter-Ensembles: Primitive-Art, Maße, Segmente,
/// Ort relativ zur Cluster-Mitte, Höhe über Grund und flache Farbe.
/// Die Stellung ist von Hand kuratiert, nie generiert — auf jeder
/// Maschine gleich, bewiesen durch die Render-Beweisbilder.
struct StarterElement {
    name: &'static str,
    art: PrimitiveKind,
    a: f32,
    b: f32,
    segs: u32,
    dx: f32,
    dz: f32,
    heben: f32,
    farbe: [f32; 4],
}

const STARTER: &[StarterElement] = &[
    StarterElement {
        name: "Wächterquader",
        art: PrimitiveKind::Box,
        a: 16.0,
        b: 10.0,
        segs: 8,
        dx: 0.0,
        dz: 0.0,
        heben: 5.0,
        farbe: [0.42, 0.44, 0.46, 1.0],
    },
    StarterElement {
        name: "Findling",
        art: PrimitiveKind::Sphere,
        a: 6.0,
        b: 6.0,
        segs: 24,
        dx: 34.0,
        dz: 20.0,
        heben: 5.4,
        farbe: [0.62, 0.52, 0.36, 1.0],
    },
    StarterElement {
        name: "Säule",
        art: PrimitiveKind::Cylinder,
        a: 2.5,
        b: 18.0,
        segs: 20,
        dx: -26.0,
        dz: -16.0,
        heben: 9.0,
        farbe: [0.30, 0.33, 0.38, 1.0],
    },
    StarterElement {
        name: "Zeichenkegel",
        art: PrimitiveKind::Cone,
        a: 7.0,
        b: 14.0,
        segs: 20,
        dx: 14.0,
        dz: -30.0,
        heben: 7.0,
        farbe: [0.55, 0.28, 0.18, 1.0],
    },
    StarterElement {
        name: "Mooskapsel",
        art: PrimitiveKind::Capsule,
        a: 3.0,
        b: 10.0,
        segs: 16,
        dx: -34.0,
        dz: 26.0,
        heben: 8.0,
        farbe: [0.28, 0.42, 0.24, 1.0],
    },
    StarterElement {
        name: "Kupferring",
        art: PrimitiveKind::Torus,
        a: 6.0,
        b: 6.0,
        segs: 24,
        dx: 6.0,
        dz: 44.0,
        heben: 1.5,
        farbe: [0.72, 0.44, 0.30, 1.0],
    },
];

/// `project.start {ziel, name?, samen?}` — Neues Projekt als ein Ruf:
/// Rezept, Ensemble, Kamerablick. Dieselbe Tür wie das Datei-Menü.
fn project_start(
    d: &SharedProjectDoc,
    s: &SharedEditorState,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    if let Some(fremd) = args.as_object().and_then(|m| {
        m.keys()
            .find(|k| !matches!(k.as_str(), "ziel" | "name" | "samen"))
    }) {
        return Err(format!(
            "unbekannter schlüssel '{fremd}' — möglich: ziel, name, samen"
        ));
    }
    let raw_ziel = args
        .get("ziel")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'ziel' fehlt (Datei → Neues Projekt wählt das Ziel)")?;
    let ziel = Ziel::from_schluessel(raw_ziel).ok_or_else(|| {
        format!(
            "ziel '{raw_ziel}' unbekannt — möglich: {}",
            Ziel::alle_schluessel()
        )
    })?;
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("Neue Welt");
    let samen = match args.get("samen") {
        Some(v) => v.as_i64().ok_or("'samen' erwartet eine ganze Zahl")?,
        None => 0,
    };
    // Eine Wahrheit: Relief, Einbackung und späterer Boot sehen
    // dieselbe Welt — der Same des Rezepts gilt ab jetzt.
    re_world::relief::setze_weltgleich(samen);
    let budget = ziel.welt_budget();
    let eye_x = -(budget - 64.0) as f32;
    let (mitte_x, mitte_z) = (eye_x + 200.0, 0.0f32);

    let mut project = Project::new(name);
    project.ziel = ziel;
    project.welt = Welt::Bestueckt;
    project.set_rezept(Some(VorlageRezept {
        samen,
        halbe_strecke: budget,
        meer_hoehe: Some(64.0),
    }));

    let mut elemente = Vec::new();
    for el in STARTER {
        let mut mesh = primitives::generate(el.art, el.a, el.b, el.segs);
        mesh.name = el.name.to_string();
        let netz = project.library.add_mesh(mesh);
        let stoff = project
            .library
            .add_material(Material::colored(el.name, el.farbe));
        let (x, z) = (mitte_x + el.dx, mitte_z + el.dz);
        let grund = re_world::relief::hoehe(x as f64, z as f64) as f32;
        let gebacken = [x, el.heben + grund, z];
        project.scene.insert(
            None,
            Node {
                name: el.name.to_string(),
                transform: Transform {
                    translation: gebacken,
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    scale: [1.0; 3],
                },
                kind: NodeKind::MeshInstance {
                    mesh: netz,
                    material: Some(stoff),
                    skeleton_node: None,
                },
                ..Default::default()
            },
        );
        elemente.push(json!({
            "name": el.name, "netz": netz.0, "material": stoff.0, "ort": gebacken,
        }));
    }

    // Blick vom Westrand die Welt hinauf — dieselbe Rahmung wie der
    // headless Rezept-Boot (Kiste 2): Augen orthogonal, Osten, Pitch -0.18.
    {
        let mut st = s
            .lock()
            .map_err(|_| "Editor-Sperre vergiftet".to_string())?;
        st.camera.position = glam::Vec3::new(eye_x, 140.0, 0.0);
        st.camera.yaw = std::f32::consts::FRAC_PI_2;
        st.camera.pitch = -0.18;
    }

    let mut doc = lock(d)?;
    doc.project = Some(project);
    doc.path = None;
    doc.dirty = true;
    Ok(json!({
        "ok": true,
        "name": name,
        "ziel": ziel.schluessel(),
        "welt": "bestueckt",
        "samen": samen,
        "elemente": elemente,
        "kamera": [eye_x, 140.0, 0.0, std::f32::consts::FRAC_PI_2, -0.18],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::CapabilityRegistry;
    use serde_json::json;
    use std::fs;

    /// Kamera-Zelle für die Test-Registrierungen (project.start verbiegt sie).
    fn zustand() -> SharedEditorState {
        Arc::new(Mutex::new(crate::EditorState::new(glam::Vec3::ZERO)))
    }

    #[test]
    fn neu_und_info() {
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(
            &mut reg,
            doc.clone(),
            Arc::new(Workspace::from_env_or_cwd()),
            zustand(),
        );
        assert!(!reg.call("project.info", json!({})).unwrap()["geladen"]
            .as_bool()
            .unwrap());
        reg.call("project.new", json!({ "name": "Demo" })).unwrap();
        let info = reg.call("project.info", json!({})).unwrap();
        assert!(info["geladen"].as_bool().unwrap());
        assert_eq!(info["name"], json!("Demo"));
        assert!(info["dirty"].as_bool().unwrap());
        // Ohne Felder gilt der Standard der Vorlage.
        assert_eq!(info["ziel"], json!("desktop"));
        assert_eq!(info["welt"], json!("leer"));
    }

    #[test]
    fn neu_mit_vorlage_und_ehrliche_abweis() {
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(
            &mut reg,
            doc.clone(),
            Arc::new(Workspace::from_env_or_cwd()),
            zustand(),
        );
        let r = reg
            .call(
                "project.new",
                json!({ "name": "Insel", "ziel": "steamdeck", "welt": "bestueckt" }),
            )
            .unwrap();
        assert_eq!(r["ziel"], json!("steamdeck"));
        assert_eq!(r["welt"], json!("bestueckt"));
        let info = reg.call("project.info", json!({})).unwrap();
        assert_eq!(info["ziel"], json!("steamdeck"));
        assert_eq!(info["welt"], json!("bestueckt"));
        assert_eq!(
            info["ziel_label"],
            json!("Steam Deck · SteamOS (x86_64, Vulkan)")
        );
        // Unbekanntes Ziel → Absage mit Möglichkeitliste, Blatt bleibt unangetastet.
        let e = reg
            .call("project.new", json!({ "name": "x", "ziel": "dreamcast" }))
            .unwrap_err()
            .to_string();
        assert!(e.contains("dreamcast") && e.contains("switch-1"), "{e}");
        let info = reg.call("project.info", json!({})).unwrap();
        assert_eq!(info["name"], json!("Insel"));
        // Unbekannte Füllung → ebenso.
        let e = reg
            .call("project.new", json!({ "welt": "voll" }))
            .unwrap_err()
            .to_string();
        assert!(e.contains("bestueckt"), "{e}");
    }

    #[test]
    fn vorlage_set_aendert_blatt_und_macht_dreckig() {
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(
            &mut reg,
            doc.clone(),
            Arc::new(Workspace::from_env_or_cwd()),
            zustand(),
        );
        // Ohne Projekt: ehrliche Absage.
        assert!(reg
            .call("project.vorlage.set", json!({ "ziel": "web" }))
            .is_err());
        reg.call("project.new", json!({ "name": "Konsole" }))
            .unwrap();
        doc.lock().unwrap().dirty = false;
        let r = reg
            .call(
                "project.vorlage.set",
                json!({ "ziel": "ps5", "welt": "bestueckt" }),
            )
            .unwrap();
        assert_eq!(r["ziel"], json!("ps5"));
        assert_eq!(r["welt"], json!("bestueckt"));
        assert!(doc.lock().unwrap().is_dirty(), "Setzen macht dreckig");
        // Kein Feld gesetzt → Absage statt No-op (Tipplerei bleibt sichtbar).
        assert!(reg.call("project.vorlage.set", json!({})).is_err());
        // Unbekanntes Ziel → Absage, Blatt bleibt bei ps5.
        assert!(reg
            .call("project.vorlage.set", json!({ "ziel": "wii" }))
            .is_err());
        let info = reg.call("project.info", json!({})).unwrap();
        assert_eq!(info["ziel"], json!("ps5"));
    }

    #[test]
    fn save_und_load_roundtrip() {
        let dir = std::env::temp_dir().join(format!("re_editor_proj_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo.wbproj");

        let ws = Arc::new(Workspace::new(&dir));
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(&mut reg, doc.clone(), ws.clone(), zustand());
        reg.call("project.new", json!({ "name": "Roundtrip", "ziel": "ps4" }))
            .unwrap();
        reg.call("project.save", json!({ "path": "demo.wbproj" }))
            .unwrap();
        // Ausbruch aus dem Workspace: abgelehnt, bevor etwas geschrieben wird.
        assert!(reg
            .call("project.save", json!({ "path": "../../entkommen.wbproj" }))
            .is_err());
        assert!(reg
            .call("project.save", json!({ "path": "/tmp/entkommen.wbproj" }))
            .is_err());
        assert!(!std::path::Path::new("/tmp/entkommen.wbproj").exists());

        // Neues Dokument, dann laden.
        let doc2 = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let mut reg2 = CapabilityRegistry::new();
        register_project_tools(&mut reg2, doc2.clone(), ws, zustand());
        reg2.call("project.load", json!({ "path": path })).unwrap();
        let info = reg2.call("project.info", json!({})).unwrap();
        assert_eq!(info["name"], json!("Roundtrip"));
        assert_eq!(info["ziel"], json!("ps4"), "Ziel wandert durch die Datei");
        assert!(!info["dirty"].as_bool().unwrap());
        assert!(info["pfad"].as_str().unwrap().ends_with("demo.wbproj"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn close_leert_das_dokument() {
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_named("X")));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(
            &mut reg,
            doc.clone(),
            Arc::new(Workspace::from_env_or_cwd()),
            zustand(),
        );
        assert!(reg.call("project.info", json!({})).unwrap()["geladen"]
            .as_bool()
            .unwrap());
        reg.call("project.close", json!({})).unwrap();
        assert!(!reg.call("project.info", json!({})).unwrap()["geladen"]
            .as_bool()
            .unwrap());
    }

    #[test]
    fn load_fehlender_pfad_fehler() {
        let dir = std::env::temp_dir().join(format!("re_editor_proj_err_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(
            &mut reg,
            doc.clone(),
            Arc::new(Workspace::new(&dir)),
            zustand(),
        );
        assert!(reg
            .call("project.load", json!({ "path": "gibt-es-nicht.wbproj" }))
            .is_err());
        assert!(reg
            .call("project.load", json!({ "path": "/etc/passwd" }))
            .is_err());
        assert!(reg.call("project.save", json!({})).is_err()); // kein Pfad
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_start_backt_rezept_ensemble_kamera_und_beweist_einbackung() {
        re_world::relief::setze_weltgleich(0);
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let zustand = Arc::new(Mutex::new(crate::EditorState::new(glam::Vec3::ZERO)));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(
            &mut reg,
            doc.clone(),
            Arc::new(Workspace::from_env_or_cwd()),
            zustand.clone(),
        );
        let r = reg
            .call("project.start", json!({ "ziel": "desktop", "name": "Aue" }))
            .unwrap();
        assert!(r["ok"].as_bool().unwrap());
        assert_eq!(r["welt"], json!("bestueckt"));
        assert_eq!(r["samen"], json!(0));
        {
            let d = doc.lock().unwrap();
            let p = d.project.as_ref().expect("Blatt liegt an");
            // Rezept des Ziels: Strecken-Hälfte aus dem Budget, Meer ja.
            let rezept = p.rezept().expect("Rezept im Blatt");
            assert_eq!(rezept.samen, 0);
            assert_eq!(rezept.halbe_strecke, 3600.0);
            assert_eq!(rezept.meer_hoehe, Some(64.0));
            // Ensemble: jedes STARTER-Element als Knoten mit eigenem Netz
            // und eigener flacher Farbe — und auf dem Relief eingebacken.
            assert_eq!(p.scene.nodes.len(), STARTER.len());
            assert_eq!(p.library.meshes.len(), STARTER.len());
            assert_eq!(p.library.materials.len(), STARTER.len());
            for (spec, knoten) in STARTER.iter().zip(p.scene.nodes.values()) {
                assert_eq!(knoten.name, spec.name);
                let ort = knoten.transform.translation;
                let grund = re_world::relief::hoehe(ort[0] as f64, ort[2] as f64) as f32;
                assert!(
                    (ort[1] - (spec.heben + grund)).abs() < 1e-3,
                    "{}: Y {ort:?} nicht eingebacken (erwartet {})",
                    spec.name,
                    spec.heben + grund
                );
                match knoten.kind {
                    re_core::scene::NodeKind::MeshInstance { material, .. } => {
                        let stoff = material.expect("Stoff am Element");
                        assert_eq!(p.library.materials[&stoff].base_color, spec.farbe);
                    }
                    _ => panic!("{}: kein MeshInstance", spec.name),
                }
            }
            assert!(d.dirty && d.path.is_none());
        }
        // Kamerablick vom Westrand — wirkt ab nächstem Tick im Fenster.
        let st = zustand.lock().unwrap();
        assert_eq!(st.camera.position.x, -3536.0);
        assert_eq!(st.camera.yaw, std::f32::consts::FRAC_PI_2);
        drop(st);
        // Abweisungen heben nichts auf: neues Blatt, fremder Schlüssel,
        // unbekanntes Ziel.
        let vor = doc.lock().unwrap().fingerprint();
        assert!(reg.call("project.start", json!({})).is_err());
        assert!(reg.call("project.start", json!({ "ziel": "c64" })).is_err());
        assert!(reg
            .call("project.start", json!({ "ziel": "web", "farbe": "blau" }))
            .is_err());
        assert_eq!(doc.lock().unwrap().fingerprint(), vor);
        // Kleines Ziel: Web-Budget rahmt eine kleinere Welt.
        reg.call("project.start", json!({ "ziel": "web" })).unwrap();
        let d = doc.lock().unwrap();
        assert_eq!(
            d.project.as_ref().unwrap().rezept().unwrap().halbe_strecke,
            640.0
        );
        drop(d);
        // ── Same 7 und die leere Karte — alle Same-Biegungen liegen in
        // diesem einen Test, der Reihe nach: der Gleichklang ist eine
        // globale Zelle, zwei Testfäden, die sie umwerfen, stoßen sich.
        re_world::relief::setze_weltgleich(7);
        reg.call("project.start", json!({ "ziel": "desktop", "samen": 7 }))
            .unwrap();
        assert_eq!(re_world::relief::weltgleich(), 7);
        {
            let d = doc.lock().unwrap();
            let p = d.project.as_ref().unwrap();
            assert_eq!(p.rezept().unwrap().samen, 7);
            let ort = p.scene.nodes.values().next().unwrap().transform.translation;
            let grund = re_world::relief::hoehe(ort[0] as f64, ort[2] as f64) as f32;
            let heben = STARTER[0].heben;
            assert!((ort[1] - (heben + grund)).abs() < 1e-3);
        }
        // scene.neu: leere Karte im selben Projekt — Ziel bleibt, Inhalt weg.
        let r = reg.call("scene.neu", json!({})).unwrap();
        assert_eq!(r["ziel"], json!("desktop"));
        {
            let d = doc.lock().unwrap();
            let p = d.project.as_ref().unwrap();
            assert!(p.scene.nodes.is_empty());
            assert!(p.library.meshes.is_empty());
            assert!(p.library.materials.is_empty());
            assert!(
                p.rezept().is_none(),
                "Rezept muss mit der Scene leer werden"
            );
            assert_eq!(p.name, r["name"].as_str().unwrap());
        }
        // Mit Argumenten und ohne Projekt sagt die Tür ehrlich ab.
        assert!(reg.call("scene.neu", json!({ "name": "x" })).is_err());
        doc.lock().unwrap().close();
        assert!(reg.call("scene.neu", json!({})).is_err());
        re_world::relief::setze_weltgleich(0);
    }
}
