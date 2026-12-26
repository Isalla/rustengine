//! Animations-Editor-Kern (M8 Animation Box C): Clip-Bibliothek als
//! Dokument, das hier bearbeitet wird, plus Scrubbing durch den reinen
//! Auswerter aus `re_core::anim`.
//!
//! Doppelte Adressierbarkeit (M11, ADR-0001): Jede Editier-Aktion —
//! Clip wählen, scrubben, Tasten setzen/löschen, Kurve abtasten,
//! speichern — ist eine Capability unter `anim.*`. Das Timeline-Panel
//! malt, was die Registry meldet, und ruft selbst nur Capabilities an;
//! dieselben Werkzeuge kann die Agentin (und später MCP) benutzen.
//!
//! Parität: Die Pose ist kein nachgeführter Zweit-Zustand, sondern
//! jedes Mal die frische Auswertung des CPU-Referenzkerns
//! (`Pose::bind` + `apply_clip`) — Scrubben ist eine reine Funktion
//! von (Skeleton, Clip, Zeit), genau die Scrub- und Offline-Render-
//! Voraussetzung aus `cinema.md`. Das Gegenstück-Tor vergleicht den
//! Registry-Weg Zug um Zug gegen den direkten Kernaufruf.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use re_agent::capability::ToolSpec;
use re_core::anim::Pose;
use re_core::animation::{Animation, ChannelPath, Interpolation, KeyValue, Space, Target};
use re_core::id::{AnimationId, SkeletonId};
use re_core::project::Project;
use re_core::skeleton::Skeleton;
use re_core::transform::Transform;
use re_plugin::{
    EnginePlugin, PanelSpec, PluginDescriptor, PluginError, PluginHost, Seam, PLUGIN_API_VERSION,
};
use re_world::pose::PoseSystem;
use serde_json::{json, Value};

use crate::project::SharedProjectDoc;
use crate::workspace::Workspace;

/// Standard-Abtastschritte der Kurve (Panel-Länge, gedeckelt).
pub const KURVE_SAMPLES: u32 = 64;

/// Welche Komponenten ein Kanal probt — Rotation als Quaternion, der
/// Rest als Vektor; das Panel zeichnet genau so viele Polylinien.
pub fn komponenten_zahl(path: ChannelPath) -> usize {
    match path {
        ChannelPath::Rotation => 4,
        _ => 3,
    }
}

fn pfad_name(path: ChannelPath) -> &'static str {
    match path {
        ChannelPath::Translation => "translation",
        ChannelPath::Rotation => "rotation",
        ChannelPath::Scale => "scale",
    }
}

/// Der editierte Zustand: Skelett + Clip-Bibliothek + Abspiel-Position.
/// Handbedient über die Registry; Beweiskanal ist `zustand()`.
#[derive(Default)]
pub struct AnimDoc {
    pub skeleton: Skeleton,
    pub clips: BTreeMap<AnimationId, Animation>,
    /// Nächste freie Clip-Id (eigener Zähler, wie der VFX-Graph).
    naechste: u32,
    pub active: Option<AnimationId>,
    /// Gewählter Kanal im aktiven Clip (Kurven-Lane).
    pub selected: Option<usize>,
    pub time: f32,
    pub playing: bool,
    /// Häut-Bindung des Viewports (M8 Editor-Häutung): die
    /// Projekt-Skelett-Id, deren Bones von dieser Pose gelebt werden.
    /// `None` = reines Dokument (Vorführ-Puppe ohne eigene Geometrie).
    pub skin_bind: Option<SkeletonId>,
}

impl AnimDoc {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inhalt der eingebauten Vorführ-Puppe: drei Gelenke, zwei Loops.
    /// Bewusstwincklig klein — das Panel braucht keine Datei, um etwas
    /// zu zeigen, und die Tore brauchen keinen Fixture-Ordner.
    pub fn demo(&mut self) -> (usize, usize) {
        let mut skel = Skeleton::new("puppe");
        skel.add_joint("root", None, Transform::default());
        skel.add_joint(
            "arm",
            Some(0),
            Transform {
                translation: [0.4, 0.0, 0.0],
                ..Transform::default()
            },
        );
        skel.add_joint(
            "bein",
            Some(0),
            Transform {
                translation: [0.0, -0.6, 0.0],
                ..Transform::default()
            },
        );
        self.skeleton = skel;
        self.clips.clear();
        self.naechste = 0;

        let mut wippen = Animation::new("wippen");
        let mut arm = re_core::animation::Channel {
            target: Target::Joint("arm".into()),
            path: ChannelPath::Rotation,
            interpolation: Interpolation::Linear,
            space: Space::Absolute,
            keys: Vec::new(),
        };
        arm.set_key(0.0, KeyValue::Quat([0.0, 0.0, 0.0, 1.0]));
        let q = glam::Quat::from_rotation_z(0.6).to_array();
        arm.set_key(0.5, KeyValue::Quat(q));
        arm.set_key(1.0, KeyValue::Quat([0.0, 0.0, 0.0, 1.0]));
        wippen.channels.push(arm);
        wippen.looping = true;

        let mut schritt = Animation::new("schritt");
        let mut root = re_core::animation::Channel {
            target: Target::Joint("root".into()),
            path: ChannelPath::Translation,
            interpolation: Interpolation::Linear,
            space: Space::Absolute,
            keys: Vec::new(),
        };
        root.set_key(0.0, KeyValue::Vec3([0.0, 0.0, 0.0]));
        root.set_key(0.5, KeyValue::Vec3([0.0, 0.2, 0.0]));
        root.set_key(1.0, KeyValue::Vec3([0.0, 0.0, 0.0]));
        schritt.channels.push(root);
        schritt.looping = true;

        self.clips.insert(AnimationId(self.naechste), wippen);
        self.naechste += 1;
        self.clips.insert(AnimationId(self.naechste), schritt);
        self.naechste += 1;
        self.active = Some(AnimationId(0));
        self.selected = Some(0);
        self.time = 0.0;
        self.playing = false;
        (3, 2)
    }

    /// Der aktive Clip, soweit vorhanden.
    pub fn clip(&self) -> Option<&Animation> {
        self.active.and_then(|id| self.clips.get(&id))
    }

    pub fn clip_mut(&mut self) -> Option<&mut Animation> {
        self.active.and_then(|id| self.clips.get_mut(&id))
    }

    /// Spieldauer des aktiven Clips (0 ohne Clip).
    pub fn dauer(&self) -> f32 {
        self.clip().map(|c| c.duration()).unwrap_or(0.0)
    }

