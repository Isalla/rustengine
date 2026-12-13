use crate::animation::Animation;
use crate::id::{AnimationId, MaterialId, MeshId, SkeletonId, TileMapId, TileSetId};
use crate::material::Material;
use crate::mesh::Mesh;
use crate::scene::Scene;
use crate::skeleton::Skeleton;
use crate::tileset::{TileMap, TileSet};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

/// Reusable asset store: everything a scene node can reference.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub meshes: BTreeMap<MeshId, Mesh>,
    pub skeletons: BTreeMap<SkeletonId, Skeleton>,
    pub animations: BTreeMap<AnimationId, Animation>,
    pub materials: BTreeMap<MaterialId, Material>,
    #[serde(default)]
    pub tilesets: BTreeMap<TileSetId, TileSet>,
    #[serde(default)]
    pub tilemaps: BTreeMap<TileMapId, TileMap>,
    pub(crate) next_mesh: u32,
    pub(crate) next_skeleton: u32,
    pub(crate) next_animation: u32,
    pub(crate) next_material: u32,
    #[serde(default)]
    pub(crate) next_tileset: u32,
    #[serde(default)]
    pub(crate) next_tilemap: u32,
}

impl Library {
    pub fn add_mesh(&mut self, mut mesh: Mesh) -> MeshId {
        let id = MeshId(self.next_mesh);
        self.next_mesh += 1;
        if mesh.name.is_empty() {
            mesh.name = format!("Mesh_{}", id);
        }
        self.meshes.insert(id, mesh);
        id
    }

    pub fn add_skeleton(&mut self, mut sk: Skeleton) -> SkeletonId {
        let id = SkeletonId(self.next_skeleton);
        self.next_skeleton += 1;
        if sk.name.is_empty() {
            sk.name = format!("Skeleton_{}", id);
        }
        self.skeletons.insert(id, sk);
        id
    }

    pub fn add_animation(&mut self, mut anim: Animation) -> AnimationId {
        let id = AnimationId(self.next_animation);
        self.next_animation += 1;
        if anim.name.is_empty() {
            anim.name = format!("Animation_{}", id);
        }
        self.animations.insert(id, anim);
        id
    }

    pub fn add_material(&mut self, mut mat: Material) -> MaterialId {
        let id = MaterialId(self.next_material);
        self.next_material += 1;
        if mat.name.is_empty() {
            mat.name = format!("Material_{}", id);
        }
        self.materials.insert(id, mat);
        id
    }

    pub fn add_tileset(&mut self, mut ts: TileSet) -> TileSetId {
        let id = TileSetId(self.next_tileset);
        self.next_tileset += 1;
        if ts.name.is_empty() {
            ts.name = format!("TileSet_{}", id);
        }
        self.tilesets.insert(id, ts);
        id
    }

    pub fn add_tilemap(&mut self, mut tm: TileMap) -> TileMapId {
        let id = TileMapId(self.next_tilemap);
        self.next_tilemap += 1;
        if tm.name.is_empty() {
            tm.name = format!("TileMap_{}", id);
        }
        self.tilemaps.insert(id, tm);
        id
    }

    /// Copy an asset under a fresh id (so instances can be edited independently).
    pub fn duplicate_mesh(&mut self, id: MeshId) -> Result<MeshId> {
        let m = self.meshes.get(&id).context("mesh not found")?.clone();
        Ok(self.add_mesh(m))
    }

    pub fn duplicate_skeleton(&mut self, id: SkeletonId) -> Result<SkeletonId> {
        let mut s = self
            .skeletons
            .get(&id)
            .context("skeleton not found")?
            .clone();
        s.name = format!("{} (copy)", s.name);
        Ok(self.add_skeleton(s))
    }

    pub fn duplicate_animation(&mut self, id: AnimationId) -> Result<AnimationId> {
        let mut a = self
            .animations
            .get(&id)
            .context("animation not found")?
            .clone();
        a.name = format!("{} (copy)", a.name);
        Ok(self.add_animation(a))
    }
}

