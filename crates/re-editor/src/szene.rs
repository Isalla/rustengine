//! M16 Box 2 — Weltinhalt ins Blatt: additive_assets und Szenen-Knoten.
//!
//! Bislang schrieb nur `import.gltf` Inhalt in ein Projektblatt — und
//! dieser Weg ersetzte das ganze Projekt. Diese Türen gehen den
//! Gegenweg: `asset.lade` legt Meshes, Materialien und eingebettete
//! Texturen aus einer workspace-festen Datei **additiv** in die
//! Bibliothek (Dedup über Datei-Stempel — dasselbe Datei zweimal laden
//! tut nichts), und `scene.spawn` stellt ein Mesh als Knoten ins Blatt:
//! mit Ort, Drehung, Skala, Material und Bewegung (ein Baum, der im Wind
//! schaukelt, ist `bewegung: {typ: "schaukel"}`). `scene.bewege` und
//! `scene.despawn` vollenden den Griff.
//!
//! Maus == Agentin: der Vorlagenbau geht genau durch diese Türen, ein
//! Fensterknopf ruft denselben Weg; die Ziel-Sperrtafel gilt für alle
//! Pfade gleich.
//!
//! Texturen bleiben auf der Platte neben dem Modell — das Blatt merkt
//! sich den Pfad, den der Renderer beim Zeichnen selbst öffnet. Darum
//! wandert eine Vorlagen-Kur als Workspace-Ordner (Blatt + Modelle +
//! Bilder zusammen); von Hand nachgearbeitete Bilder gewinnt: liegt die
//! Textur schon neben dem Modell, legt die Tür nichts daneben.

use re_agent::capability::{CapabilityRegistry, ToolSpec};
use re_core::id::{MaterialId, MeshId, NodeId};
use re_core::material::Material;
use re_core::motion::Motion;
use re_core::project::Project;
use re_core::scene::{Node, NodeKind};
use re_core::transform::Transform;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard};

use crate::project::SharedProjectDoc;
use crate::workspace::Workspace;

/// Schlüssel im Einstellungs-Feld des Blatts: was ist bereits geladen?
const ASSET_SCHLUESSEL: &str = "asset.lade";

fn klemme(doc: &SharedProjectDoc) -> Result<MutexGuard<'_, crate::project::ProjectDoc>, String> {
    doc.lock()
        .map_err(|_| "Projekt-Sperre vergiftet".to_string())
}

/// Fremde Schlüssel ablehnen, bevor das Blatt angefasst wird —
/// dieselbe Regel wie bei project.new und vorlage.bauen.
fn nur_schluesel(args: &Value, erlaubt: &[&str]) -> Result<(), String> {
    if let Some(fremd) = args
        .as_object()
        .and_then(|m| m.keys().find(|k| !erlaubt.contains(&k.as_str())))
    {
        return Err(format!(
            "unbekannter schlüssel '{fremd}' — möglich: {}",
            erlaubt.join(", ")
        ));
    }
    Ok(())
}

fn vec3(v: &Value) -> Result<[f32; 3], String> {
    let a = v
        .as_array()
        .ok_or("Wert muss ein Array aus drei Zahlen sein")?;
    if a.len() != 3 {
        return Err("genau drei Zahlen verlangt".to_string());
    }
    let mut out = [0.0f32; 3];
    for (slot, item) in out.iter_mut().zip(a) {
        *slot = item.as_f64().ok_or("Zahlen verlangt")? as f32;
    }
    Ok(out)
}

fn quat(v: &Value) -> Result<[f32; 4], String> {
    let a = v
        .as_array()
        .ok_or("drehung muss ein Array aus vier Zahlen [x,y,z,w] sein")?;
    if a.len() != 4 {
        return Err("genau vier Zahlen verlangt".to_string());
    }
    let mut out = [0.0f32; 4];
    for (slot, item) in out.iter_mut().zip(a) {
        *slot = item.as_f64().ok_or("Zahlen verlangt")? as f32;
    }
    Ok(out)
}

/// Skala als eine Zahl (einheitlich) oder drei Zahlen.
fn skala(v: &Value) -> Result<[f32; 3], String> {
    if let Some(eins) = v.as_f64() {
        let s = eins as f32;
        if s == 0.0 || !s.is_finite() {
            return Err("skala darf nicht null sein".to_string());
        }
        return Ok([s, s, s]);
    }
    vec3(v)
}

/// Bewegungs-Knoten lesen: `null` löscht, Objekt setzt Schwingung.
fn bewegung_lese(v: &Value) -> Result<Option<Motion>, String> {
    match v {
        Value::Null => Ok(None),
        Value::Object(m) => {
            if let Some(fremd) = m
                .keys()
                .find(|k| !["typ", "amplitude", "tempo"].contains(&k.as_str()))
            {
                return Err(format!(
                    "unbekannter schlüssel '{fremd}' in 'bewegung' — möglich: typ, amplitude, tempo"
                ));
            }
            let typ = m
                .get("typ")
                .and_then(|t| t.as_str())
                .ok_or("'bewegung' erwartet 'typ' (schaukel|welle|schwimm)")?;
            let amp = m.get("amplitude").and_then(|a| a.as_f64()).unwrap_or(0.1) as f32;
            let tempo = m.get("tempo").and_then(|a| a.as_f64()).unwrap_or(1.0) as f32;
            Ok(Some(match typ {
                "schaukel" => Motion::Sway { amp, speed: tempo },
                "welle" => Motion::Waves { amp, speed: tempo },
                "schwimm" => Motion::Bob { amp, speed: tempo },
                other => {
                    return Err(format!(
                        "unbekannte bewegung '{other}' — möglich: schaukel, welle, schwimm"
                    ))
                }
            }))
        }
        _ => Err("'bewegung' muss ein Objekt oder null sein".to_string()),
    }
}

fn bewegung_bericht(m: &Motion) -> Value {
    match m {
        Motion::None => Value::Null,
        Motion::Sway { amp, speed } => json!({"typ": "schaukel", "amplitude": amp, "tempo": speed}),
        Motion::Waves { amp, speed } => json!({"typ": "welle", "amplitude": amp, "tempo": speed}),
        Motion::Bob { amp, speed } => json!({"typ": "schwimm", "amplitude": amp, "tempo": speed}),
    }
}

/// Dateiname einer eingebetteten Textur im Zielordner: Modellname
/// vorangestellt, damit zwei Modelle im selben Ordner sich nicht
/// dasselbe Bild streitig machen (`stamm` → `stamm_image_0.png`).
fn bild_pfad_name(vorname: &str, name: &str) -> String {
    format!("{vorname}_{name}")
}

/// Datei-Stempel: Größe und Änderungszeit — trägt derselbe Pfad diesen
/// Stempel schon im Blatt, ist der Ladevorgang bereits geschehen.
fn datei_stempel(pfad: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(pfad).map_err(|e| format!("{}: {e}", pfad.display()))?;
    if !meta.is_file() {
        return Err(format!("{} ist keine Datei", pfad.display()));
    }
    let zeit = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| format!("{}.{:09}s", d.as_secs(), d.subsec_nanos()))
        .unwrap_or_else(|| "ohne-zeit".to_string());
    Ok(format!("{}-{zeit}", meta.len()))
}

fn mesh_bericht(p: &Project, id: MeshId) -> Value {
    match p.library.meshes.get(&id) {
        Some(m) => json!({
            "id": id.0,
            "name": m.name,
            "ecken": m.positions.len(),
            "dreiecke": match &m.indices {
                Some(i) => i.len() / 3,
                None => m.positions.len() / 3,
            },
        }),
        None => json!({ "id": id.0, "name": "", "unkenntlich": true }),
    }
}

fn material_bericht(p: &Project, id: MaterialId) -> Value {
    match p.library.materials.get(&id) {
        Some(m) => json!({
            "id": id.0,
            "name": m.name,
            "textur": m.albedo_texture_id,
        }),
        None => json!({ "id": id.0, "name": "", "unkenntlich": true }),
    }
}

fn laderegister(p: &Project) -> serde_json::Map<String, Value> {
    p.einstellungen
        .get(ASSET_SCHLUESSEL)
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default()
}

/// Mesh-Nummern (bzw. Material-Nummern) aus einem Registereintrag.
fn registrierte_nummern(eintrag: &Value, feld: &str) -> Vec<u32> {
    eintrag[feld]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_u64().map(|n| n as u32))
                .collect()
        })
        .unwrap_or_default()
}