    /// Zeit in den Bereich des aktiven Clips biegen: Loop-Clips
    /// wrappen wie `wrap_time` im Kern, sonst Klemmen — damit die
    /// angezeigte Nadel dieselbe Pose sieht, die der Kern malt.
    pub fn biegen(&self, t: f32) -> f32 {
        match self.clip() {
            Some(c) if c.duration() > 0.0 => {
                if c.looping {
                    t.rem_euclid(c.duration())
                } else {
                    t.clamp(0.0, c.duration())
                }
            }
            _ => 0.0,
        }
    }

    pub fn seek(&mut self, t: f32) -> f32 {
        self.time = self.biegen(t);
        self.time
    }

    pub fn step(&mut self, dt: f32) -> f32 {
        let t = self.biegen(self.time + dt);
        self.time = t;
        t
    }

    /// Die Pose des aktiven Clips bei `time` — jedes Mal frisch aus
    /// dem reinen Auswerter, nie ein nachgeführter Zweit-Zustand.
    pub fn pose(&self) -> Pose {
        let mut pose = Pose::bind(&self.skeleton);
        if let Some(clip) = self.clip() {
            pose.apply_clip(&self.skeleton, clip, self.time);
        }
        pose
    }

    /// Bone-Space-Matrizen der aktuellen Pose — exakt der Weg, den
    /// `PoseSystem` in der ECS geht; der Viewport hängt später hier.
    pub fn bones(&self) -> Vec<glam::Mat4> {
        PoseSystem::bone_matrices(&self.skeleton, &self.pose())
    }

    /// Takt der Wiedergabe: schiebt die Zeit nur beim Spiel weiter —
    /// der Editor-Rahmen ruft das jeden Durchlauf. Ohne Wiedergabe
    /// schreibt es keinen Zustand (Idle darf nicht driften).
    pub fn tick(&mut self, dt: f32) -> f32 {
        if self.playing {
            self.step(dt)
        } else {
            self.time
        }
    }

    /// Haut für den Viewport: `(Skelett, Bone-Matrizen)` bei gesetzter
    /// Bindung — unverändert der `bones()`-Kernweg, ohne Bindung `None`.
    pub fn skin_bones(&self) -> Option<(SkeletonId, Vec<glam::Mat4>)> {
        self.skin_bind.map(|id| (id, self.bones()))
    }

    /// Projekt-Animation als Bearbeitungsquelle übernehmen und dabei
    /// häuten: Skelett und Animation in den Dokumentclip kopieren,
    /// aktiv setzen, Zeit null, Bindung aufs Projekt-Skelett. Die
    /// Gelenk-Indizes der Mesh-Häute verweisen auf dasselbe Skelett —
    /// der Viewport häutet deshalb über `skin_bones()`.
    pub fn import_scene(
        &mut self,
        project: &Project,
        skeleton: SkeletonId,
        animation: AnimationId,
    ) -> Result<usize, String> {
        let skel = project
            .library
            .skeletons
            .get(&skeleton)
            .ok_or_else(|| format!("kein Skelett mit Id {}", skeleton.0))?
            .clone();
        let anim = project
            .library
            .animations
            .get(&animation)
            .ok_or_else(|| format!("keine Animation mit Id {}", animation.0))?
            .clone();
        Ok(self.import_scene_data(skel, anim, skeleton))
    }

    /// Daten-half des Szenen-Imports: übernimmt kopierte Projekt-Daten.
    /// Die Capability trennt Projekt- und Dokument-Sperre bewusst —
    /// hier liegt der Kern ohne jede Sperre.
    pub fn import_scene_data(
        &mut self,
        skeleton: Skeleton,
        animation: Animation,
        bind: SkeletonId,
    ) -> usize {
        let id = AnimationId(self.naechste);
        self.naechste += 1;
        self.clips.insert(id, animation);
        self.skeleton = skeleton;
        self.active = Some(id);
        self.selected = Some(0);
        self.time = 0.0;
        self.playing = false;
        self.skin_bind = Some(bind);
        id.0 as usize
    }

    /// Projekt-Seite der Timeline (für `anim.scene` und das Panel):
    /// Skelette, Animationen und welche Mesh-Haut auf welchem Skelett
    /// sitzt. Reine Funktion des Projekts — Tore brauchen keine Registry.
    pub fn scene_overview(project: &Project) -> Value {
        let lib = &project.library;
        json!({
            "skelette": lib.skeletons.iter().map(|(id, s)| json!({
                "id": id.0,
                "name": s.name,
                "gelenke": s.joints.len(),
            })).collect::<Vec<_>>(),
            "animationen": lib.animations.iter().map(|(id, a)| json!({
                "id": id.0,
                "name": a.name,
                "dauer": a.duration(),
                "kanäle": a.channels.len(),
            })).collect::<Vec<_>>(),
            "häute": lib.meshes.iter()
                .filter_map(|(id, m)| m.skin.as_ref().map(|s| json!({
                    "mesh": id.0,
                    "name": m.name,
                    "skelett": s.skeleton.0,
                })))
                .collect::<Vec<_>>(),
        })
    }

    /// Eindeutiges Skelett für den Szenen-Import ohne ausdrückliche Wahl:
    /// ein Skelett im Projekt genügt; sonst entscheidet die erste Mesh-
    /// Haut, wenn alle Häute dasselbe Skelett zeigen. Mehrdeutig ist ein
    /// Fehler, keine Überraschung.
    pub fn scene_skeleton(project: &Project) -> Result<SkeletonId, String> {
        let lib = &project.library;
        if lib.skeletons.len() == 1 {
            return Ok(*lib.skeletons.keys().next().expect("eben geprüft"));
        }
        let erste = lib
            .meshes
            .values()
            .filter_map(|m| m.skin.as_ref().map(|s| s.skeleton))
            .collect::<Vec<_>>();
        match erste.first() {
            Some(id) if erste.iter().all(|s| s == id) => Ok(*id),
            Some(_) | None => Err("Skelett mehrdeutig — 'skelett' ausdrücklich setzen".to_string()),
        }
    }

    /// Kanal-Auswahl; `None`-Index leert sie.
    pub fn select(&mut self, clip: Option<AnimationId>, channel: Option<usize>) -> bool {
        if let Some(id) = clip {
            if !self.clips.contains_key(&id) {
                return false;
            }
            self.active = Some(id);
            self.time = self.biegen(self.time);
        }
        let gültig =
            channel.filter(|i| self.clip().map(|c| *i < c.channels.len()).unwrap_or(false));
        self.selected = gültig;
        true
    }