/// M16-Vorlage: die Zielplattform, auf der das Projekt später laufen soll.
/// Die Wahl steht im Projektblatt; Türen, die ein Ziel nicht trägt, sagen
/// ehrlich ab (Paritäts-Doktrin: sie bleiben sichtbar, sie verschwinden
/// nicht). Das ist **kein** Qualitäts-Downgrade — das war M13 und bleibt
/// verworfen (ADR-0005): hier geht es darum, welche Türen gelten, nicht
/// wie viele Pixel sie malen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ziel {
    #[default]
    Desktop,
    Web,
    Steamdeck,
    #[serde(rename = "switch-1")]
    Switch1,
    #[serde(rename = "switch-2")]
    Switch2,
    Ps4,
    Ps5,
    XboxOne,
    XboxSeries,
}

impl Ziel {
    /// Alle Ziele in Vorlagenreihenfolge — erst was diese Maschine baut,
    /// dann die deklarierten, zuletzt die hinter NDA.
    pub const ALLE: &'static [Ziel] = &[
        Ziel::Desktop,
        Ziel::Web,
        Ziel::Steamdeck,
        Ziel::Switch1,
        Ziel::Switch2,
        Ziel::Ps4,
        Ziel::Ps5,
        Ziel::XboxOne,
        Ziel::XboxSeries,
    ];

    /// Blatt-Schlüssel — der String in `.wbproj` und in Tür-Argumenten.
    pub fn schluessel(&self) -> &'static str {
        match self {
            Ziel::Desktop => "desktop",
            Ziel::Web => "web",
            Ziel::Steamdeck => "steamdeck",
            Ziel::Switch1 => "switch-1",
            Ziel::Switch2 => "switch-2",
            Ziel::Ps4 => "ps4",
            Ziel::Ps5 => "ps5",
            Ziel::XboxOne => "xbox-one",
            Ziel::XboxSeries => "xbox-series",
        }
    }

    pub fn from_schluessel(s: &str) -> Option<Ziel> {
        Ziel::ALLE.iter().copied().find(|z| z.schluessel() == s)
    }

    /// Mögliche Werte als Liste — gehört in jede Absage.
    pub fn alle_schluessel() -> String {
        Ziel::ALLE
            .iter()
            .map(|z| z.schluessel())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Wie das Ziel heißt.
    pub fn label(&self) -> &'static str {
        match self {
            Ziel::Desktop => "Desktop-PC · Linux, Windows, macOS",
            Ziel::Web => "Web · wasm32 + WebGPU",
            Ziel::Steamdeck => "Steam Deck · SteamOS (x86_64, Vulkan)",
            Ziel::Switch1 => "Nintendo Switch 1 · Homebrew & SDK",
            Ziel::Switch2 => "Nintendo Switch 2 · SDK",
            Ziel::Ps4 => "PlayStation 4 · Devkit",
            Ziel::Ps5 => "PlayStation 5 · Devkit",
            Ziel::XboxOne => "Xbox One · ID@Xbox",
            Ziel::XboxSeries => "Xbox Series X|S · ID@Xbox",
        }
    }

    /// Was diese Maschine über das Ziel aussagt — gebaut, deklariert oder
    /// hinter NDA. Nichts hier behauptet mehr, als `docs/web.md` und
    /// `docs/console-porting.md` hergeben.
    pub fn status(&self) -> &'static str {
        match self {
            Ziel::Desktop => "gebaut und hier bewiesen",
            Ziel::Web => "Deklaration — der Browser-Bau kennt bisher nur das web-demo",
            Ziel::Steamdeck => "Tür-Auslage wie Desktop (x86_64 Linux); das Hardware-Budget gilt der Qualität, nicht den Türen",
            Ziel::Switch1 => "Homebrew öffentlich verfolgt — wartet auf Hardware, nicht auf Vertrag",
            Ziel::Switch2 => "Devkit hinter NDA — Backend im privaten Repository",
            Ziel::Ps4 | Ziel::Ps5 => "Devkit hinter NDA — Backend im privaten Repository",
            Ziel::XboxOne | Ziel::XboxSeries => "Devkit hinter NDA — Backend im privaten Repository",
        }
    }

    /// Standardwahl? (`skip_serializing_if`: alte `.wbproj`-Dateien bleiben
    /// byte-identisch, solange das Projekt auf Desktop zielt.)
    pub fn ist_standard(&self) -> bool {
        matches!(self, Ziel::Desktop)
    }

    /// Welt-Halbstrecke der bestückten Vorlage (Meter, in beide
    /// X-Richtungen). Das ist die **Vorlagenwahl** — wie viel Welt ein
    /// neues Projekt ehrlich zeigt, gemerkt an Display und Speicher des
    /// Ziels — kein Engine-Limit und keine Qualitätsstufe (M13 bleibt
    /// verworfen); desktop nutzt die seit M14 bewiesene
    /// Flugstrecke 2 · 3600 m.
    pub fn welt_budget(&self) -> f64 {
        match self {
            Ziel::Desktop => 3_600.0,
            Ziel::Steamdeck | Ziel::Switch2 => 1_760.0,
            Ziel::Ps5 | Ziel::XboxSeries => 2_560.0,
            Ziel::Ps4 | Ziel::XboxOne => 1_280.0,
            Ziel::Switch1 => 960.0,
            Ziel::Web => 640.0,
        }
    }

    /// Hardware-Realität, die kein Sperren ist: eingebaute oder als
    /// Zubehör gangbare Geräte, die die Tür ohnehin ehrlich aufzählt.
    /// Ein Hinweis ist ein Versprechen textur, keine Gate-Tabelle.
    pub fn hinweise(&self) -> &'static [&'static str] {
        match self {
            Ziel::Desktop => &[],
            Ziel::Web => &[
                "Browser-Grenzen (WebGPU-Spec): 4 Bind-Gruppen, 256 MB Buffer, 8192² Textur",
                "Gerätekette fehlt in diesem Bau — WebAudio wäre ein eigener Schritt",
            ],
            Ziel::Steamdeck => &["Mikrofone eingebaut (Dual); VR über SteamVR möglich"],
            Ziel::Switch1 => {
                &["Mikrofon: nur Headset-Zubehör an der 3,5-mm-Klinke — je nach Spiel"]
            }
            Ziel::Switch2 => {
                &["Mikrofon eingebaut (GameChat), zusätzlich Klinke am Pro-Controller"]
            }
            Ziel::Ps4 => {
                &["Mikrofon: Headset-Klinke am DS4 oder PS-Kamera — Zubehör, je nach Spiel"]
            }
            Ziel::Ps5 => &[
                "Mikrofon im DualSense-Array eingebaut, zusätzlich Klinke",
                "VR: PSVR2",
            ],
            Ziel::XboxOne => {
                &["Mikrofon: Headset-Klinke am Controller — gängiger Weg, aber Zubehör"]
            }
            Ziel::XboxSeries => {
                &["Mikrofon: Headset-Klinke am Controller — gängiger Weg, aber Zubehör"]
            }
        }
    }
}