/// `asset.lade {pfad}` — Meshes + Materialien + eingebettete Texturen
/// additiv in die Bibliothek des offenen Blatts legen.
fn asset_lade(d: &SharedProjectDoc, w: &Workspace, args: &Value) -> Result<Value, String> {
    nur_schluesel(args, &["pfad"])?;
    let raw = args
        .get("pfad")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'pfad' fehlt")?;
    let pfad = w.resolve(raw)?;
    let endung = pfad
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|n| n.rsplit('.').next())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(endung.as_str(), "glb" | "gltf" | "obj") {
        return Err(format!(
            "unbekanntes format '.{endung}' — möglich: glb, gltf, obj"
        ));
    }
    let stempel = datei_stempel(&pfad)?;
    // Registrierschlüssel: workspace-relativ, damit dasselbe Modell auf
    // jeder Maschine unter demselben Blattschlüssel liegt.
    let schluessel = pfad
        .strip_prefix(w.root())
        .ok()
        .and_then(|r| r.to_str())
        .map(|r| r.to_string())
        .unwrap_or_else(|| pfad.display().to_string());

    let mut doc = klemme(d)?;
    let p = doc
        .project
        .as_mut()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;

    // Derselbe Stempel schon geladen? Nichts tun — die Vorlagenkur soll
    // wiederholt baubar sein, ohne das Blatt zu füllen.
    if let Some(eintrag) = laderegister(p).get(&schluessel) {
        if eintrag["stempel"] == json!(stempel) {
            let netze: Vec<Value> = registrierte_nummern(eintrag, "netze")
                .into_iter()
                .map(|n| mesh_bericht(p, MeshId(n)))
                .collect();
            let materialien: Vec<Value> = registrierte_nummern(eintrag, "materialien")
                .into_iter()
                .map(|n| material_bericht(p, MaterialId(n)))
                .collect();
            return Ok(json!({
                "ok": true,
                "wiederholung": true,
                "pfad": schluessel,
                "netze": netze,
                "materialien": materialien,
            }));
        }
    }

    // Datei liegt offenkundig neu oder geändert vor: erst jetzt importieren.
    let ordner: PathBuf = pfad
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    let (import, texturen) = if endung == "obj" {
        (re_io::import(&pfad).map_err(|e| e.to_string())?, Vec::new())
    } else {
        re_io::import_full(&pfad).map_err(|e| e.to_string())?
    };
    // Eingebettete Bilder neben dem Modell ablegen — ein von Hand
    // nachgearbeitetes Bild gewinnt: die Tür schreibt nichts über
    // eine bestehende Datei hinweg. Der Modellname vorangestellt,
    // damit zwei Modelle im selben Ordner sich nicht dieselbe
    // Bild-datei streitig machen.
    let vorname = pfad
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "modell".to_string());
    let bild_name = |name: &str| bild_pfad_name(&vorname, name);
    let mut texturen_pfad = Vec::new();
    for (name, bytes) in &texturen {
        let ziel = ordner.join(bild_name(name));
        if !ziel.exists() {
            std::fs::write(&ziel, bytes).map_err(|e| format!("{}: {e}", ziel.display()))?;
        }
        texturen_pfad.push(ziel.display().to_string());
    }

    // Additiv in die Bibliothek — in BTreeMap-Reihenfolge, damit ein
    // gleicher Bau immer dieselben Nummern würfelt.
    let mut netze = Vec::new();
    for mesh in import.library.meshes.values() {
        netze.push(p.library.add_mesh(mesh.clone()));
    }
    let mut materialien = Vec::new();
    for m in import.library.materials.values() {
        let mut m = m.clone();
        for slot in [&mut m.albedo_texture_id, &mut m.normal_texture_id] {
            if let Some(id) = slot.as_ref() {
                if id.starts_with("image_") {
                    *slot = Some(ordner.join(bild_name(id)).display().to_string());
                }
            }
        }
        materialien.push(p.library.add_material(m));
    }

    let eintrag = json!({
        "stempel": stempel,
        "netze": netze.iter().map(|m| m.0).collect::<Vec<u32>>(),
        "materialien": materialien.iter().map(|m| m.0).collect::<Vec<u32>>(),
        "texturen": texturen_pfad,
    });
    {
        let reg = p
            .einstellungen
            .entry(ASSET_SCHLUESSEL.to_string())
            .or_insert_with(|| json!({}));
        if !reg.is_object() {
            *reg = json!({});
        }
        reg.as_object_mut()
            .ok_or("Einstellung 'asset.lade' ist kein Objekt")?
            .insert(schluessel.clone(), eintrag);
    }
    let bericht_netze: Vec<Value> = netze.iter().map(|id| mesh_bericht(p, *id)).collect();
    let bericht_mats: Vec<Value> = materialien
        .iter()
        .map(|id| material_bericht(p, *id))
        .collect();
    doc.dirty = true;
    Ok(json!({
        "ok": true,
        "wiederholung": false,
        "pfad": schluessel,
        "netze": bericht_netze,
        "materialien": bericht_mats,
        "texturen": texturen_pfad,
    }))
}

/// `scene.spawn` — Mesh als Knoten ins Blatt stellen.
fn scene_spawn(d: &SharedProjectDoc, args: &Value) -> Result<Value, String> {
    nur_schluesel(
        args,
        &[
            "netz",
            "name",
            "vater",
            "ort",
            "drehung",
            "skala",
            "material",
            "bewegung",
            "auf_boden",
        ],
    )?;
    let netz = args
        .get("netz")
        .and_then(|v| v.as_u64())
        .ok_or("Parameter 'netz' fehlt (Mesh-Nummer aus asset.lade)")?;
    let felder = felder_lese(args)?;
    let mut doc = klemme(d)?;
    knoten_setzen(&mut doc, MeshId(netz as u32), felder)
}

/// Spawn-Felder, die `scene.spawn` und `scene.grundform` teilen — so
/// laufen beide Türen exakt dieselbe Bodenregel (auf_boden,
/// Defaultwerte, Formatfehler) ohne Drift. Werte werden vor dem
/// Blattgriff geprüft: ein abgelehnter Ruf hebt die Sitzung
/// unverändert auf.
struct SpawnFelder {
    name: Option<String>,
    vater: Option<NodeId>,
    ort: [f32; 3],
    drehung: [f32; 4],
    skala: [f32; 3],
    material: Option<MaterialId>,
    bewegung: Option<Motion>,
}

fn felder_lese(args: &Value) -> Result<SpawnFelder, String> {
    let mut ort = args.get("ort").map(vec3).transpose()?.unwrap_or([0.0; 3]);
    // Auf den Boden stellen: die Y-Angabe wird zum Abstand über der
    // Relief-Fläche an dieser Stelle — dasselbe Feld, das der Renderer
    // zeichnet (re_world::relief, Same aus dem Rezept).
    if args
        .get("auf_boden")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        let grund = re_world::relief::hoehe(ort[0] as f64, ort[2] as f64) as f32;
        ort[1] += grund;
    }
    let drehung = args
        .get("drehung")
        .map(quat)
        .transpose()?
        .unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let skala = args
        .get("skala")
        .map(skala)
        .transpose()?
        .unwrap_or([1.0; 3]);
    let bewegung = bewegung_lese(args.get("bewegung").unwrap_or(&Value::Null))?;
    let vater = match args.get("vater") {
        None | Some(Value::Null) => None,
        Some(v) => Some(NodeId(
            v.as_u64()
                .ok_or("vater erwartet eine ganze Knoten-Nummer")? as u32,
        )),
    };
    let material = match args.get("material") {
        None | Some(Value::Null) => None,
        Some(v) => Some(MaterialId(
            v.as_u64().ok_or("material erwartet eine ganze Nummer")? as u32,
        )),
    };
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    Ok(SpawnFelder {
        name,
        vater,
        ort,
        drehung,
        skala,
        material,
        bewegung,
    })
}

/// Ein Bibliotheks-Mesh ins Blatt stellen — der eigentliche Griff
/// beider Spawn-Türen. Die Existenzprüfungen (Mesh, Material, vater)
/// geschehen unter ein und derselben Sperre.
fn knoten_setzen(
    doc: &mut MutexGuard<'_, crate::project::ProjectDoc>,
    mid: MeshId,
    f: SpawnFelder,
) -> Result<Value, String> {
    let p = doc
        .project
        .as_mut()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
    let meshname = p
        .library
        .meshes
        .get(&mid)
        .ok_or(format!(
            "kein Mesh {} in der Bibliothek — erst asset.lade",
            mid.0
        ))?
        .name
        .clone();
    if let Some(mat) = f.material {
        p.library
            .materials
            .get(&mat)
            .ok_or(format!("kein Material {} in der Bibliothek", mat.0))?;
    }
    if let Some(v) = f.vater {
        p.scene
            .get(v)
            .ok_or(format!("kein Knoten {} als vater", v.0))?;
    }
    let name = f.name.unwrap_or(meshname);
    let knoten = p.scene.insert(
        f.vater,
        Node {
            name: name.clone(),
            transform: Transform {
                translation: f.ort,
                rotation: f.drehung,
                scale: f.skala,
            },
            kind: NodeKind::MeshInstance {
                mesh: mid,
                material: f.material,
                skeleton_node: None,
            },
            motion: f.bewegung.unwrap_or_default(),
            ..Default::default()
        },
    );
    doc.dirty = true;
    Ok(json!({ "ok": true, "knoten": knoten.0, "name": name, "ort": f.ort }))
}

/// Zahl mit Default aus dem Argumentblatt — nicht endlich oder aus der
/// Größe (nicht positiv, über zehntausend) ist eine ehrliche Ablehnung.
fn zahl(args: &Value, schluessel: &str, default: f32) -> Result<f32, String> {
    match args.get(schluessel) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => {
            let z = v
                .as_f64()
                .ok_or(format!("'{schluessel}' erwartet eine Zahl"))? as f32;
            if !z.is_finite() || z <= 0.0 || z > 10_000.0 {
                return Err(format!(
                    "'{schluessel}' muss eine endliche Zahl über null und unter zehntausend sein"
                ));
            }
            Ok(z)
        }
    }
}

/// `scene.grundform` — Grundform aus dem Baukasten (re_core::primitives):
/// Mesh bauen, in die Bibliothek legen und ins Blatt stellen — durch
/// dieselbe Spawn-Maschine wie scene.spawn, damit aus Bauen und
/// Stellen ein Ruf wird.
fn scene_grundform(d: &SharedProjectDoc, args: &Value) -> Result<Value, String> {
    nur_schluesel(
        args,
        &[
            "art",
            "masse",
            "masse_b",
            "segmente",
            "name",
            "vater",
            "ort",
            "drehung",
            "skala",
            "material",
            "bewegung",
            "auf_boden",
        ],
    )?;
    let art = args.get("art").and_then(|v| v.as_str()).ok_or(
        "Parameter 'art' fehlt (box|sphere|cylinder|cone|capsule|torus|plane|rect|circle)",
    )?;
    let kind = re_core::primitives::PrimitiveKind::parse(art)
        .ok_or(format!("unbekannte grundform '{art}' — die Nine: box, sphere, cylinder, cone, capsule, torus, plane, rect, circle"))?;
    let masse = zahl(args, "masse", 1.0)?;
    let masse_b = zahl(args, "masse_b", 1.0)?;
    let segmente = match args.get("segmente") {
        None | Some(Value::Null) => 16,
        Some(v) => v
            .as_u64()
            .filter(|n| (3..=256).contains(n))
            .ok_or("segmente erwartet eine ganze Zahl von 3 bis 256")? as u32,
    };
    // Spawn-Felder vor dem Mesh lesen: ein abgelehnter Ruf darf kein
    // verwaistes Mesh in der Bibliothek hinterlassen.
    let felder = felder_lese(args)?;
    let mut mesh = re_core::primitives::generate(kind, masse, masse_b, segmente);
    if mesh.normals.is_none() {
        mesh.compute_normals();
    }
    mesh.name = kind.name().to_string();
    let mut doc = klemme(d)?;
    // Existenz von Material und vater vor der Mesh-Anlage prüfen —
    // dieselbe Atomregel wie oben.
    if let Some(p) = doc.project.as_ref() {
        if let Some(mat) = felder.material {
            p.library
                .materials
                .get(&mat)
                .ok_or(format!("kein Material {} in der Bibliothek", mat.0))?;
        }
        if let Some(v) = felder.vater {
            p.scene
                .get(v)
                .ok_or(format!("kein Knoten {} als vater", v.0))?;
        }
    }
    let p = doc
        .project
        .as_mut()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
    let mid = p.library.add_mesh(mesh);
    let mut r = knoten_setzen(&mut doc, mid, felder)?;
    r["netz"] = json!(mid.0);
    Ok(r)
}