    /// Taste setzen (Kern: `Channel::set_key`) — ersetzt bei gleicher
    /// Zeit, sonst einfügen; Reihenfolge bleibt sortiert.
    pub fn key_set(&mut self, channel: usize, t: f32, value: &Value) -> Result<usize, String> {
        let t = self.biegen(t);
        let n_kompo = {
            let clip = self.clip().ok_or("kein Clip aktiv")?;
            let ch = clip.channels.get(channel).ok_or("kein solcher kanal")?;
            komponenten_zahl(ch.path)
        };
        let raw = value.as_array().ok_or("'wert' muss ein Array sein")?;
        if raw.len() != n_kompo {
            return Err(format!(
                "'wert' braucht {n_kompo} Komponenten, {} gegeben",
                raw.len()
            ));
        }
        let mut nums = [0.0f32; 4];
        for (slot, v) in nums.iter_mut().zip(raw) {
            *slot = v.as_f64().ok_or("wert nicht numerisch")? as f32;
        }
        let kv = if n_kompo == 4 {
            KeyValue::Quat([nums[0], nums[1], nums[2], nums[3]])
        } else {
            KeyValue::Vec3([nums[0], nums[1], nums[2]])
        };
        let clip = self.clip_mut().ok_or("kein Clip aktiv")?;
        let ch = &mut clip.channels[channel];
        ch.set_key(t, kv);
        Ok(ch.keys.len())
    }

    /// Taste löschen (exakte Treffer-Toleranz wie `set_key`).
    pub fn key_remove(&mut self, channel: usize, t: f32) -> Result<usize, String> {
        let zeit = self.biegen(t);
        let clip = self.clip_mut().ok_or("kein Clip aktiv")?;
        let ch = clip.channels.get_mut(channel).ok_or("kein solcher kanal")?;
        let vor = ch.keys.len();
        ch.keys.retain(|k| (k.time - zeit).abs() >= 1e-5);
        let weg = vor - ch.keys.len();
        if weg == 0 {
            return Err("keine taste bei dieser zeit".to_string());
        }
        Ok(weg)
    }

    /// Taste auf eine neue Zeit schieben — der Wert bleibt, die Taste
    /// wandert (der Zug im Timeline-Panel ruft genau das). Trifft `von`
    /// keine Taste oder steht bei `nach` schon eine, scheitert die Tür
    /// ehrlich, statt still zu überschreiben.
    pub fn key_move(&mut self, channel: usize, von: f32, nach: f32) -> Result<f32, String> {
        let alt = self.biegen(von);
        let ziel = self.biegen(nach);
        let clip = self.clip_mut().ok_or("kein Clip aktiv")?;
        let ch = clip.channels.get_mut(channel).ok_or("kein solcher kanal")?;
        let Some(idx) = ch.keys.iter().position(|k| (k.time - alt).abs() < 1e-5) else {
            return Err("keine taste bei dieser zeit".to_string());
        };
        if (ziel - alt).abs() >= 1e-5 && ch.keys.iter().any(|k| (k.time - ziel).abs() < 1e-5) {
            return Err("bei der zielzeit steht schon eine taste".to_string());
        }
        let wert = ch.keys[idx].value;
        ch.keys.remove(idx);
        ch.set_key(ziel, wert);
        Ok(ziel)
    }

    /// Taste im aktuellen Zeitpunkt einfangen: der Kern probt den
    /// Kanal bei `time`, `set_key` schreibt exakt diesen Wert.
    pub fn key_capture(&mut self, channel: usize) -> Result<usize, String> {
        let t = self.biegen(self.time);
        let clip = self.clip_mut().ok_or("kein Clip aktiv")?;
        let ch = clip.channels.get_mut(channel).ok_or("kein solcher kanal")?;
        let kv = ch.sample(t).ok_or("kanal ohne tasten — erst wert setzen")?;
        ch.set_key(t, kv);
        Ok(ch.keys.len())
    }

    /// Kurve des gewählten (oder gegebenen) Kanals gleichmäßig
    /// abtasten — das Panel zeichnet, was der Kern probt, nie selbst
    /// interpoliert.
    pub fn curve(&self, channel: Option<usize>, samples: u32) -> Result<Value, String> {
        let idx = channel.or(self.selected).ok_or("kein kanal gewaehlt")?;
        let clip = self.clip().ok_or("kein Clip aktiv")?;
        let ch = clip.channels.get(idx).ok_or("kein solcher kanal")?;
        let d = clip.duration();
        let n = samples.clamp(8, 256).max(2) as usize;
        let mut kurve = Vec::with_capacity(n);
        for i in 0..n {
            let t = if d > 0.0 {
                d * i as f32 / (n - 1) as f32
            } else {
                0.0
            };
            let mut zeile = vec![json!(t)];
            match ch.sample(t) {
                Some(KeyValue::Vec3(v)) => zeile.extend(v.iter().map(|x| json!(*x))),
                Some(KeyValue::Quat(v)) => zeile.extend(v.iter().map(|x| json!(*x))),
                None => zeile.extend((0..komponenten_zahl(ch.path)).map(|_| json!(0.0))),
            }
            kurve.push(Value::Array(zeile));
        }
        Ok(json!({
            "pfad": pfad_name(ch.path),
            "komponenten": komponenten_zahl(ch.path),
            "dauer": d,
            "schluessel": ch.keys.iter().map(|k| json!(k.time)).collect::<Vec<_>>(),
            "kurve": kurve,
        }))
    }

    pub fn clip_anhängen(&mut self, name: String) -> AnimationId {
        let id = AnimationId(self.naechste);
        self.naechste += 1;
        self.clips.insert(id, Animation::new(name));
        self.active = Some(id);
        self.selected = None;
        id
    }