/// Füllung der Vorlage — was das Projekt beim Start zeigen soll.
/// Die *gewählte* Absicht beim Anlegen; was wirklich in der Szene steht,
/// melden die Zähler in `project.info`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Welt {
    #[default]
    Leer,
    Bestueckt,
}

impl Welt {
    pub const ALLE: &'static [Welt] = &[Welt::Leer, Welt::Bestueckt];

    pub fn schluessel(&self) -> &'static str {
        match self {
            Welt::Leer => "leer",
            Welt::Bestueckt => "bestueckt",
        }
    }

    pub fn from_schluessel(s: &str) -> Option<Welt> {
        Welt::ALLE.iter().copied().find(|w| w.schluessel() == s)
    }

    pub fn alle_schluessel() -> String {
        Welt::ALLE
            .iter()
            .map(|w| w.schluessel())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    pub fn ist_standard(&self) -> bool {
        matches!(self, Welt::Leer)
    }
}

/// M16 1c: das Welt-Rezept der bestückten Vorlage — was `vorlage.bauen`
/// ins Blatt schreibt und was Rendering und Spiel aus den vorhandenen
/// Türen bauen. Deterministisch: gleiches Rezept, gleiche Welt.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct VorlageRezept {
    /// Samenkorn der Welt (0 = unbearbeitetes Feld wie seit M14).
    pub samen: i64,
    /// Halbe Weltstrecke in Metern (in beide X-Richtungen).
    pub halbe_strecke: f64,
    /// Wasserlinie des Meeres in Metern; `None` = ohne Meer.
    pub meer_hoehe: Option<f64>,
}