/// Teil einer Komposition: Bibliotheks-Netz plus Back-Transform.
struct KompoTeil {
    netz: u32,
    ort: [f32; 3],
    drehung: [f32; 4],
    skala: [f32; 3],
}

/// `netz.kompose` — Prop aus Teilen komponieren: je Teil seinen
/// Transform in die Vertex-Positionen backen, dann die Geometrie zu
/// einem neuen Bibliotheks-Mesh vereinigen (merge_meshes). Kein
/// Modellier-External — der Baukasten selbst schweißt das Stück.
/// Dokumentierte Grenze: der Verbund hält Geometrie und rechnet
/// Normalen neu; uv und je-Teil-Material gehen verloren — ein Prop
/// trägt ein Material, beim Spawn gesetzt.
fn netz_kompose(d: &SharedProjectDoc, args: &Value) -> Result<Value, String> {
    nur_schluesel(args, &["teile", "name"])?;
    let teile = args
        .get("teile")
        .and_then(|v| v.as_array())
        .ok_or("Parameter 'teile' fehlt (Liste von Objekten mit 'netz', optional 'ort', 'drehung', 'skala')")?;
    if teile.is_empty() {
        return Err("mindestens ein Teil verlangt".to_string());
    }
    // Alles vor dem Blattgriff prüfen — abgelehnte Rufe ändern nichts.
    let mut stueck_feld = Vec::with_capacity(teile.len());
    for t in teile {
        nur_schluesel(t, &["netz", "ort", "drehung", "skala"])?;
        let netz = t
            .get("netz")
            .and_then(|v| v.as_u64())
            .ok_or("teil: 'netz' (Mesh-Nummer) fehlt")?;
        if netz > u32::MAX as u64 {
            return Err("teil: netz-Nummer zu groß".to_string());
        }
        stueck_feld.push(KompoTeil {
            netz: netz as u32,
            ort: t.get("ort").map(vec3).transpose()?.unwrap_or([0.0; 3]),
            drehung: t
                .get("drehung")
                .map(quat)
                .transpose()?
                .unwrap_or([0.0, 0.0, 0.0, 1.0]),
            skala: t.get("skala").map(skala).transpose()?.unwrap_or([1.0; 3]),
        });
    }
    let name = args
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("prop")
        .to_string();
    let mut doc = klemme(d)?;
    let p = doc
        .project
        .as_mut()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
    let mut stuecke = Vec::with_capacity(stueck_feld.len());
    for t in &stueck_feld {
        let grund = p
            .library
            .meshes
            .get(&MeshId(t.netz))
            .ok_or(format!(
                "kein Mesh {} in der Bibliothek — erst asset.lade oder scene.grundform",
                t.netz
            ))?
            .clone();
        let mut m = grund;
        re_core::primitives::bake_transform(
            &mut m,
            &Transform {
                translation: t.ort,
                rotation: t.drehung,
                scale: t.skala,
            },
        );
        stuecke.push(m);
    }
    let mut verbund = re_core::tilebuild::merge_meshes(&stuecke);
    let positionen = verbund.positions.len();
    verbund.name = name.clone();
    let mid = p.library.add_mesh(verbund);
    doc.dirty = true;
    Ok(json!({
        "ok": true,
        "netz": mid.0,
        "name": name,
        "teile": stuecke.len(),
        "positionen": positionen,
    }))
}

/// `scene.bewege` — Transform, Bewegung und Sichtbarkeit eines Knotens
/// setzen (jedes Feld einzeln oder zusammen).
fn scene_bewege(d: &SharedProjectDoc, args: &Value) -> Result<Value, String> {
    nur_schluesel(
        args,
        &["knoten", "ort", "drehung", "skala", "bewegung", "sichtbar"],
    )?;
    let knoten = args
        .get("knoten")
        .and_then(|v| v.as_u64())
        .ok_or("Parameter 'knoten' fehlt")?;
    let ort = args.get("ort").map(vec3).transpose()?;
    let drehung = args.get("drehung").map(quat).transpose()?;
    let skala = args.get("skala").map(skala).transpose()?;
    let bewegung = args.get("bewegung").map(bewegung_lese).transpose()?;
    let sichtbar = match args.get("sichtbar") {
        None => None,
        Some(v) => Some(v.as_bool().ok_or("'sichtbar' erwartet wahr oder falsch")?),
    };
    if ort.is_none()
        && drehung.is_none()
        && skala.is_none()
        && bewegung.is_none()
        && sichtbar.is_none()
    {
        return Err(
            "nichts zu tun — almeno ort, drehung, skala, bewegung oder sichtbar mitgeben"
                .to_string(),
        );
    }
    let mut doc = klemme(d)?;
    let p = doc
        .project
        .as_mut()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
    let n = p
        .scene
        .get_mut(NodeId(knoten as u32))
        .ok_or(format!("kein Knoten {knoten}"))?;
    if let Some(v) = ort {
        n.transform.translation = v;
    }
    if let Some(v) = drehung {
        n.transform.rotation = v;
    }
    if let Some(v) = skala {
        n.transform.scale = v;
    }
    if let Some(v) = bewegung {
        n.motion = v.unwrap_or(Motion::None);
    }
    if let Some(v) = sichtbar {
        n.visible = v;
    }
    let bericht = json!({
        "ok": true,
        "knoten": knoten,
        "ort": n.transform.translation,
        "drehung": n.transform.rotation,
        "skala": n.transform.scale,
        "bewegung": bewegung_bericht(&n.motion),
        "sichtbar": n.visible,
    });
    doc.dirty = true;
    Ok(bericht)
}

/// `scene.despawn` — Knoten (mit seinem Unterbaum) aus dem Blatt nehmen.
fn scene_despawn(d: &SharedProjectDoc, args: &Value) -> Result<Value, String> {
    nur_schluesel(args, &["knoten"])?;
    let knoten = args
        .get("knoten")
        .and_then(|v| v.as_u64())
        .ok_or("Parameter 'knoten' fehlt")?;
    let mut doc = klemme(d)?;
    let p = doc
        .project
        .as_mut()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
    let name = p
        .scene
        .get(NodeId(knoten as u32))
        .ok_or(format!("kein Knoten {knoten}"))?
        .name
        .clone();
    p.scene.remove_subtree(NodeId(knoten as u32));
    doc.dirty = true;
    Ok(json!({ "ok": true, "knoten": knoten, "name": name }))
}

use re_core::project::Ziel;

/// Eintrag einer Modell-Gruppe im Kur-Manifest: Datei plus Vorgaben.
fn modell_ort(spec: &Value) -> Result<String, String> {
    nur_schluesel(
        spec,
        &[
            "pfad",
            "netz",
            "material",
            "skala",
            "bewegung",
            "drehung",
            "auf_boden",
        ],
    )
    .map_err(|_| {
        "Modell-Eintrag nimmt nur pfad, netz, material, skala, bewegung, drehung, auf_boden"
            .to_string()
    })?;
    spec.get("pfad")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or("Modell-Eintrag braucht 'pfad'".to_string())
}