    /// Kompletter Stand für das Panel und die Capability `anim.get`.
    pub fn zustand(&self) -> Value {
        let pose = self.pose();
        let global = pose.globals(&self.skeleton);
        json!({
            "skelett": {
                "name": self.skeleton.name,
                "gelenke": self.skeleton.joints.iter().map(|j| json!(j.name)).collect::<Vec<_>>(),
            },
            "clips": self.clips.iter().map(|(id, c)| json!({
                "id": id.0,
                "name": c.name,
                "dauer": c.duration(),
                "looping": c.looping,
                "kanale": c.channels.iter().map(|ch| json!({
                    "ziel": match &ch.target {
                        Target::Joint(n) => n.clone(),
                        Target::Node(n) => format!("node {}", n.0),
                    },
                    "pfad": pfad_name(ch.path),
                    "schluessel": ch.keys.len(),
                    "zeiten": ch.keys.iter().map(|k| json!(k.time)).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
            "active": self.active.map(|a| a.0),
            "selected": self.selected,
            "time": self.time,
            "playing": self.playing,
            "skin_bind": self.skin_bind.map(|s| s.0),
            "dauer": self.dauer(),
            "pose": global.iter().map(|g| json!({
                "t": g.translation, "r": g.rotation, "s": g.scale,
            })).collect::<Vec<_>>(),
            "bones": self.bones().iter().map(|m| json!(m.to_cols_array_2d())).collect::<Vec<_>>(),
        })
    }
}

pub type SharedAnimDoc = Arc<Mutex<AnimDoc>>;

fn lock(doc: &SharedAnimDoc) -> Result<MutexGuard<'_, AnimDoc>, String> {
    doc.lock().map_err(|_| "Anim-Sperre vergiftet".to_string())
}

fn args_id(args: &Value) -> Option<AnimationId> {
    args.get("clip")
        .and_then(|v| v.as_u64())
        .map(|v| AnimationId(v as u32))
}

/// Id unter ausdrücklich genanntem Schlüssel (Szenen-Werkzeuge nutzen
/// `"animation"`, nicht den Clip-Schlüssel des Dokument-Kerns).
fn args_id_key(args: &Value, key: &str) -> Option<AnimationId> {
    args.get(key)
        .and_then(|v| v.as_u64())
        .map(|v| AnimationId(v as u32))
}

fn args_f32(args: &Value, key: &str) -> Option<f32> {
    args.get(key).and_then(|v| v.as_f64()).map(|v| v as f32)
}

/// Die selbstauskunftende Naht für dieses Plugin (ADR-0007): Id,
/// Eigen-Präfix `anim.`, Mindest-API.
pub fn anim_descriptor() -> PluginDescriptor {
    PluginDescriptor {
        id: "re-anim".into(),
        major: 1,
        min_api: PLUGIN_API_VERSION,
        tool_prefix: "anim.".into(),
        summary: "Animations-Timeline und Kurven-Editor mit Szenen-Häutung".into(),
    }
}

/// Stufe-1-Plugin (In-Tree, ADR-0007): wirft die `anim.*`-Werkzeuge
/// und das Timeline-Panel über die Naht auf die Docks des Gastgebers.
pub struct AnimPlugin {
    desc: PluginDescriptor,
    doc: SharedAnimDoc,
    workspace: Arc<Workspace>,
    project: SharedProjectDoc,
}

impl AnimPlugin {
    pub fn new(doc: SharedAnimDoc, workspace: Arc<Workspace>, project: SharedProjectDoc) -> Self {
        Self {
            desc: anim_descriptor(),
            doc,
            workspace,
            project,
        }
    }
}

impl EnginePlugin for AnimPlugin {
    fn descriptor(&self) -> &PluginDescriptor {
        &self.desc
    }

    fn register(&self, host: &mut PluginHost<'_>) -> Result<(), PluginError> {
        let PluginHost {
            capabilities,
            panels,
        } = host;
        let mut seam = Seam::new(*capabilities, self.desc.clone());
        register_anim_tools(
            &mut seam,
            self.doc.clone(),
            self.workspace.clone(),
            self.project.clone(),
        );
        panels.add_panel(
            &self.desc,
            PanelSpec {
                id: "timeline".into(),
                title: "Timeline".into(),
                capabilities: vec!["anim.get".into(), "anim.demo".into()],
                default_visible: true,
            },
        )
    }
}

/// Hängt die Animations-Werkzeuge an die Naht — Panel, Agentin und
/// MCP teilen exakt diesen Weg. Das Projekt-Dokument liefert die
/// Schiene für die Szenen-Werkzeuge (`anim.scene*`); die Häut-Bindung
/// selbst bleibt reines Animations-Dokument.
pub fn register_anim_tools(
    seam: &mut Seam,
    doc: SharedAnimDoc,
    workspace: Arc<Workspace>,
    project: SharedProjectDoc,
) {
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::simple("anim.get", "Skelett, Clips, Zeit, Pose und Bone-Matrizen"),
            move |_| Ok(lock(&d)?.zustand()),
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::simple("anim.demo", "Vorführ-Puppe laden (überschreibt den Stand)"),
            move |_| {
                let (g, c) = lock(&d)?.demo();
                Ok(json!({ "gelenke": g, "clips": c }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.clip.add",
                "Leeren Clip anhängen und aktivieren",
                json!({ "typ": "object", "felder": { "name": { "typ": "string" } } }),
            ),
            move |args| {
                let name = args
                    .get("name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("clip")
                    .to_string();
                let id = lock(&d)?.clip_anhängen(name);
                Ok(json!({ "id": id.0 }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.select",
                "Clip und/oder Kanal wählen (ohne Feld: Auswahl leeren)",
                json!({ "typ": "object", "felder": {
                    "clip": { "typ": "integer" }, "channel": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let ok = lock(&d)?.select(
                    args_id(&args),
                    args.get("channel")
                        .and_then(|v| v.as_u64())
                        .map(|v| v as usize),
                );
                if !ok {
                    return Err("kein solcher clip".to_string());
                }
                let s = lock(&d)?.zustand();
                Ok(json!({ "active": s["active"], "selected": s["selected"] }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.play",
                "Aktiven Clip abspielen (optional umschalten), Clip-Wechsel springt auf 0",
                json!({ "typ": "object", "felder": {
                    "clip": { "typ": "integer" }, "toggle": { "typ": "boolean" }
                } }),
            ),
            move |args| {
                let mut doc = lock(&d)?;
                let neu = args_id(&args);
                if let Some(id) = neu {
                    if !doc.clips.contains_key(&id) {
                        return Err("kein solcher clip".to_string());
                    }
                    if doc.active != Some(id) {
                        doc.active = Some(id);
                        doc.time = 0.0;
                        doc.selected = Some(0);
                    }
                }
                if doc.clip().is_none() {
                    return Err("kein Clip zum Abspielen".to_string());
                }
                doc.playing = if args.get("toggle").and_then(|v| v.as_bool()) == Some(true) {
                    !doc.playing
                } else {
                    true
                };
                Ok(json!({ "playing": doc.playing, "time": doc.time }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::simple("anim.pause", "Wiedergabe anhalten (Zeit bleibt)"),
            move |_| {
                let mut doc = lock(&d)?;
                doc.playing = false;
                Ok(json!({ "time": doc.time }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.seek",
                "Scrubben: Pose frisch aus dem reinen Auswerter",
                json!({ "typ": "object", "felder": { "t": { "typ": "number" } } }),
            ),
            move |args| {
                let t = args_f32(&args, "t").ok_or("'t' fehlt")?;
                let mut doc = lock(&d)?;
                let zeit = doc.seek(t);
                let gelenke = doc
                    .pose()
                    .globals(&doc.skeleton)
                    .iter()
                    .map(|g| json!(g.translation))
                    .collect::<Vec<_>>();
                Ok(json!({ "time": zeit, "gelenke": gelenke }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.step",
                "Zeit einen Takt weiterschalten (Loop wrappt wie der Kern)",
                json!({ "typ": "object", "felder": { "dt": { "typ": "number" } } }),
            ),
            move |args| {
                let dt = args_f32(&args, "dt").unwrap_or(1.0 / 60.0);
                let mut doc = lock(&d)?;
                let zeit = doc.step(dt);
                Ok(json!({ "time": zeit }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.tick",
                "Wiedergabe-Takt des Editor-Rahmens (schiebt nur beim Spiel)",
                json!({ "typ": "object", "felder": { "dt": { "typ": "number" } } }),
            ),
            move |args| {
                let dt = args_f32(&args, "dt").unwrap_or(1.0 / 60.0);
                let mut doc = lock(&d)?;
                let zeit = doc.tick(dt);
                Ok(json!({ "time": zeit, "playing": doc.playing }))
            },
        );
    }
    {
        let p = Arc::clone(&project);
        seam.register(
            ToolSpec::simple("anim.scene", "Projekt-Seite: Skelette, Animationen, Häute"),
            move |_| {
                // Nur die Projekt-Sperre, kurz und ohne Dokument-Nest.
                let stand = p.lock().map_err(|_| "Projekt-Sperre vergiftet")?;
                let Some(proj) = stand.project.as_ref() else {
                    return Ok(json!({ "skelette": [], "animationen": [], "häute": [] }));
                };
                Ok(AnimDoc::scene_overview(proj))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        let p = Arc::clone(&project);
        seam.register(
            ToolSpec::new(
                "anim.scene.import",
                "Projekt-Animation ins Dokument übernehmen und Haut binden",
                json!({
                    "typ": "object",
                    "felder": {
                        "animation": { "typ": "integer" },
                        "skelett": { "typ": "integer" }
                    }
                }),
            ),
            move |args| {
                let aid = args_id_key(&args, "animation").ok_or("'animation' fehlt")?;
                let wunsch = args
                    .get("skelett")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32);
                // Projekt zuerst lesen und sperren, dann fallen lassen —
                // beide Sperren nie gleichzeitig (Deadlock-Falle).
                let (skel, anim, bind) = {
                    let stand = p.lock().map_err(|_| "Projekt-Sperre vergiftet")?;
                    let proj = stand.project.as_ref().ok_or("kein Projekt geladen")?;
                    let bind = match wunsch {
                        Some(id) => SkeletonId(id),
                        None => AnimDoc::scene_skeleton(proj)?,
                    };
                    let skel = proj
                        .library
                        .skeletons
                        .get(&bind)
                        .ok_or_else(|| format!("kein Skelett mit Id {}", bind.0))?
                        .clone();
                    let anim = proj
                        .library
                        .animations
                        .get(&aid)
                        .ok_or_else(|| format!("keine Animation mit Id {}", aid.0))?
                        .clone();
                    (skel, anim, bind)
                };
                let gelenke = skel.joints.len();
                let dauer = anim.duration();
                let clip = {
                    let mut doc = lock(&d)?;
                    doc.import_scene_data(skel, anim, bind)
                };
                Ok(json!({ "clip": clip, "skelett": bind.0, "gelenke": gelenke, "dauer": dauer }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::simple("anim.scene.clear", "Häut-Bindung lösen (Dokument bleibt)"),
            move |_| {
                let mut doc = lock(&d)?;
                doc.skin_bind = None;
                Ok(json!({ "skin_bind": Value::Null }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.key.set",
                "Taste im aktiven Clip setzen: 'channel', 't', 'wert' (3 oder 4 Komponenten)",
                json!({ "typ": "object", "felder": {
                    "channel": { "typ": "integer" }, "t": { "typ": "number" }
                } }),
            ),
            move |args| {
                let channel = args
                    .get("channel")
                    .and_then(|v| v.as_u64())
                    .ok_or("'channel' fehlt")? as usize;
                let t = args_f32(&args, "t").ok_or("'t' fehlt")?;
                let wert = args.get("wert").cloned().unwrap_or(Value::Null);
                let n = lock(&d)?.key_set(channel, t, &wert)?;
                Ok(json!({ "ok": true, "schluessel": n }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.key.capture",
                "Kernwert des Kanals JETZT als Taste schreiben (Panel-Knopf + Key)",
                json!({ "typ": "object", "felder": { "channel": { "typ": "integer" } } }),
            ),
            move |args| {
                let channel = args
                    .get("channel")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize);
                let mut doc = lock(&d)?;
                let idx = channel.or(doc.selected).ok_or("kein kanal gewaehlt")?;
                let n = doc.key_capture(idx)?;
                Ok(json!({ "ok": true, "schluessel": n }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.key.remove",
                "Taste im aktiven Clip löschen (Zeit muss treffen)",
                json!({ "typ": "object", "felder": {
                    "channel": { "typ": "integer" }, "t": { "typ": "number" }
                } }),
            ),
            move |args| {
                let channel = args
                    .get("channel")
                    .and_then(|v| v.as_u64())
                    .ok_or("'channel' fehlt")? as usize;
                let t = args_f32(&args, "t").ok_or("'t' fehlt")?;
                let weg = lock(&d)?.key_remove(channel, t)?;
                Ok(json!({ "geloescht": weg }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.key.move",
                "Taste in der Zeit schieben: 'channel', 'von', 'nach' (Wert bleibt)",
                json!({ "typ": "object", "felder": {
                    "channel": { "typ": "integer" }, "von": { "typ": "number" }, "nach": { "typ": "number" }
                } }),
            ),
            move |args| {
                let channel = args
                    .get("channel")
                    .and_then(|v| v.as_u64())
                    .ok_or("'channel' fehlt")? as usize;
                let von = args_f32(&args, "von").ok_or("'von' fehlt")?;
                let nach = args_f32(&args, "nach").ok_or("'nach' fehlt")?;
                let ziel = lock(&d)?.key_move(channel, von, nach)?;
                Ok(json!({ "ok": true, "t": ziel }))
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        seam.register(
            ToolSpec::new(
                "anim.curve",
                "Kanal gleichmäßig abtasten (Kurven-Lane malt den Kern)",
                json!({ "typ": "object", "felder": {
                    "channel": { "typ": "integer" }, "samples": { "typ": "integer" }
                } }),
            ),
            move |args| {
                let channel = args
                    .get("channel")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as usize);
                let samples = args
                    .get("samples")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(KURVE_SAMPLES as u64) as u32;
                lock(&d)?.curve(channel, samples)
            },
        );
    }
    {
        let d = Arc::clone(&doc);
        let ws = Arc::clone(&workspace);
        seam.register(
            ToolSpec::new(
                "anim.save",
                "Skelett und Clips als JSON-Dokument in den Workspace schreiben",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = ws.resolve(raw)?;
                let doc = lock(&d)?;
                let text = serde_json::to_string_pretty(&json!({
                    "skelett": doc.skeleton,
                    "clips": doc.clips,
                }))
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
                "anim.load",
                "Animations-Dokument laden (ersetzt den Stand nur bei gültiger Datei)",
                json!({ "typ": "object", "felder": { "path": { "typ": "string" } } }),
            ),
            move |args| {
                let raw = args
                    .get("path")
                    .and_then(|v| v.as_str())
                    .ok_or("'path' fehlt")?;
                let pfad = workspace.resolve(raw)?;
                let text = std::fs::read_to_string(&pfad).map_err(|e| format!("lesen: {e}"))?;
                let wert: Value =
                    serde_json::from_str(&text).map_err(|e| format!("parsen: {e}"))?;
                let skeleton: Skeleton =
                    serde_json::from_value(wert.get("skelett").cloned().ok_or("kein 'skelett'")?)
                        .map_err(|e| format!("skelett: {e}"))?;
                let clips: BTreeMap<AnimationId, Animation> =
                    serde_json::from_value(wert.get("clips").cloned().ok_or("kein 'clips'")?)
                        .map_err(|e| format!("clips: {e}"))?;
                let naechste = clips.keys().map(|k| k.0 + 1).max().unwrap_or(0);
                let mut doc = lock(&d)?;
                doc.skeleton = skeleton;
                doc.clips = clips;
                doc.naechste = naechste;
                doc.active = doc.clips.keys().next().copied();
                doc.selected = Some(0);
                doc.time = 0.0;
                doc.playing = false;
                Ok(json!({ "ok": true, "clips": doc.clips.len() }))
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::ProjectDoc;
    use re_agent::CapabilityRegistry;

    fn registry() -> (
        CapabilityRegistry,
        SharedAnimDoc,
        Arc<Workspace>,
        SharedProjectDoc,
    ) {
        let mut reg = CapabilityRegistry::new();
        let doc: SharedAnimDoc = Arc::new(Mutex::new(AnimDoc::new()));
        let ws = Arc::new(Workspace::new(std::env::temp_dir()));
        let project: SharedProjectDoc = Arc::new(Mutex::new(ProjectDoc::new_empty()));
        {
            use re_plugin::DirectDock;
            let mut dock = DirectDock(&mut reg);
            let mut seam = Seam::new(&mut dock, anim_descriptor());
            register_anim_tools(&mut seam, Arc::clone(&doc), ws.clone(), project.clone());
        }
        (reg, doc, ws, project)
    }

    #[test]
    fn anim_werkzeuge_sind_adressierbar() {
        let (reg, _, _, _) = registry();
        for name in [
            "anim.get",
            "anim.demo",
            "anim.clip.add",
            "anim.select",
            "anim.play",
            "anim.pause",
            "anim.seek",
            "anim.step",
            "anim.tick",
            "anim.scene",
            "anim.scene.import",
            "anim.scene.clear",
            "anim.key.set",
            "anim.key.capture",
            "anim.key.remove",
            "anim.key.move",
            "anim.curve",
            "anim.save",
            "anim.load",
        ] {
            assert!(reg.has(name), "fehlt: {name}");
        }
    }

    /// Paritäts-Tor (Paritäts-Doktrin): Scrubben über die Registry ist
    /// Zug um Zug dieselbe Auswertung wie der direkte Kernaufruf —
    /// und eine reine Funktion der Zeit, nicht der Scrub-Geschichte.
    #[test]
    fn scrubben_spiegelt_den_reinen_kern() {
        let (reg, doc, _, _) = registry();
        reg.call("anim.demo", json!({})).unwrap();
        for t in [0.0f32, 0.13, 0.5, 0.777, 1.0] {
            let ueber_registry = reg.call("anim.seek", json!({ "t": t })).unwrap();
            // Zweite Implementation ist verboten: direkt der Kern.
            let direkt = {
                let d = doc.lock().unwrap();
                let clip = d.clips.get(&AnimationId(0)).unwrap();
                let mut pose = Pose::bind(&d.skeleton);
                pose.apply_clip(&d.skeleton, clip, t);
                pose.globals(&d.skeleton)
                    .iter()
                    .map(|g| json!(g.translation))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                ueber_registry["gelenke"],
                Value::Array(direkt),
                "Scrub bei t={t} weicht vom Kern ab"
            );
            // Und zurück-gescrubbt malt dasselbe Bild (Reinheit).
            let erneut = reg.call("anim.seek", json!({ "t": t })).unwrap();
            assert_eq!(erneut["gelenke"], ueber_registry["gelenke"]);
        }
    }

    #[test]
    fn schritt_zaehlt_deterministisch_und_wrappt() {
        let (reg, _, _, _) = registry();
        reg.call("anim.demo", json!({})).unwrap();
        let kette = || {
            reg.call("anim.seek", json!({ "t": 0.0 })).unwrap();
            let mut zeit = 0.0f32;
            for _ in 0..90 {
                zeit = reg.call("anim.step", json!({ "dt": 1.0 / 60.0 })).unwrap()["time"]
                    .as_f64()
                    .unwrap() as f32;
            }
            zeit
        };
        let zweimal = (kette(), kette());
        assert_eq!(
            zweimal.0.to_bits(),
            zweimal.1.to_bits(),
            "Schritt-Kette läuft auseinander"
        );
        // Zwei volle Loops + halber Loop: 2.5 s bei Dauer 1.0 → 0.5.
        reg.call("anim.seek", json!({ "t": 0.0 })).unwrap();
        for _ in 0..150 {
            reg.call("anim.step", json!({ "dt": 1.0 / 60.0 })).unwrap();
        }
        let zeit = reg.call("anim.seek", json!({ "t": 2.5 })).unwrap()["time"]
            .as_f64()
            .unwrap();
        assert!((zeit - 0.5).abs() < 1e-5, "Loop wickelt falsch: {zeit}");
    }

    #[test]
    fn taste_setzen_und_entfernen_ändert_die_kurve() {
        let (reg, _, _, _) = registry();
        reg.call("anim.demo", json!({})).unwrap();
        reg.call("anim.select", json!({ "clip": 1, "channel": 0 }))
            .unwrap();
        let vorher = reg.call("anim.curve", json!({ "samples": 16 })).unwrap();
        assert_eq!(vorher["schluessel"].as_array().unwrap().len(), 3);
        // Neue Taste bei t = 0.25 mit Höhe 0.9: Kurve muss sie zeigen.
        reg.call(
            "anim.key.set",
            json!({ "channel": 0, "t": 0.25, "wert": [0.0, 0.9, 0.0] }),
        )
        .unwrap();
        let nachher = reg.call("anim.curve", json!({ "samples": 16 })).unwrap();
        assert_eq!(nachher["schluessel"].as_array().unwrap().len(), 4);
        let idx = |kurve: &Value, t: f32| {
            kurve["kurve"]
                .as_array()
                .unwrap()
                .iter()
                .position(|z| (z[0].as_f64().unwrap() as f32 - t).abs() < 1e-3)
                .unwrap()
        };
        let probe = 5.0 / 15.0; // sechster Abtastpunkt bei 16 Samples, 0..1
        let hoch = nachher["kurve"][idx(&nachher, probe)][2].as_f64().unwrap();
        let flach = vorher["kurve"][idx(&vorher, probe)][2].as_f64().unwrap();
        assert!(hoch > flach, "neue Taste hebt die Kurve nicht");
        // Zurück: Taste entfernen, Kurve steht wieder wie vorher.
        reg.call("anim.key.remove", json!({ "channel": 0, "t": 0.25 }))
            .unwrap();
        let wieder = reg.call("anim.curve", json!({ "samples": 16 })).unwrap();
        assert_eq!(wieder, vorher, "Taste löschen stellte die Kurve nicht her");
        assert!(reg
            .call("anim.key.remove", json!({ "channel": 0, "t": 0.25 }))
            .is_err());
    }

    /// Der Tastzug des Timeline-Panels: `anim.key.move` schiebt eine
    /// Taste in der Zeit, ihr Wert wandert mit, und zwei Fälle wehrt
    /// die Tür ehrlich ab (keine Taste gefunden, Zielzeit besetzt).
    #[test]
    fn taste_wandert_und_wehrt_sich_ehrlich() {
        let (reg, _, _, _) = registry();
        reg.call("anim.demo", json!({})).unwrap();
        reg.call("anim.select", json!({ "clip": 1, "channel": 0 }))
            .unwrap();
        // Zwei Tasten mit kenntlichlem Wert: eine zum Ziehen, eine als Hinderer.
        reg.call(
            "anim.key.set",
            json!({ "channel": 0, "t": 0.25, "wert": [0.0, 0.9, 0.0] }),
        )
        .unwrap();
        reg.call(
            "anim.key.set",
            json!({ "channel": 0, "t": 0.6, "wert": [0.0, 0.2, 0.0] }),
        )
        .unwrap();
        // Zielzeit schon besetzt: ehrliche Absage, die Kurve bleibt, wie sie ist.
        let vorher = reg
            .call("anim.curve", json!({ "channel": 0, "samples": 21 }))
            .unwrap();
        assert!(reg
            .call(
                "anim.key.move",
                json!({ "channel": 0, "von": 0.25, "nach": 0.6 })
            )
            .is_err());
        assert_eq!(
            reg.call("anim.curve", json!({ "channel": 0, "samples": 21 }))
                .unwrap(),
            vorher,
            "eine Absage darf nichts ändern"
        );
        // Der Zug von 0.25 nach 0.3: Wert wandert mit, alte Zeit wird frei.
        reg.call(
            "anim.key.move",
            json!({ "channel": 0, "von": 0.25, "nach": 0.3 }),
        )
        .unwrap();
        let kurve = reg
            .call("anim.curve", json!({ "channel": 0, "samples": 21 }))
            .unwrap();
        let bei = |t: f32| {
            kurve["kurve"]
                .as_array()
                .unwrap()
                .iter()
                .find(|z| (z[0].as_f64().unwrap() as f32 - t).abs() < 1e-3)
        };
        let höhe = bei(0.3).expect("Abtastpunkt bei 0.3")[2].as_f64().unwrap();
        assert!(
            (höhe - 0.9).abs() < 1e-4,
            "der Wert muss mitwandern: {kurve}"
        );
        // Bei der alten Zeit steht keine Taste mehr: der nächste Zug sagt ehrlich ab.
        assert!(reg
            .call(
                "anim.key.move",
                json!({ "channel": 0, "von": 0.25, "nach": 0.45 })
            )
            .is_err());
    }

    #[test]
    fn rotations_kanal_verlangt_vier_komponenten() {
        let (reg, _, _, _) = registry();
        reg.call("anim.demo", json!({})).unwrap();
        // Clip 0 = Rotation: drei Komponenten müssen ablehnen.
        let err = reg.call(
            "anim.key.set",
            json!({ "channel": 0, "t": 0.25, "wert": [0.0, 0.1, 0.0] }),
        );
        assert!(err.is_err(), "Quaternion mit 3 Komponenten muss ablehnen");
        let ok = reg.call(
            "anim.key.set",
            json!({ "channel": 0, "t": 0.25, "wert": [0.0, 0.0, 0.38, 0.92] }),
        );
        assert!(ok.is_ok(), "vier Komponenten müssen durchgehen");
    }

    #[test]
    fn dokument_rundreise_ist_verlustfrei() {
        let (reg, _, ws, _) = registry();
        reg.call("anim.demo", json!({})).unwrap();
        reg.call(
            "anim.key.set",
            json!({ "clip": 0, "channel": 0, "t": 0.25, "wert": [0.0, 0.0, 0.3, 0.95] }),
        )
        .ok();
        // Channel-Auswahl auf Clip 1, damit die gemerkte Taste dort sitzt.
        reg.call("anim.select", json!({ "clip": 1, "channel": 0 }))
            .unwrap();
        reg.call(
            "anim.key.set",
            json!({ "channel": 0, "t": 0.75, "wert": [0.1, 0.3, 0.0] }),
        )
        .unwrap();
        let name = format!("re_anim_dok_{}.json", std::process::id());
        reg.call("anim.save", json!({ "path": &name })).unwrap();
        // Frische Registry lädt dasselbe Dokument: Stand muss
        // strukturell gleich sein (Pose bei 0 inklusive).
        let (reg2, _, ws2) = {
            let mut reg2 = CapabilityRegistry::new();
            let doc2: SharedAnimDoc = Arc::new(Mutex::new(AnimDoc::new()));
            let ws2 = Arc::new(Workspace::new(std::env::temp_dir()));
            let p2: SharedProjectDoc = Arc::new(Mutex::new(ProjectDoc::new_empty()));
            // Die Häut-Bindung verweist auf Projekt-Skelette, nicht aufs
            // Dokument — sie bleibt bewusst außerhalb der Rundreise.
            {
                use re_plugin::DirectDock;
                let mut dock = DirectDock(&mut reg2);
                let mut seam = Seam::new(&mut dock, anim_descriptor());
                register_anim_tools(&mut seam, Arc::clone(&doc2), ws2.clone(), p2);
            }
            (reg2, doc2, ws2)
        };
        reg2.call("anim.load", json!({ "path": &name })).unwrap();
        let vorher = reg.call("anim.seek", json!({ "t": 0.0 })).unwrap();
        let wieder = reg2.call("anim.seek", json!({ "t": 0.0 })).unwrap();
        assert_eq!(vorher, wieder, "Rundreise verliert Pose-Details");
        assert_eq!(
            reg.call("anim.get", json!({})).unwrap()["clips"],
            reg2.call("anim.get", json!({})).unwrap()["clips"]
        );
        let _ = std::fs::remove_file(ws.resolve(&name).unwrap());
        let _ = std::fs::remove_file(ws2.resolve(&name).unwrap());
    }

    /// Bone-Auslieferung: der Weg, den später der Viewport geht, ist
    /// exakt der PoseSystem-Weg (Parität, kein Zweit-Evaluator).
    #[test]
    fn bones_sind_der_pose_system_weg() {
        let (reg, doc, _, _) = registry();
        reg.call("anim.demo", json!({})).unwrap();
        reg.call("anim.seek", json!({ "t": 0.5 })).unwrap();
        let geliefert = reg.call("anim.get", json!({})).unwrap()["bones"].clone();
        let direkt = {
            let d = doc.lock().unwrap();
            d.bones()
        };
        assert_eq!(direkt.len(), 3);
        let json_direkt = json!(direkt
            .iter()
            .map(|m| m.to_cols_array_2d())
            .collect::<Vec<_>>());
        assert_eq!(geliefert, json_direkt);
    }

    /// M8 Editor-Häutung: Projekt-Animation ins Dokument übernehmen,
    /// über die Registry scrubben — die gelieferten Bone-Matrizen sind
    /// Zug um Zug der direkte Kernweg; `skin_bind` verbindet den
    /// Viewport mit dem Projekt-Skelett, Lösen häutet nicht mehr.
    #[test]
    fn szenen_import_häutet_auf_dem_pose_system_weg() {
        use re_core::id::MeshId;
        use re_core::mesh::{Mesh, Skin};
        let (reg, doc, _, project) = registry();
        let mut p = Project::new("geladen");
        let mut skel = Skeleton::new("figur");
        skel.add_joint("root", None, Transform::default());
        skel.add_joint(
            "arm",
            Some(0),
            Transform {
                translation: [0.4, 0.0, 0.0],
                ..Transform::default()
            },
        );
        p.library.skeletons.insert(SkeletonId(3), skel.clone());
        let mut winken = Animation::new("winken");
        let mut arm = re_core::animation::Channel {
            target: Target::Joint("arm".into()),
            path: ChannelPath::Rotation,
            interpolation: Interpolation::Linear,
            space: Space::Absolute,
            keys: Vec::new(),
        };
        arm.set_key(0.0, KeyValue::Quat([0.0, 0.0, 0.0, 1.0]));
        arm.set_key(
            1.0,
            KeyValue::Quat(glam::Quat::from_rotation_z(0.8).to_array()),
        );
        winken.channels.push(arm);
        p.library.animations.insert(AnimationId(2), winken.clone());
        p.library.meshes.insert(
            MeshId(1),
            Mesh {
                name: "körper".into(),
                skin: Some(Skin {
                    skeleton: SkeletonId(3),
                    joints: Vec::new(),
                    weights: Vec::new(),
                }),
                ..Default::default()
            },
        );
        *project.lock().unwrap() = ProjectDoc {
            project: Some(p.clone()),
            path: None,
            dirty: false,
        };
        let übersicht = reg.call("anim.scene", json!({})).unwrap();
        assert_eq!(übersicht["skelette"].as_array().unwrap().len(), 1);
        assert_eq!(übersicht["häute"][0]["skelett"], json!(3));
        let angelegt = reg
            .call("anim.scene.import", json!({ "animation": 2 }))
            .unwrap();
        assert_eq!(
            angelegt["gelenke"],
            json!(2),
            "Auto-Skelett aus dem Projekt"
        );
        reg.call("anim.seek", json!({ "t": 0.5 })).unwrap();
        let geliefert = reg.call("anim.get", json!({})).unwrap();
        assert_eq!(geliefert["skin_bind"], json!(3));
        // Parität: Registry-Bones == Kernweg (apply_clip direkt bei t=0.5).
        let expected = {
            let mut pose = Pose::bind(&skel);
            let anim = p.library.animations.get(&AnimationId(2)).unwrap();
            pose.apply_clip(&skel, anim, 0.5);
            PoseSystem::bone_matrices(&skel, &pose)
        };
        let gegeben = doc.lock().unwrap().skin_bones().expect("gebundene Haut");
        assert_eq!(gegeben.0, SkeletonId(3));
        assert_eq!(gegeben.1.len(), expected.len());
        for (a, b) in gegeben.1.iter().zip(&expected) {
            assert_eq!(a.to_cols_array_2d(), b.to_cols_array_2d());
        }
        // Lösen: Dokumentinhalt bleibt, der Viewport häutet nicht mehr.
        reg.call("anim.scene.clear", json!({})).unwrap();
        assert!(doc.lock().unwrap().skin_bones().is_none());
        assert_eq!(
            reg.call("anim.get", json!({})).unwrap()["skin_bind"],
            Value::Null
        );
    }

    /// Der Takt schiebt die Zeit nur beim Spiel — im Idle bleibt der
    /// Editor-Rahmen stehen (Idle-Bild darf nicht driften).
    #[test]
    fn tick_zaehlt_nur_beim_spielen() {
        let (reg, _, _, _) = registry();
        reg.call("anim.demo", json!({})).unwrap();
        let still = reg.call("anim.tick", json!({ "dt": 0.1 })).unwrap();
        assert_eq!(still["time"], json!(0.0));
        assert_eq!(still["playing"], json!(false));
        reg.call("anim.play", json!({})).unwrap();
        let gelaufen = reg.call("anim.tick", json!({ "dt": 0.1 })).unwrap();
        assert!(
            (gelaufen["time"].as_f64().unwrap() - 0.1).abs() < 1e-6,
            "Takt schiebt: {gelaufen}"
        );
        reg.call("anim.pause", json!({})).unwrap();
        let stehend = reg.call("anim.tick", json!({ "dt": 0.5 })).unwrap();
        assert_eq!(stehend["time"], gelaufen["time"], "nach Pause kein Drift");
    }
}