/// Der Blatt-Schlüssel, unter dem das Rezept in `einstellungen` wohnt.
pub const VORLAGE_SCHLUESSEL: &str = "vorlage.rezept";

/// The document: scene graph plus asset library. Saved as pretty JSON
/// (`.wbproj`) so projects stay diff-able and hand-editable.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    /// M16: Zielplattform der Vorlage. `serde(default)` + skip: ältere
    /// Dateien laden und speichern unverändert, solange Desktop gilt.
    #[serde(default, skip_serializing_if = "Ziel::ist_standard")]
    pub ziel: Ziel,
    /// M16: Füllung der Vorlage (`leer` | `bestueckt`).
    #[serde(default, skip_serializing_if = "Welt::ist_standard")]
    pub welt: Welt,
    pub scene: Scene,
    pub library: Library,
    /// Box AH: die Projektebene der zentralen Einstellungen — flache
    /// Schlüssel mit JSON-Werten, die mit dem Projekt wandern (zweite
    /// Einstellungs-Datei ist das Projekt selbst, kein Sonderpfad).
    /// `serde(default)`: ältere `.wbproj`-Dateien laden unverändert.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub einstellungen: BTreeMap<String, serde_json::Value>,
}

impl Project {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ziel: Ziel::default(),
            welt: Welt::default(),
            scene: Scene::new(),
            library: Library::default(),
            einstellungen: BTreeMap::new(),
        }
    }

    /// Serialization used by [`Self::save`]; the GUI compares it against the
    /// last saved state to detect unsaved changes (close dialog).
    pub fn fingerprint(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    /// Das Welt-Rezept, wenn das Blatt eines trägt (`vorlage.bauen`).
    pub fn rezept(&self) -> Option<VorlageRezept> {
        self.einstellungen
            .get(VORLAGE_SCHLUESSEL)
            .and_then(|v| serde_json::from_value(v.clone()).ok())
    }

    /// Rezept ins Blatt schreiben (`None` entfernt es sauber).
    pub fn set_rezept(&mut self, rezept: Option<VorlageRezept>) {
        match rezept {
            Some(r) => {
                self.einstellungen.insert(
                    VORLAGE_SCHLUESSEL.to_string(),
                    serde_json::to_value(r).unwrap_or(serde_json::Value::Null),
                );
            }
            None => {
                self.einstellungen.remove(VORLAGE_SCHLUESSEL);
            }
        }
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)
                    .with_context(|| format!("create dir {}", dir.display()))?;
            }
        }
        let json = serde_json::to_string_pretty(self).context("serialize project")?;
        std::fs::write(path, json).with_context(|| format!("write {}", path.display()))?;
        Ok(())
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text =
            std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
        let p: Project =
            serde_json::from_str(&text).with_context(|| format!("parse {}", path.display()))?;
        if p.scene.nodes.is_empty() && p.library.meshes.is_empty() && p.name.is_empty() {
            bail!("file does not look like a WorldBuilder project");
        }
        p.validate_structure()
            .with_context(|| format!("validate {}", path.display()))?;
        Ok(p)
    }

    /// Structural sanity check for loaded files: parent/child cycles in the
    /// scene and joint parent cycles in skeletons would send the recursive
    /// helpers (`world_transform`, `walk`, `global_transform`) into endless
    /// recursion. Reject such files at load time instead of crashing later.
    pub fn validate_structure(&self) -> Result<()> {
        use crate::id::NodeId;
        use std::collections::BTreeSet;
        let nodes = &self.scene.nodes;
        // Parent chains must terminate (a cycle revisits a node).
        for (id, node) in nodes {
            let mut cur = node.parent;
            let mut steps = 0usize;
            while let Some(p) = cur {
                if p == *id || steps > nodes.len() {
                    bail!("scene node {id}: parent cycle");
                }
                match nodes.get(&p) {
                    Some(n) => cur = n.parent,
                    None => break, // dangling parent: treated as root boundary
                }
                steps += 1;
            }
        }
        // Children must form a forest over the roots: no cycles, no sharing
        // (a shared child would be walked twice and could hide a cycle).
        let mut visited: BTreeSet<NodeId> = BTreeSet::new();
        let mut stack: Vec<NodeId> = self.scene.roots.clone();
        while let Some(id) = stack.pop() {
            if !visited.insert(id) {
                bail!("scene node {id}: reachable twice (cycle or shared child)");
            }
            if let Some(n) = nodes.get(&id) {
                stack.extend(n.children.iter().copied());
            }
        }
        // Joint parent chains must terminate as well.
        for (sid, skel) in &self.library.skeletons {
            let n = skel.joints.len();
            for j in 0..n {
                let mut cur = skel.joints[j].parent;
                let mut steps = 0usize;
                while let Some(p) = cur {
                    if p == j || steps > n {
                        bail!("skeleton {sid}: joint parent cycle");
                    }
                    if p >= n {
                        break;
                    }
                    cur = skel.joints[p].parent;
                    steps += 1;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Node;
    use crate::transform::Transform;

    #[test]
    fn validate_struktur_erkennt_zyklen() {
        // Parent cycle: A is B's parent and B is A's parent.
        let mut p = Project::new("z");
        let a = p.scene.insert(
            None,
            Node {
                name: "A".into(),
                ..Default::default()
            },
        );
        let b = p.scene.insert(
            Some(a),
            Node {
                name: "B".into(),
                ..Default::default()
            },
        );
        p.scene.get_mut(a).unwrap().parent = Some(b);
        assert!(
            p.validate_structure().is_err(),
            "parent cycle must be rejected"
        );

        // Children cycle without parent backlink, reachable from a root.
        let mut q = Project::new("z");
        let x = q.scene.insert(
            None,
            Node {
                name: "X".into(),
                ..Default::default()
            },
        );
        let y = q.scene.insert(
            None,
            Node {
                name: "Y".into(),
                ..Default::default()
            },
        );
        q.scene.get_mut(x).unwrap().children.push(y);
        q.scene.get_mut(y).unwrap().children.push(x);
        assert!(
            q.validate_structure().is_err(),
            "children cycle must be rejected"
        );

        // Joint parent cycle in a skeleton.
        let mut s = Skeleton::new("s");
        s.joints.push(crate::skeleton::Joint {
            name: "j0".into(),
            parent: Some(1),
            local: Transform::default(),
        });
        s.joints.push(crate::skeleton::Joint {
            name: "j1".into(),
            parent: Some(0),
            local: Transform::default(),
        });
        let mut r = Project::new("z");
        r.library.skeletons.insert(crate::id::SkeletonId(7), s);
        assert!(
            r.validate_structure().is_err(),
            "joint cycle must be rejected"
        );

        // A clean project passes.
        let clean = Project::new("z");
        assert!(clean.validate_structure().is_ok());
    }

    #[test]
    fn roundtrip_json() {
        let mut p = Project::new("test");
        let mesh = crate::primitives::cube(1.0, 1.0, 1.0);
        let m = p.library.add_mesh(mesh);
        let skel = p.library.add_skeleton(Skeleton::humanoid("rig"));
        let sk_node = p.scene.insert(
            None,
            Node {
                name: "rig".into(),
                kind: crate::scene::NodeKind::SkeletonInstance { skeleton: skel },
                ..Default::default()
            },
        );
        p.scene.insert(
            None,
            Node {
                name: "box".into(),
                transform: Transform {
                    translation: [1.0, 0.5, 0.0],
                    ..Default::default()
                },
                kind: crate::scene::NodeKind::MeshInstance {
                    mesh: m,
                    material: None,
                    skeleton_node: Some(sk_node),
                },
                ..Default::default()
            },
        );
        let json = serde_json::to_string(&p).unwrap();
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
    }

    #[test]
    fn vorlage_wandert_mit_und_bleibt_standard_stumm() {
        // Standard (Desktop · leer) schreibt kein Feld — alte Dateien bleiben
        // byte-identisch.
        let p = Project::new("stumm");
        let json = serde_json::to_string(&p).unwrap();
        assert!(
            !json.contains("\"ziel\""),
            "Desktop schreibt nichts: {json}"
        );
        assert!(!json.contains("\"welt\""), "leer schreibt nichts: {json}");
        // Aus der Wahl raus → beide Felder wandern durch die Datei.
        let mut p = Project::new("konsole");
        p.ziel = Ziel::Switch1;
        p.welt = Welt::Bestueckt;
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"switch-1\""), "{json}");
        assert!(json.contains("\"bestueckt\""), "{json}");
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
        // Blatt ohne die Felder (alte Datei) → Standard.
        let alt: Project =
            serde_json::from_str(&serde_json::to_string(&Project::new("alt")).unwrap()).unwrap();
        assert_eq!(alt.ziel, Ziel::Desktop);
        assert_eq!(alt.welt, Welt::Leer);
        // Jeder Schlüssel ist rundgängig und der serde-Name.
        for z in Ziel::ALLE {
            assert_eq!(Ziel::from_schluessel(z.schluessel()), Some(*z));
            let v = serde_json::to_value(*z).unwrap();
            assert_eq!(v.as_str(), Some(z.schluessel()), "serde-Key {z:?}");
        }
        for w in Welt::ALLE {
            assert_eq!(Welt::from_schluessel(w.schluessel()), Some(*w));
        }
        // Unbekannter Key lädt nicht (Tippererei in .wbproj fliegt auf).
        assert!(serde_json::from_value::<Ziel>(serde_json::json!("dreamcast")).is_err());
    }

    #[test]
    fn welt_budget_und_rezept_bleiben_stumm_bis_man_baut() {
        // Budget: desktop = bewiesene Flugstrecke, schwache Ziele kleiner,
        // jede Zahl strikt positiv und hochstens die bewiesene Strecke.
        for z in Ziel::ALLE {
            let b = z.welt_budget();
            assert!(b > 0.0 && b <= 3_600.0, "{z:?} Budget {b}");
        }
        assert!(Ziel::Desktop.welt_budget() > Ziel::Ps5.welt_budget());
        assert!(Ziel::Ps5.welt_budget() > Ziel::Ps4.welt_budget());
        assert!(Ziel::Ps4.welt_budget() > Ziel::Switch1.welt_budget());
        assert!(Ziel::Switch1.welt_budget() > Ziel::Web.welt_budget());
        // Rezept: ohne Bau kein Feld — alte Blätter bleiben byteidentisch.
        let mut p = Project::new("still");
        assert!(p.rezept().is_none());
        assert!(!p.fingerprint().contains("vorlage.rezept"));
        let vor = p.fingerprint();
        p.set_rezept(None);
        assert_eq!(p.fingerprint(), vor, "None-loeschen ist spaeter");
        p.set_rezept(Some(VorlageRezept {
            samen: -7,
            halbe_strecke: 1_280.0,
            meer_hoehe: Some(64.0),
        }));
        let json = p.fingerprint();
        assert!(json.contains("vorlage.rezept"), "{json}");
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
        let r = back.rezept().unwrap();
        assert_eq!((r.samen, r.halbe_strecke), (-7, 1280.0));
        assert_eq!(r.meer_hoehe, Some(64.0));
        // Meerlos geht auch.
        let r2 = VorlageRezept {
            samen: 3,
            halbe_strecke: 640.0,
            meer_hoehe: None,
        };
        p.set_rezept(Some(r2.clone()));
        assert_eq!(p.rezept().unwrap(), r2);
    }
}