/// `vorlage.kur {pfad}` — eine kuratierte Start-Szene aus einem
/// Manifest-Blatt (workspace-feste JSON) ins offene Projektblatt
/// instanzieren. Jede Modellgruppe läuft durch `asset.lade`, jede
/// Instanz durch `scene.spawn` — dieselben Wege, die Agentin und
/// Fensterknopf nehmen. Das Manifest ist die Kuratierung: nichts
/// wird prozedural erzeugt.
///
/// Ziel-Budget-Filter: eine Instanz mit `ab_ziel` erscheint nur auf
/// Projekten, deren Ziel-Budget mindestens so groß ist — web bekommt
/// die Auslese, desktop die volle Kur.
fn vorlage_kur(d: &SharedProjectDoc, w: &Workspace, args: &Value) -> Result<Value, String> {
    nur_schluesel(args, &["pfad"])?;
    let raw = args
        .get("pfad")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'pfad' fehlt (Kur-Manifest im Workspace)")?;
    let weg = w.resolve(raw)?;
    let text = std::fs::read_to_string(&weg).map_err(|e| format!("{}: {e}", weg.display()))?;
    let manifest: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", weg.display()))?;
    nur_schluesel(&manifest, &["name", "modelle", "instanzen"])
        .map_err(|e| format!("Manifest: {e}"))?;
    let modelle = manifest["modelle"]
        .as_object()
        .ok_or("Manifest braucht 'modelle' (Objekt)")?;
    let instanzen = manifest["instanzen"]
        .as_array()
        .ok_or("Manifest braucht 'instanzen' (Liste)")?;

    // Vor dem ersten Blattgriff prüfen: alle Kur-Dateien vorhanden,
    // alle Modelle wohlgeformt, alle Instanzen wohlgeformt.
    let mut modell_pfade = Vec::new();
    for (name, spec) in modelle {
        let pfad = modell_ort(spec).map_err(|e| format!("Modell '{name}': {e}"))?;
        let ort = w.resolve(&pfad)?;
        datei_stempel(&ort).map_err(|e| format!("Modell '{name}': {e}"))?;
        modell_pfade.push((name.clone(), pfad));
    }
    let mut vorpruefung = Vec::new();
    for (i, inst) in instanzen.iter().enumerate() {
        nur_schluesel(
            inst,
            &[
                "modell",
                "name",
                "ort",
                "drehung",
                "skala",
                "material",
                "netz",
                "bewegung",
                "ab_ziel",
                "auf_boden",
            ],
        )
        .map_err(|e| format!("Instanz {i}: {e}"))?;
        let modell = inst["modell"]
            .as_str()
            .ok_or(format!("Instanz {i}: 'modell' fehlt"))?
            .to_string();
        if !modelle.contains_key(&modell) {
            return Err(format!("Instanz {i}: kein Modell '{modell}' im Manifest"));
        }
        let ort = inst["ort"]
            .as_array()
            .ok_or(format!("Instanz {i}: 'ort' braucht drei Zahlen"))?;
        if ort.len() != 3 || ort.iter().any(|v| v.as_f64().is_none()) {
            return Err(format!("Instanz {i}: 'ort' braucht drei Zahlen"));
        }
        let ab_ziel = match inst.get("ab_ziel") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                Ziel::from_schluessel(
                    v.as_str()
                        .ok_or(format!("Instanz {i}: 'ab_ziel' als Text"))?,
                )
                .ok_or(format!("Instanz {i}: unbekanntes ab_ziel"))?,
            ),
        };
        vorpruefung.push((modell, ab_ziel));
    }

    let doc = klemme(d)?;
    let ziel = doc
        .project
        .as_ref()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?
        .ziel;
    drop(doc);

    // Modelle laden (additiv, Dedup durch asset_lade selbst).
    let mut geladene: Vec<serde_json::Map<String, Value>> = Vec::new();
    for (name, pfad) in &modell_pfade {
        let r = asset_lade(d, w, &json!({ "pfad": pfad }))
            .map_err(|e| format!("Modell '{name}': {e}"))?;
        geladene.push(r.as_object().cloned().unwrap_or_default());
    }

    let budget = ziel.welt_budget();
    let mut gebaut = 0usize;
    let mut uebersprungen = Vec::new();
    for (i, (modell, ab_ziel)) in vorpruefung.into_iter().enumerate() {
        if let Some(z) = ab_ziel {
            if budget < z.welt_budget() {
                uebersprungen.push(json!({
                    "index": i,
                    "modell": modell,
                    "grund": format!("budget {} < {}", budget, z.welt_budget()),
                }));
                continue;
            }
        }
        let inst = &instanzen[i];
        let spec = &modelle[&modell];
        let idx = modell_pfade.iter().position(|(n, _)| *n == modell).unwrap();
        let bericht = &geladene[idx];
        let pick = |slot: &str, feld: &str| -> Option<Value> {
            inst.get(feld)
                .or_else(|| spec.get(feld))
                .cloned()
                .filter(|v| !v.is_null())
                .or_else(|| {
                    bericht[slot]
                        .as_array()
                        .and_then(|a| a.first())
                        .map(|e| e["id"].clone())
                })
        };
        // Nummer des Maschen: Instanz-Vorgabe, sonst Modell-Vorgabe,
        // sonst die erste Masche des Ladevorgangs.
        let netz = inst
            .get("netz")
            .filter(|v| !v.is_null())
            .cloned()
            .or_else(|| spec.get("netz").cloned().filter(|v| !v.is_null()))
            .or_else(|| {
                bericht["netze"]
                    .as_array()
                    .and_then(|a| a.first())
                    .map(|e| e["id"].clone())
            })
            .ok_or(format!("Instanz {i}: kein Netz am Modell '{modell}'"))?;
        let material = pick("materialien", "material");
        let mut ruf = json!({
            "netz": netz,
            "ort": inst["ort"],
        });
        if let Some(v) = material {
            ruf["material"] = v;
        }
        for feld in ["name", "drehung", "skala", "bewegung", "auf_boden"] {
            if let Some(v) = inst
                .get(feld)
                .or_else(|| spec.get(feld))
                .filter(|v| !v.is_null())
            {
                ruf[feld] = v.clone();
            }
        }
        scene_spawn(d, &ruf).map_err(|e| format!("Instanz {i} ({modell}): {e}"))?;
        gebaut += 1;
    }

    Ok(json!({
        "ok": true,
        "kur": manifest.get("name").and_then(|v| v.as_str()).unwrap_or(raw),
        "ziel": ziel.schluessel(),
        "modelle": modell_pfade.iter().enumerate().map(|(i, (n, _))| json!({
            "name": n,
            "netze": geladene[i]["netze"],
        })).collect::<Vec<Value>>(),
        "instanzen": { "gebaut": gebaut, "uebersprungen": uebersprungen },
    }))
}

/// Hängt die Szenen-Türen an die Naht: `asset.lade`, `scene.spawn`,
/// `scene.bewege`, `scene.despawn` und die Kur-Tür `vorlage.kur`.
pub fn register_szene_tools(
    reg: &mut CapabilityRegistry,
    doc: SharedProjectDoc,
    ws: Arc<Workspace>,
) {
    {
        let d = doc.clone();
        let w = ws.clone();
        reg.register(
            ToolSpec::new(
                "asset.lade",
                "Modell-Datei (glb/gltf/obj) ADDITIV in die Bibliothek des offenen Blatts legen: Meshes, Materialien, eingebettete Texturen (neben das Modell geschrieben, bestehende bleiben); Dedup über Datei-Stempel — ersetzt nichts, lädt wiederholt nichts",
                json!({ "typ": "object", "felder": {
                    "pfad": { "typ": "string" }
                } }),
            ),
            move |args| asset_lade(&d, &w, &args),
        );
    }
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::new(
                "asset.liste",
                "Die Bibliothek des offenen Blatts melden (reine Lektuere): 'netze' und 'materialien' je mit id, name und Maßzahlen, dazu 'quellen' — das Lade-Register mit pfad, stempel und den Nummern, die jede Datei beigesteuert hat; ohne Projekt scheitert die Tür ehrlich",
                json!({ "typ": "object", "felder": {} }),
            ),
            move |_| {
                let doc = klemme(&d)?;
                let p = doc
                    .project
                    .as_ref()
                    .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
                let netze: Vec<Value> = p
                    .library
                    .meshes
                    .keys()
                    .copied()
                    .map(|id| mesh_bericht(p, id))
                    .collect();
                let materialien: Vec<Value> = p
                    .library
                    .materials
                    .keys()
                    .copied()
                    .map(|id| material_bericht(p, id))
                    .collect();
                let mut quellen: Vec<Value> = laderegister(p)
                    .into_iter()
                    .map(|(pfad, e)| {
                        json!({
                            "pfad": pfad,
                            "stempel": e.get("stempel").cloned().unwrap_or(Value::Null),
                            "netze": e.get("netze").cloned().unwrap_or_else(|| json!([])),
                            "materialien": e.get("materialien").cloned().unwrap_or_else(|| json!([])),
                            "texturen": e.get("texturen").cloned().unwrap_or_else(|| json!([])),
                        })
                    })
                    .collect();
                quellen.sort_by(|a, b| a["pfad"].as_str().cmp(&b["pfad"].as_str()));
                Ok(json!({
                    "netze": netze,
                    "materialien": materialien,
                    "quellen": quellen,
                }))
            },
        );
    }
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::new(
                "scene.spawn",
                "Mesh aus der Bibliothek als Knoten ins Blatt stellen: 'netz' (Nummer), optional 'name', 'vater', 'ort' [x,y,z], 'drehung' [x,y,z,w], 'skala' (Zahl oder [x,y,z]), 'material', 'bewegung' {typ: schaukel|welle|schwimm, amplitude, tempo}, 'auf_boden' (bool: Y-Angabe wird Abstand ueber der Relief-Flaeche an dieser Stelle) — liefert die Knoten-Nummer",
                json!({ "typ": "object", "felder": {
                    "netz": { "typ": "integer" },
                    "name": { "typ": "string" },
                    "vater": { "typ": "integer" },
                    "ort": { "typ": "array" },
                    "drehung": { "typ": "array" },
                    "skala": { "typ": "number" },
                    "material": { "typ": "integer" },
                    "bewegung": { "typ": "object" },
                    "auf_boden": { "typ": "boolean" }
                } }),
            ),
            move |args| scene_spawn(&d, &args),
        );
    }
    {
        // ── Kiste 9: Prop-Kit — Grundform bauen und stellen, in einem Ruf ──
        let d = doc.clone();
        reg.register(
            ToolSpec::new(
                "scene.grundform",
                "Grundform aus dem Baukasten ins Blatt stellen: 'art' (box, sphere, cylinder, cone, capsule, torus, plane, rect, circle — Aliasse cube/rectangle/disc), 'masse' und 'masse_b' (Maße, Default 1), 'segmente' (3 bis 256, Default 16) — das Mesh entsteht in der Bibliothek und reitet denselben Spawn wie scene.spawn (alle deren Felder: 'name', 'vater', 'ort', 'drehung', 'skala', 'material', 'bewegung', 'auf_boden'); liefert 'netz' und 'knoten'",
                json!({ "typ": "object", "felder": {
                    "art": { "typ": "string" },
                    "masse": { "typ": "number" },
                    "masse_b": { "typ": "number" },
                    "segmente": { "typ": "integer" },
                    "name": { "typ": "string" },
                    "vater": { "typ": "integer" },
                    "ort": { "typ": "array" },
                    "drehung": { "typ": "array" },
                    "skala": { "typ": "number" },
                    "material": { "typ": "integer" },
                    "bewegung": { "typ": "object" },
                    "auf_boden": { "typ": "boolean" }
                } }),
            ),
            move |args| scene_grundform(&d, &args),
        );
    }
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::new(
                "netz.kompose",
                "Prop aus Teilen schweißen (kein Modellier-External): 'teile' als Liste von {netz, ort?, drehung?, skala?} — je Teil der Transform in die Vertex-Positionen gebacken, die Vereinigung wird ein neues Bibliotheks-Mesh (Geometrie vereint, Normalen neu gerechnet; uv und je-Teil-Material gehen verloren — ein Prop trägt ein Material beim Spawn); liefert 'netz'",
                json!({ "typ": "object", "felder": {
                    "teile": { "typ": "array" },
                    "name": { "typ": "string" }
                } }),
            ),
            move |args| netz_kompose(&d, &args),
        );
    }
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::new(
                "scene.bewege",
                "Knoten im Blatt verändern: 'knoten' plus mindestens 'ort', 'drehung', 'skala', 'bewegung' (null löscht die Schwingung) oder 'sichtbar'",
                json!({ "typ": "object", "felder": {
                    "knoten": { "typ": "integer" },
                    "ort": { "typ": "array" },
                    "drehung": { "typ": "array" },
                    "skala": { "typ": "number" },
                    "bewegung": { "typ": "object" },
                    "sichtbar": { "typ": "boolean" }
                } }),
            ),
            move |args| scene_bewege(&d, &args),
        );
    }
    {
        let d = doc.clone();
        reg.register(
            ToolSpec::new(
                "scene.despawn",
                "Knoten (mit Unterbaum) aus dem Blatt nehmen: 'knoten'",
                json!({ "typ": "object", "felder": {
                    "knoten": { "typ": "integer" }
                } }),
            ),
            move |args| scene_despawn(&d, &args),
        );
    }
    {
        let d = doc.clone();
        let w = ws.clone();
        reg.register(
            ToolSpec::new(
                "vorlage.kur",
                "Kuratierte Start-Szene aus einem Manifest (workspace-feste JSON mit 'modelle' und 'instanzen') ins offene Blatt legen: jedes Modell durch asset.lade, jede Instanz durch scene.spawn — Instanzen mit 'ab_ziel' erscheinen nur auf Zielen mit mindestens dem gleichen Welt-Budget (web bekommt die Auslese, desktop die volle Kur)",
                json!({ "typ": "object", "felder": {
                    "pfad": { "typ": "string" }
                } }),
            ),
            move |args| vorlage_kur(&d, &w, &args),
        );
    }
    {
        // ── Kiste 3: Einzelmaterial als Engine-JSON raus und herein ───
        let d = doc.clone();
        let w = ws.clone();
        reg.register(
            ToolSpec::new(
                "material.export",
                "Ein Material der Bibliothek als Engine-JSON in den Workspace schreiben: \
                 'material' (Nummer), 'pfad' — Pfade auf Texturen bleiben, wie sie im Blatt \
                 stehen; material.import liest dieselbe Datei wieder ein",
                json!({ "typ": "object", "felder": {
                    "material": { "typ": "integer" },
                    "pfad": { "typ": "string" }
                } }),
            ),
            move |args| material_export(&d, &w, &args),
        );
    }
    {
        let d = doc;
        let w = ws;
        reg.register(
            ToolSpec::new(
                "material.import",
                "Material-JSON (von material.export) additiv in die Bibliothek legen: 'pfad' — \
                 Dedup über Datei-Stempel wie bei asset.lade: dieselbe Datei zweimal laden \
                 ergibt eine Kopie; fremde Schlüssel im JSON werden nicht geprüft, das Blatt \
                 bleibt bis project.save gültig",
                json!({ "typ": "object", "felder": {
                    "pfad": { "typ": "string" }
                } }),
            ),
            move |args| material_import(&d, &w, &args),
        );
    }
}

