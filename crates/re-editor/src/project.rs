//! Worldbuilder-Projekt-Loader (M4e): `.wbproj`-Dateien laden, speichern
//! und als Dokument halten. Der Zustand (Pfad, Dirty-Flag) lebt im
//! [`ProjectDoc`] — der Inhalt ist ein `re_core::Project`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::{CapabilityRegistry, ToolSpec};
use re_core::project::{Project, Welt, Ziel};
use serde_json::json;

use crate::workspace::Workspace;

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

#[cfg(test)]
mod tests {
    use super::*;
    use re_agent::CapabilityRegistry;
    use serde_json::json;
    use std::fs;

    #[test]
    fn neu_und_info() {
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(
            &mut reg,
            doc.clone(),
            Arc::new(Workspace::from_env_or_cwd()),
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
        register_project_tools(&mut reg, doc.clone(), ws.clone());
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
        register_project_tools(&mut reg2, doc2.clone(), ws);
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
        register_project_tools(&mut reg, doc.clone(), Arc::new(Workspace::new(&dir)));
        assert!(reg
            .call("project.load", json!({ "path": "gibt-es-nicht.wbproj" }))
            .is_err());
        assert!(reg
            .call("project.load", json!({ "path": "/etc/passwd" }))
            .is_err());
        assert!(reg.call("project.save", json!({})).is_err()); // kein Pfad
        let _ = fs::remove_dir_all(&dir);
    }
}