/// Schlüssel im Einstellungs-Feld des Blatts: welche Material-Dateien
/// sind bereits importiert?
const MATERIAL_SCHLUESSEL: &str = "material.import";

/// Workspace-relativer Blattschlüssel (wie bei asset.lade), damit
/// dasselbe File auf jeder Maschine unter demselben Schlüssel liegt.
fn blattschluessel(pfad: &Path, w: &Workspace) -> String {
    pfad.strip_prefix(w.root())
        .ok()
        .and_then(|r| r.to_str())
        .map(|r| r.to_string())
        .unwrap_or_else(|| pfad.display().to_string())
}

/// `material.export {material, pfad}` — Bibliotheksmaterial als JSON.
fn material_export(d: &SharedProjectDoc, w: &Workspace, args: &Value) -> Result<Value, String> {
    nur_schluesel(args, &["material", "pfad"])?;
    let nummer = args
        .get("material")
        .and_then(|v| v.as_u64())
        .ok_or("Parameter 'material' fehlt (Nummer aus der Bibliothek)")?;
    let raw = args
        .get("pfad")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'pfad' fehlt")?;
    let pfad = w.resolve(raw)?;
    let doc = klemme(d)?;
    let p = doc
        .project
        .as_ref()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;
    let material = p
        .library
        .materials
        .get(&MaterialId(nummer as u32))
        .ok_or(format!("kein Material {nummer} in der Bibliothek"))?;
    let text = serde_json::to_string_pretty(material).map_err(|e| format!("serialisieren: {e}"))?;
    std::fs::write(&pfad, text).map_err(|e| format!("{}: {e}", pfad.display()))?;
    Ok(json!({ "ok": true, "pfad": raw, "name": material.name }))
}

/// `material.import {pfad}` — Material-JSON additiv in die Bibliothek.
fn material_import(d: &SharedProjectDoc, w: &Workspace, args: &Value) -> Result<Value, String> {
    nur_schluesel(args, &["pfad"])?;
    let raw = args
        .get("pfad")
        .and_then(|v| v.as_str())
        .ok_or("Parameter 'pfad' fehlt")?;
    let pfad = w.resolve(raw)?;
    let endung = pfad
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if endung != "json" {
        return Err(format!(
            "unbekanntes format '.{endung}' — die Materialtür liest Engine-JSON (.json)"
        ));
    }
    let stempel = datei_stempel(&pfad)?;
    let schluessel = blattschluessel(&pfad, w);

    let mut doc = klemme(d)?;
    let p = doc
        .project
        .as_mut()
        .ok_or("kein Projekt geladen — erst project.new oder project.load")?;

    // Derselbe Stempel schon importiert? Alte Nummer zurückgeben.
    if let Some(eintrag) = p
        .einstellungen
        .get(MATERIAL_SCHLUESSEL)
        .and_then(|v| v.as_object())
        .and_then(|m| m.get(&schluessel))
    {
        if eintrag["stempel"] == json!(stempel) {
            if let Some(nummer) = eintrag["material"].as_u64() {
                if let Some(material) = p.library.materials.get(&MaterialId(nummer as u32)) {
                    return Ok(json!({
                        "ok": true,
                        "wiederholung": true,
                        "material": nummer,
                        "name": material.name,
                        "pfad": schluessel,
                    }));
                }
            }
        }
    }

    let text = std::fs::read_to_string(&pfad).map_err(|e| format!("{}: {e}", pfad.display()))?;
    let material: Material = serde_json::from_str(&text).map_err(|e| format!("parsen: {e}"))?;
    let name = material.name.clone();
    let id = p.library.add_material(material);
    p.einstellungen
        .entry(MATERIAL_SCHLUESSEL.to_string())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or("Einstellung 'material.import' ist kein Objekt")?
        .insert(
            schluessel.clone(),
            json!({ "stempel": stempel, "material": id.0 }),
        );
    doc.dirty = true;
    Ok(json!({
        "ok": true,
        "wiederholung": false,
        "material": id.0,
        "name": name,
        "pfad": schluessel,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::ProjectDoc;
    use crate::register_project_tools;
    use re_agent::capability::CapabilityRegistry;
    use re_core::material::Material;
    use re_core::primitives::PrimitiveKind;
    use re_core::project::Project as CoreProject;
    use serde_json::json;
    use std::fs;
    use std::sync::Mutex;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("re_szene_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Kleines Modell (Box + Material) als glb in den Ordner schreiben —
    /// so, wie ein Export von der Kur liegt.
    fn modell_glb(dir: &Path) -> PathBuf {
        let mut p = CoreProject::new("klotz");
        let mesh = re_core::primitives::generate(PrimitiveKind::Box, 1.0, 2.0, 1);
        let mid = p.library.add_mesh(mesh);
        let mat = p
            .library
            .add_material(Material::colored("Rinde", [0.3, 0.2, 0.1, 1.0]));
        p.scene.insert(
            None,
            Node {
                name: "Klotz".into(),
                kind: NodeKind::MeshInstance {
                    mesh: mid,
                    material: Some(mat),
                    skeleton_node: None,
                },
                ..Default::default()
            },
        );
        let pfad = dir.join("klotz.glb");
        re_io::export(&p, &pfad).expect("export");
        pfad
    }

    fn aufbau(dir: &Path) -> (CapabilityRegistry, SharedProjectDoc) {
        let doc = SharedProjectDoc::new(Mutex::new(ProjectDoc::new_empty()));
        let mut reg = CapabilityRegistry::new();
        register_project_tools(
            &mut reg,
            doc.clone(),
            Arc::new(Workspace::new(dir)),
            Arc::new(Mutex::new(crate::EditorState::new(glam::Vec3::ZERO))),
        );
        register_szene_tools(&mut reg, doc.clone(), Arc::new(Workspace::new(dir)));
        (reg, doc)
    }

    fn fingerprint(doc: &SharedProjectDoc) -> String {
        let d = doc.lock().unwrap();
        d.project
            .as_ref()
            .map(|p| p.fingerprint())
            .unwrap_or_default()
    }

    /// Die Absage einer Tür als Text (das Fehler-Enum antwortet mit Display).
    fn abweis(r: Result<Value, re_agent::capability::CapabilityError>) -> String {
        r.err().map(|e| e.to_string()).unwrap_or_default()
    }

    #[test]
    fn asset_lade_ist_additiv_und_stempelfest() {
        let dir = tmp("lade");
        let pfad = modell_glb(&dir);
        let (reg, doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Kur" })).unwrap();
        let vorher = fingerprint(&doc);
        let r = reg
            .call("asset.lade", json!({ "pfad": pfad.display().to_string() }))
            .unwrap();
        assert_eq!(r["ok"], json!(true));
        assert_eq!(r["wiederholung"], json!(false));
        assert_eq!(r["netze"].as_array().unwrap().len(), 1);
        assert_eq!(r["materialien"].as_array().unwrap().len(), 1);
        assert!(r["netze"][0]["ecken"].as_u64().unwrap() >= 8);
        assert!(fingerprint(&doc) != vorher, "Blatt trägt das Asset");
        // Die Szene bleibt unbeteiligt: additiv heißt ohne Knotenwurf.
        assert_eq!(
            reg.call("project.info", json!({})).unwrap()["knoten"],
            json!(0)
        );
        // Zweiter Ruf auf derselben Datei: derselbe Stempel, keine Tat.
        let st = fingerprint(&doc);
        let r2 = reg
            .call("asset.lade", json!({ "pfad": pfad.display().to_string() }))
            .unwrap();
        assert_eq!(r2["wiederholung"], json!(true));
        assert_eq!(r2["netze"][0]["id"], r["netze"][0]["id"]);
        assert_eq!(fingerprint(&doc), st, "Wiederholung lässt das Blatt ruhen");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn asset_liste_meldet_bibliothek_und_quellen() {
        // Kiste UE4: Der Content Browser liest die Bibliothek durch
        // diese Tür — Modelle mit Maßzahlen, Materialien, Quellen.
        let dir = tmp("liste");
        let pfad = modell_glb(&dir);
        let (reg, _doc) = aufbau(&dir);
        // Ohne Projekt scheitert die Tür ehrlich.
        assert!(abweis(reg.call("asset.liste", json!({}))).contains("kein Projekt"));
        reg.call("project.new", json!({ "name": "Kur" })).unwrap();
        // Grundform legt ein Bibliotheks-Mesh, asset.lade die Quelle.
        reg.call("scene.grundform", json!({ "art": "sphere" }))
            .unwrap();
        let r = reg.call("asset.liste", json!({})).unwrap();
        assert_eq!(r["netze"].as_array().unwrap().len(), 1);
        assert_eq!(r["netze"][0]["name"], json!("sphere"));
        assert!(r["netze"][0]["dreiecke"].as_u64().unwrap() > 0);
        assert_eq!(r["quellen"].as_array().unwrap().len(), 0);
        reg.call("asset.lade", json!({ "pfad": pfad.display().to_string() }))
            .unwrap();
        let r = reg.call("asset.liste", json!({})).unwrap();
        assert_eq!(r["netze"].as_array().unwrap().len(), 2);
        assert!(!r["materialien"].as_array().unwrap().is_empty());
        let quellen = r["quellen"].as_array().unwrap();
        assert_eq!(quellen.len(), 1);
        assert_eq!(quellen[0]["pfad"], json!("klotz.glb"));
        assert_eq!(quellen[0]["netze"].as_array().unwrap().len(), 1);
        // Reine Lektuere: kein Knotenwurf, kein Stempelwechsel.
        assert_eq!(
            reg.call("project.info", json!({})).unwrap()["knoten"],
            json!(1)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spawn_bewege_despawn_durch_die_tueren() {
        let dir = tmp("griff");
        let pfad = modell_glb(&dir);
        let (reg, doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Kur" })).unwrap();
        let r = reg
            .call("asset.lade", json!({ "pfad": pfad.display().to_string() }))
            .unwrap();
        let netz = r["netze"][0]["id"].clone();
        let mat = r["materialien"][0]["id"].clone();
        let s = reg
            .call(
                "scene.spawn",
                json!({ "netz": netz, "name": "Uferkiste", "ort": [1.0, 2.0, 3.0], "skala": 2.0,
                        "material": mat, "bewegung": {"typ": "schaukel", "amplitude": 0.2, "tempo": 1.5} }),
            )
            .unwrap();
        let knoten = s["knoten"].as_u64().unwrap();
        assert_eq!(s["name"], json!("Uferkiste"));
        assert_eq!(
            reg.call("project.info", json!({})).unwrap()["knoten"],
            json!(1)
        );
        {
            let d = doc.lock().unwrap();
            let n = d
                .project
                .as_ref()
                .unwrap()
                .scene
                .get(NodeId(knoten as u32))
                .unwrap();
            assert_eq!(n.transform.translation, [1.0, 2.0, 3.0]);
            assert_eq!(n.transform.scale, [2.0, 2.0, 2.0]);
            assert_eq!(
                n.motion,
                Motion::Sway {
                    amp: 0.2,
                    speed: 1.5
                }
            );
            let mat_id = match &n.kind {
                NodeKind::MeshInstance { material, .. } => *material,
                _ => panic!("MeshInstanz erwartet"),
            };
            assert_eq!(mat_id, Some(MaterialId(mat.as_u64().unwrap() as u32)));
        }
        // Bewegen: Ort um, Bewegung aus.
        let b = reg
            .call(
                "scene.bewege",
                json!({ "knoten": knoten, "ort": [5.0, 0.0, 0.0], "bewegung": null }),
            )
            .unwrap();
        assert_eq!(b["ort"], json!([5.0, 0.0, 0.0]));
        assert!(b["bewegung"].is_null());
        // Unsichtbar und zurück.
        reg.call(
            "scene.bewege",
            json!({ "knoten": knoten, "sichtbar": false }),
        )
        .unwrap();
        // Weg damit.
        let e = reg
            .call("scene.despawn", json!({ "knoten": knoten }))
            .unwrap();
        assert_eq!(e["name"], json!("Uferkiste"));
        assert_eq!(
            reg.call("project.info", json!({})).unwrap()["knoten"],
            json!(0)
        );
        assert!(
            abweis(reg.call("scene.despawn", json!({ "knoten": knoten }))).contains("kein Knoten")
        );
        // Namenlos gestreut: der Maschenname leiht dem Knoten seinen.
        let s2 = reg.call("scene.spawn", json!({ "netz": netz })).unwrap();
        assert_eq!(s2["name"], r["netze"][0]["name"]);
        reg.call("scene.despawn", json!({ "knoten": s2["knoten"] }))
            .unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ablehnungen_heben_die_sitzung_nicht_auf() {
        let dir = tmp("abweis");
        let pfad = modell_glb(&dir);
        let (reg, doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Kur" })).unwrap();
        let r = reg
            .call("asset.lade", json!({ "pfad": pfad.display().to_string() }))
            .unwrap();
        let netz = r["netze"][0]["id"].clone();
        let st = fingerprint(&doc);
        // Fremder Schlüssel, fehlende Masche, unbekanntes Netz/Material/Vater.
        assert!(
            abweis(reg.call("scene.spawn", json!({ "netz": netz, "blende": 1 })))
                .contains("unbekannter schlüssel")
        );
        assert!(abweis(reg.call("scene.spawn", json!({}))).contains("netz"));
        assert!(abweis(reg.call("scene.spawn", json!({ "netz": 99 }))).contains("kein Mesh"));
        assert!(
            abweis(reg.call("scene.spawn", json!({ "netz": netz, "material": 77 })))
                .contains("kein Material")
        );
        assert!(
            abweis(reg.call("scene.spawn", json!({ "netz": netz, "vater": 42 })))
                .contains("kein Knoten")
        );
        // Schiefe Zahlenform.
        assert!(
            abweis(reg.call("scene.spawn", json!({ "netz": netz, "ort": [1.0, 2.0] })))
                .contains("drei Zahlen")
        );
        // Bewegungs-Tippfehler.
        assert!(abweis(reg.call(
            "scene.spawn",
            json!({ "netz": netz, "bewegung": {"typ": "wackel"} })
        ))
        .contains("unbekannte bewegung"));
        // Asset-Pfade kennen keinen Ausbruch; Formate nur, was die Kur trägt.
        assert!(
            abweis(reg.call("asset.lade", json!({ "pfad": "../../geheim.glb" }))).contains("..")
        );
        assert!(
            abweis(reg.call("asset.lade", json!({ "pfad": "text.txt" })))
                .contains("unbekanntes format")
        );
        assert_eq!(fingerprint(&doc), st);
        // Bewege ohne jedes Feld: Absage, nicht Stillschweigen.
        assert!(abweis(reg.call("scene.bewege", json!({ "knoten": 0 }))).contains("nichts zu tun"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ohne_projekt_ist_ehrliche_absage() {
        let dir = tmp("leer");
        fs::write(dir.join("x.glb"), b"stub").unwrap();
        let (reg, _doc) = aufbau(&dir);
        let e = abweis(reg.call("asset.lade", json!({ "pfad": "x.glb" })));
        assert!(e.contains("kein Projekt geladen"), "{e}");
        assert!(
            abweis(reg.call("scene.spawn", json!({ "netz": 0 }))).contains("kein Projekt geladen")
        );
        assert!(abweis(reg.call("scene.despawn", json!({ "knoten": 0 })))
            .contains("kein Projekt geladen"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn bild_namen_kollidieren_nicht_im_gleichen_ordner() {
        assert_eq!(bild_pfad_name("stamm", "image_0.png"), "stamm_image_0.png");
        assert_ne!(
            bild_pfad_name("stamm", "image_0.png"),
            bild_pfad_name("baum", "image_0.png"),
            "zwei Modelle im selben Ordner duerfen nie dasselbe Bild schreiben"
        );
    }

    #[test]
    fn kur_tuer_legt_die_vorlage_gefiltert_ins_blatt() {
        let dir = tmp("kur");
        fs::create_dir_all(dir.join("kur")).unwrap();
        fs::copy(modell_glb(&dir), dir.join("kur/klotz.glb")).unwrap();
        fs::copy(modell_glb(&dir), dir.join("kur/kugel.glb")).unwrap();
        fs::write(
            dir.join("kur/aue.json"),
            r#"{"name": "Aue",
              "modelle": {
                "klotz": {"pfad": "kur/klotz.glb"},
                "kugel": {"pfad": "kur/kugel.glb", "skala": 0.5}
              },
              "instanzen": [
                {"modell": "klotz", "ort": [10.0, 0.0, 0.0], "ab_ziel": "web"},
                {"modell": "kugel", "ort": [20.0, 0.0, 5.0], "ab_ziel": "desktop"},
                {"modell": "klotz", "ort": [30.0, 0.0, 0.0]}
              ]}"#,
        )
        .unwrap();
        // web (640 m): die desktop-Instanz fehlt, zwei bleiben.
        let (reg, _doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Aue", "ziel": "web" }))
            .unwrap();
        let r = reg
            .call("vorlage.kur", json!({ "pfad": "kur/aue.json" }))
            .unwrap();
        assert_eq!(r["instanzen"]["gebaut"], json!(2));
        assert_eq!(r["instanzen"]["uebersprungen"][0]["index"], json!(1));
        assert!(r["instanzen"]["uebersprungen"][0]["grund"]
            .as_str()
            .unwrap()
            .contains("budget"));
        assert_eq!(
            reg.call("project.info", json!({})).unwrap()["knoten"],
            json!(2)
        );
        // desktop (3600 m): alle drei.
        let (reg2, doc2) = aufbau(&dir);
        reg2.call("project.new", json!({ "name": "Aue", "ziel": "desktop" }))
            .unwrap();
        let r2 = reg2
            .call("vorlage.kur", json!({ "pfad": "kur/aue.json" }))
            .unwrap();
        assert_eq!(r2["instanzen"]["gebaut"], json!(3));
        assert_eq!(
            reg2.call("project.info", json!({})).unwrap()["knoten"],
            json!(3)
        );
        // Determinismus: derselbe Bau zweimal (neues Blatt) = gleiches Blatt.
        let (reg3, doc3) = aufbau(&dir);
        reg3.call("project.new", json!({ "name": "Aue", "ziel": "desktop" }))
            .unwrap();
        reg3.call("vorlage.kur", json!({ "pfad": "kur/aue.json" }))
            .unwrap();
        let d2 = doc2.lock().unwrap();
        let d3 = doc3.lock().unwrap();
        assert_eq!(
            d2.project.as_ref().unwrap().fingerprint(),
            d3.project.as_ref().unwrap().fingerprint(),
            "gleiche Kur, gleiches Blatt"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn auf_boden_stellt_die_instanz_aufs_relief() {
        let dir = tmp("boden");
        let (reg, _doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Wiese" })).unwrap();
        // Eigene Masche her (klotz ohne Bild nuetzt hier nichts — Zahl egal).
        let pfad = modell_glb(&dir);
        let l = reg
            .call("asset.lade", json!({ "pfad": "klotz.glb" }))
            .unwrap();
        let netz = l["netze"][0]["id"].as_u64().unwrap();
        let _ = pfad;
        // Same 0: unbekanntes Feld — die Hoehe ist der reine Kern.
        re_world::relief::setze_weltgleich(0);
        let s = reg
            .call(
                "scene.spawn",
                json!({ "netz": netz, "ort": [120.0, 1.5, -80.0], "auf_boden": true }),
            )
            .unwrap();
        let erw = re_world::relief::hoehe(120.0, -80.0) as f32 + 1.5;
        assert!(
            (s["ort"][1].as_f64().unwrap() as f32 - erw).abs() < 1e-3,
            "Y sitzt auf dem Relief: {} vs {}",
            s["ort"][1],
            erw
        );
        // Mit Gleichklang wandert der Boden mit dem Feld — Y bleibt Abstand.
        re_world::relief::setze_weltgleich(7);
        let s7 = reg
            .call(
                "scene.spawn",
                json!({ "netz": netz, "ort": [120.0, 0.0, -80.0], "auf_boden": true }),
            )
            .unwrap();
        let erw7 = re_world::relief::hoehe(120.0, -80.0) as f32;
        assert!((s7["ort"][1].as_f64().unwrap() as f32 - erw7).abs() < 1e-3);
        assert_ne!(
            s["ort"][1].as_f64().unwrap() as f32 - 1.5,
            erw7,
            "der Same verschiebt wirklich"
        );
        re_world::relief::setze_weltgleich(0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn material_umweg_dedup_und_feldgleichheit() {
        let dir = tmp("material");
        let (reg, doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Stoffkammer" }))
            .unwrap();
        // Ein Material von Hand in die Bibliothek legen (Referenz).
        let referenz = {
            let mut d = doc.lock().unwrap_or_else(|e| e.into_inner());
            let p = d.project.as_mut().unwrap();
            let m = Material::colored("Teststoff", [0.8, 0.2, 0.1, 1.0]);
            let id = p.library.add_material(m);
            id.0
        };
        // Raus ...
        let aus = reg
            .call(
                "material.export",
                json!({ "material": referenz, "pfad": "teststoff.json" }),
            )
            .unwrap();
        assert_eq!(aus["name"], json!("Teststoff"));
        // ... und wieder herein: neue Nummer, gleiches Feld für Feld.
        let ein = reg
            .call("material.import", json!({ "pfad": "teststoff.json" }))
            .unwrap();
        assert_eq!(ein["wiederholung"], json!(false));
        assert_ne!(ein["material"], json!(referenz));
        assert_eq!(ein["name"], json!("Teststoff"));
        // Drittes Mal: derselbe Stempel -> dieselbe Nummer, keine Kopie.
        let nochmal = reg
            .call("material.import", json!({ "pfad": "teststoff.json" }))
            .unwrap();
        assert_eq!(nochmal["wiederholung"], json!(true));
        assert_eq!(nochmal["material"], ein["material"]);
        // Abgelehnt: fremde Endung und Zahl statt Objekt.
        fs::write(dir.join("falsch.txt"), b"{}").unwrap();
        assert!(
            abweis(reg.call("material.import", json!({ "pfad": "falsch.txt" })))
                .contains("Engine-JSON")
        );
        fs::write(dir.join("keins.json"), b"42").unwrap();
        assert!(
            abweis(reg.call("material.import", json!({ "pfad": "keins.json" }))).contains("parsen")
        );
        // Export eines nicht vorhandenen Materials hebt nichts auf.
        assert!(abweis(reg.call(
            "material.export",
            json!({ "material": 99, "pfad": "x.json" })
        ))
        .contains("kein Material"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kur_weist_fehler_vor_dem_ersten_griff_ab() {
        let dir = tmp("kurab");
        fs::create_dir_all(dir.join("kur")).unwrap();
        fs::copy(modell_glb(&dir), dir.join("kur/klotz.glb")).unwrap();
        let (reg, doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Aue" })).unwrap();
        let st = fingerprint(&doc);
        // Fehlende Modell-Datei: Absage, ehe das Blatt gerührt wird.
        fs::write(
            dir.join("kur/irr.json"),
            r#"{"modelle": {"klotz": {"pfad": "kur/fehit.glb"}},
               "instanzen": [{"modell": "klotz", "ort": [0.0, 0.0, 0.0]}]}"#,
        )
        .unwrap();
        assert!(
            abweis(reg.call("vorlage.kur", json!({ "pfad": "kur/irr.json" })))
                .contains("fehit.glb")
        );
        // Fremder Schlüssel im Manifest.
        fs::write(
            dir.join("kur/fremd.json"),
            r#"{"modelle": {"klotz": {"pfad": "kur/klotz.glb"}},
               "instanzen": [], "zauber": 1}"#,
        )
        .unwrap();
        assert!(
            abweis(reg.call("vorlage.kur", json!({ "pfad": "kur/fremd.json" })))
                .contains("unbekannter schlüssel")
        );
        // Instanz zeigt auf ein fremdes Modell.
        fs::write(
            dir.join("kur/verrutscht.json"),
            r#"{"modelle": {"klotz": {"pfad": "kur/klotz.glb"}},
               "instanzen": [{"modell": "geist", "ort": [0.0, 0.0, 0.0]}]}"#,
        )
        .unwrap();
        assert!(
            abweis(reg.call("vorlage.kur", json!({ "pfad": "kur/verrutscht.json" })))
                .contains("kein Modell")
        );
        assert_eq!(fingerprint(&doc), st, "nichts geändert");
        let _ = fs::remove_dir_all(&dir);
    }

    // ── Kiste 9: Prop-Kit — Grundformen und Komposition durch Türen ────────

    #[test]
    fn grundform_tuer_baut_neun_arten_und_stellt_sie() {
        let dir = tmp("grundform");
        let (reg, doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Baukasten" }))
            .unwrap();
        for art in [
            "box", "sphere", "cylinder", "cone", "capsule", "torus", "plane", "rect", "circle",
        ] {
            let r = reg
                .call(
                    "scene.grundform",
                    json!({ "art": art, "masse": 0.8, "masse_b": 1.4 }),
                )
                .unwrap();
            assert_eq!(r["ok"], json!(true), "{art}");
            let netz = r["netz"].as_u64().expect("netz-Nummer");
            let knoten = r["knoten"].as_u64().expect("knoten-Nummer");
            // Der knotenname leiht sich die Art — wie scene.spawn den
            // Maschnennamen leiht.
            assert_eq!(r["name"], json!(art), "{art}: Knotenname");
            let d = doc.lock().unwrap();
            let p = d.project.as_ref().unwrap();
            let masche = p
                .library
                .meshes
                .get(&MeshId(netz as u32))
                .expect("Mesh in Bibliothek");
            assert_eq!(masche.name, art, "Meshname nach der Art");
            assert!(!masche.positions.is_empty(), "{art} ohne Vertexe");
            assert!(masche.normals.is_some(), "{art} ohne Normalen");
            match &p
                .scene
                .get(NodeId(knoten as u32))
                .expect("Knoten im Blatt")
                .kind
            {
                NodeKind::MeshInstance { mesh, .. } => assert_eq!(mesh.0, netz as u32),
                _ => panic!("kein MeshInstance-Knoten"),
            }
            drop(d);
        }
        assert_eq!(
            reg.call("project.info", json!({})).unwrap()["knoten"],
            json!(9)
        );
        // Aliasse gelten auch der Tür: cube ist Box, disc ist Kreis.
        for (alias, kanonisch) in [("cube", "box"), ("disc", "circle"), ("rectangle", "rect")] {
            let r = reg
                .call("scene.grundform", json!({ "art": alias }))
                .unwrap();
            let d = doc.lock().unwrap();
            let p = d.project.as_ref().unwrap();
            let masche = p
                .library
                .meshes
                .get(&MeshId(r["netz"].as_u64().unwrap() as u32))
                .unwrap();
            assert_eq!(masche.name, kanonisch, "Alias {alias}");
            drop(d);
        }
        // Auf den Boden gestellt: Y wird Abstand über der Relief-Fläche —
        // exakt dieselbe Bodenregel wie bei scene.spawn.
        let ort = [10.0f64, 5.0, 10.0];
        let r = reg
            .call(
                "scene.grundform",
                json!({ "art": "cylinder", "masse": 0.3, "masse_b": 1.5, "ort": ort, "auf_boden": true }),
            )
            .unwrap();
        let grund = re_world::relief::hoehe(10.0, 10.0) as f32;
        assert!(
            (r["ort"][1].as_f64().unwrap() as f32 - (5.0 + grund)).abs() < 1e-4,
            "auf_boden muss dasselbe Relief heben wie scene.spawn"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn kompose_backt_und_vereinigt_teile() {
        let dir = tmp("kompose");
        let (reg, doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Schmiede" }))
            .unwrap();
        // Zwei Säulen aus dem Baukasten: eine steht, eine wird gehoben
        // und verdoppelt — der Back-Transform muss vor dem Verbund
        // in den Vertexen stecken.
        let sockel = reg
            .call(
                "scene.grundform",
                json!({ "art": "box", "masse": 0.5, "masse_b": 0.5 }),
            )
            .unwrap();
        let sul = reg
            .call(
                "scene.grundform",
                json!({ "art": "cylinder", "masse": 0.2, "masse_b": 2.0, "segmente": 8 }),
            )
            .unwrap();
        let r = reg
            .call(
                "netz.kompose",
                json!({
                    "name": "Denkmal",
                    "teile": [
                        { "netz": sockel["netz"] },
                        { "netz": sul["netz"], "ort": [0.0, 1.0, 0.0], "skala": 2.0 }
                    ]
                }),
            )
            .unwrap();
        assert_eq!(r["teile"], json!(2));
        let netz = r["netz"].as_u64().unwrap() as u32;
        let d = doc.lock().unwrap();
        let p = d.project.as_ref().unwrap();
        let sockel_m = p
            .library
            .meshes
            .get(&MeshId(sockel["netz"].as_u64().unwrap() as u32))
            .unwrap();
        let sul_m = p
            .library
            .meshes
            .get(&MeshId(sul["netz"].as_u64().unwrap() as u32))
            .unwrap();
        assert_eq!(
            r["positionen"].as_u64().unwrap() as usize,
            sockel_m.positions.len() + sul_m.positions.len(),
            "Verbund zählt alle Vertexen"
        );
        let verbund = p.library.meshes.get(&MeshId(netz)).unwrap();
        assert_eq!(verbund.name, "Denkmal");
        assert!(verbund.normals.is_some(), "Normalen neu gerechnet");
        // Der Zylinder (Halbe Höhe 1.0) bei ort y=1 und skala 2: er
        // überspannt y von 0 bis 2 — der Verbund ragt bis ~2.
        let (lo, hi) = verbund.aabb();
        assert!(lo[1] <= 0.01 && hi[1] >= 1.9, "Back-Höhe {lo:?}..{hi:?}");
        drop(d);
        // Und der fertige Prop ist spawnbar wie jedes geladene Netz.
        let s = reg
            .call(
                "scene.spawn",
                json!({ "netz": netz, "ort": [3.0, 0.0, 0.0] }),
            )
            .unwrap();
        assert_eq!(s["ok"], json!(true));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn baukasten_tueren_wehren_ehrlich_und_hinterlassen_nichts() {
        let dir = tmp("baukasten-abweis");
        let (reg, doc) = aufbau(&dir);
        reg.call("project.new", json!({ "name": "Waage" })).unwrap();
        let st = fingerprint(&doc);
        // scene.grundform: fehlende/unbekannte Art, krumme Zahlen,
        // fremde Schlüssel.
        assert!(abweis(reg.call("scene.grundform", json!({}))).contains("'art'"));
        assert!(
            abweis(reg.call("scene.grundform", json!({ "art": "pyramide" })))
                .contains("unbekannte grundform")
        );
        assert!(
            abweis(reg.call("scene.grundform", json!({ "art": "box", "masse": "dick" })))
                .contains("erwartet eine Zahl")
        );
        assert!(
            abweis(reg.call("scene.grundform", json!({ "art": "box", "masse": 0 })))
                .contains("endliche Zahl")
        );
        assert!(
            abweis(reg.call("scene.grundform", json!({ "art": "box", "segmente": 2 })))
                .contains("segmente")
        );
        assert!(
            abweis(reg.call("scene.grundform", json!({ "art": "box", "blende": 1 })))
                .contains("unbekannter schlüssel")
        );
        // Ein abgelehnter Ruf darf kein verwaistes Mesh hinterlassen —
        // die Bibliothek bleibt beim unveränderten Fingerabdruck.
        assert!(
            abweis(reg.call("scene.grundform", json!({ "art": "box", "material": 77 })))
                .contains("kein Material")
        );
        assert!(
            abweis(reg.call("scene.grundform", json!({ "art": "box", "vater": 42 })))
                .contains("kein Knoten")
        );
        assert_eq!(
            fingerprint(&doc),
            st,
            "abgelehnte Grundform-Rufe ändern nichts"
        );
        // netz.kompose: Form der Teile-Liste und fremde Netze.
        assert!(abweis(reg.call("netz.kompose", json!({}))).contains("'teile'"));
        assert!(abweis(reg.call("netz.kompose", json!({ "teile": [] }))).contains("ein Teil"));
        assert!(abweis(reg.call(
            "netz.kompose",
            json!({ "teile": [{ "netz": 1, "blende": 2 }] })
        ))
        .contains("unbekannter schlüssel"));
        assert!(
            abweis(reg.call("netz.kompose", json!({ "teile": [{ "netz": 99 }] })))
                .contains("kein Mesh")
        );
        assert_eq!(
            fingerprint(&doc),
            st,
            "abgelehnte Kompositions-Rufe ändern nichts"
        );
        // Ein gelungener Ruf dagegen bewegt das Blatt.
        reg.call("scene.grundform", json!({ "art": "sphere" }))
            .unwrap();
        assert_ne!(fingerprint(&doc), st);
        let _ = fs::remove_dir_all(&dir);
    }

    /// Kiste 11: Der Quickstart-Pfad des Handbuchs
    /// (`docs/handbook/{en,de}/src/quickstart.md`) ist eine Ruf-Liste —
    /// dieser Test spielt sie Tür für Tür wörtlich nach. Kapitel und
    /// Test teilen dieselbe Folge; drum kann die Liste nicht von der
    /// Wirklichkeit abdriften.
    #[test]
    fn quickstart_kur_laeuft_tuer_fuer_tuer() {
        re_world::relief::setze_weltgleich(0);
        let dir = tmp("quickstart");
        let (reg, doc) = aufbau(&dir);
        // 1) project.start — die ganze Startwelt in einem Ruf.
        let start = reg
            .call(
                "project.start",
                json!({ "ziel": "desktop", "name": "Spielwiese", "samen": 7 }),
            )
            .unwrap();
        assert_eq!(start["elemente"].as_array().unwrap().len(), 6, "Ensemble");
        // 2) Sendemast — Bodenregel prüfen: y wird Abstand über Relief.
        let mast = reg
            .call(
                "scene.grundform",
                json!({ "art": "capsule", "masse": 0.4, "masse_b": 1.8,
                        "ort": [-40.0, 0.0, 30.0], "auf_boden": true,
                        "name": "Sendemast" }),
            )
            .unwrap();
        let grund = re_world::relief::hoehe(-40.0, 30.0) as f32;
        assert!(
            (mast["ort"][1].as_f64().unwrap() as f32 - grund).abs() < 1e-4,
            "auf_boden hebt auf dieselbe Relief-Fläche wie die Maus-Zeile"
        );
        // 3) Zwei Denkmal-Teile — jede Grundform baut UND stellt.
        let sockel = reg
            .call(
                "scene.grundform",
                json!({ "art": "box", "masse": 1.2, "masse_b": 0.6,
                        "ort": [-30.0, 0.0, -20.0], "auf_boden": true }),
            )
            .unwrap();
        let spitze = reg
            .call(
                "scene.grundform",
                json!({ "art": "cone", "masse": 0.5, "masse_b": 1.6 }),
            )
            .unwrap();
        // 4) netz.kompose — der Verbund hält alle Vertexen beider Teile.
        let denkmal = reg
            .call(
                "netz.kompose",
                json!({ "name": "Denkmal", "teile": [
                    { "netz": sockel["netz"] },
                    { "netz": spitze["netz"], "ort": [0.0, 0.9, 0.0] }
                ] }),
            )
            .unwrap();
        let d = doc.lock().unwrap();
        let p = d.project.as_ref().unwrap();
        let n_teile = p
            .library
            .meshes
            .get(&MeshId(sockel["netz"].as_u64().unwrap() as u32))
            .unwrap()
            .positions
            .len()
            + p.library
                .meshes
                .get(&MeshId(spitze["netz"].as_u64().unwrap() as u32))
                .unwrap()
                .positions
                .len();
        assert_eq!(denkmal["positionen"].as_u64().unwrap() as usize, n_teile);
        drop(d);
        // 5) Denkmal stellen, speichern, wieder laden — der Pfad endet
        //    in einer Workspace-festen Datei, die dasselbe Blatt trägt.
        reg.call(
            "scene.spawn",
            json!({ "netz": denkmal["netz"], "ort": [-35.0, 0.0, -22.0],
                    "auf_boden": true }),
        )
        .unwrap();
        // 6) Die ehrliche Arithmetik des Kapitels: 6 Ensemble + 3
        //    Grundformen + 1 Denkmal = 10 Knoten.
        assert_eq!(
            reg.call("project.info", json!({})).unwrap()["knoten"],
            json!(10)
        );
        let save = reg
            .call("project.save", json!({ "path": "spielwiese.wbproj" }))
            .unwrap();
        let pfad = save["pfad"].as_str().unwrap().to_string();
        assert!(std::path::Path::new(&pfad).exists(), "Speicherung: {pfad}");
        assert!(!doc.lock().unwrap().dirty, "Speichern wischt die Schuld");
        reg.call("project.load", json!({ "path": "spielwiese.wbproj" }))
            .unwrap();
        assert_eq!(
            reg.call("project.info", json!({})).unwrap()["knoten"],
            json!(10),
            "die Datei trägt dasselbe Blatt"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
