//! Material-Bibliothek-Entwuerfe (M16 Kiste 5-Vorlauf): fuenf Graphen —
//! Holz, Metall, Glas, Wasser, nasser Stein — gebaut durch dieselben
//! `material.*`-Tueren, die auch die Agentin nutzt.
//!
//! Der Test ist `#[ignore]`-markiert: er schreibt Entwuerfe (JSON +
//! GPU-Swatch-PNG) in den Ordner, den die Umgebungsvariable
//! `MATERIALBIB` nennt, und dient der Sichtpruefung durch den Autor —
//! Kuratierung per Auge, nicht per Behauptung.
//!
//!   MATERIALBIB=/pfad/ordner cargo test -p re-editor \
//!       --test materialbib_entwuerfe -- --ignored

use re_core::material::Material;
use re_core::mesh::Mesh;
use re_editor::material::{MaterialDoc, Reliefblatt};
use re_editor::EditorContext;
use re_render::{Camera, DrawBatch, GfxBackend};
use re_wgpu::WgpuBackend;
use serde_json::json;

const SIZE: u32 = 128;

/// Plaette in der XY-Ebene, Normal +z — wie in den Paritaets-Beweisen.
fn placette() -> Mesh {
    Mesh {
        name: "plaette".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
        ],
        normals: Some(vec![[0.0, 0.0, 1.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

fn cam_front() -> Camera {
    let mut c = Camera::orthographic(
        glam::Vec3::new(0.5, 0.5, 5.0),
        glam::Vec3::new(0.5, 0.5, 0.0),
        glam::Vec3::Y,
        2.0,
        1.0,
    );
    c.clear_color = [0.05, 0.06, 0.08, 1.0];
    c
}

fn scenen_material() -> Material {
    Material {
        name: String::new(),
        base_color: [0.72, 0.72, 0.75, 1.0],
        metallic: 0.0,
        roughness: 0.7,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: None,
        normal_texture_id: None,
    }
}

/// Das Rampen-Blatt fuer die Szenen-Proben: Hoehen 0..14 m entlang x
/// (Schritt 0,25 m, Zeile 0), Steigung rund 8 m/m. Der nasse Streifen
/// faellt bei Kante 8 m auf die linke Haelfte der Plaette.
fn rampen_blatt() -> Reliefblatt {
    let mut werte = vec![14.0f32; 64];
    for (ix, slot) in werte.iter_mut().take(8).enumerate() {
        *slot = ix as f32 * 2.0;
    }
    Reliefblatt {
        origin: [0.0, 0.0],
        step: 0.25,
        seite: 8,
        werte,
    }
}

// ── Tür-Sprache ─────────────────────────────────────────────────────────

fn knoten(ctx: &EditorContext, args: serde_json::Value) -> u64 {
    ctx.call("material.node.add", args).expect("knoten")["knoten_id"]
        .as_u64()
        .expect("id")
}

fn farbe_knoten(ctx: &EditorContext, f: [f32; 4]) -> u64 {
    knoten(ctx, json!({ "art": "farbe", "farbe": f }))
}

/// Ein grau-Farb-Knoten (alle Farb-Kanaele gleich) — Vorrat fuer die
/// Rauheits-Zapfstellen (Kanal 0 holt die Zahl zurueck).
fn grau_knoten(ctx: &EditorContext, g: f32) -> u64 {
    farbe_knoten(ctx, [g, g, g, 1.0])
}

fn zahl_knoten(ctx: &EditorContext, v: f32) -> u64 {
    knoten(ctx, json!({ "art": "zahl", "wert": v }))
}

fn eingang_knoten(ctx: &EditorContext, quelle: &str) -> u64 {
    knoten(ctx, json!({ "art": "eingang", "quelle": quelle }))
}

fn band_knoten(ctx: &EditorContext, wert: u64, kante: f32, breite: f32) -> u64 {
    let id = knoten(
        ctx,
        json!({ "art": "band", "kante": kante, "breite": breite }),
    );
    link(ctx, id, "wert", wert);
    id
}

fn kanal_knoten(ctx: &EditorContext, a: u64, k: u64) -> u64 {
    let id = knoten(ctx, json!({ "art": "kanal", "kanal": k }));
    link(ctx, id, "a", a);
    id
}

fn mischung_knoten(ctx: &EditorContext, a: u64, b: u64, alpha: u64) -> u64 {
    let id = knoten(ctx, json!({ "art": "mischung" }));
    link(ctx, id, "a", a);
    link(ctx, id, "b", b);
    link(ctx, id, "alpha", alpha);
    id
}

fn link(ctx: &EditorContext, ziel: u64, eingang: &str, quelle: u64) {
    ctx.call(
        "material.link",
        json!({ "knoten": ziel, "eingang": eingang, "quelle": quelle }),
    )
    .expect("link");
}

fn ausgang(ctx: &EditorContext, kanal: &str, id: u64) {
    ctx.call("material.out", json!({ "kanal": kanal, "knoten": id }))
        .expect("ausgang");
}

/// Pruefen und abbrechen: jeder Entwurf muss gueltig sein.
fn pruefe(ctx: &EditorContext, name: &str) {
    let v = ctx.call("material.validate", json!({})).unwrap();
    assert_eq!(v["ok"], json!(true), "{name}: {v}");
}

// ── Auslage ─────────────────────────────────────────────────────────────

/// Dokument-Stand als JSON schreiben (serde am geteilten Dokument —
/// dasselbe Blatt, das `material.load` wieder liest).
fn dokument_json(ctx: &EditorContext, pfad: &std::path::Path) {
    let doc: MaterialDoc = ctx.material.lock().expect("Sperre").clone();
    let text = serde_json::to_string_pretty(&doc).expect("json");
    std::fs::write(pfad, text).expect("json schreiben");
}

/// Ein Swatch: Plaette vorn, Graph (und Blatt) gebunden, PNG geerntet.
fn swatch(ctx: &EditorContext, pfad: &std::path::Path, blatt: Option<&Reliefblatt>) {
    let kompilat = ctx.call("material.compile", json!({})).expect("kompiliert")["wgsl"]
        .as_str()
        .expect("wgsl")
        .to_string();
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    if let Some(b) = blatt {
        be.bind_relief(b.origin, b.step, b.seite, &b.werte)
            .expect("rampen-blatt");
    }
    be.bind_material_graph(Some(&kompilat));
    let mesh = placette();
    let mat = scenen_material();
    let batches = vec![DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
    }];
    be.render(&cam_front(), &batches).expect("render");
    let (w, h, img) = be.readback_rgba().expect("readback");
    let bild = image::RgbaImage::from_raw(w, h, img).expect("bildform");
    bild.save(pfad).expect("png schreiben");
}

#[test]
#[ignore = "schreibt Entwuerfe in den MATERIALBIB-Ordner (Sichtpruefung)"]
fn bibliothek_entwuerfe_durch_die_tueren() {
    let aus = std::path::PathBuf::from(
        std::env::var("MATERIALBIB").expect("MATERIALBIB-Zielordner setzen"),
    );
    std::fs::create_dir_all(&aus).expect("ordner");
    let ctx = EditorContext::new(glam::Vec3::ZERO);
    let rampen = rampen_blatt();

    // ── 1 · Holz: Brettnaht und Ader aus dem uv-Band ────────────────────
    ctx.call("material.new", json!({})).unwrap();
    let uv = eingang_knoten(&ctx, "uv");
    let u = kanal_knoten(&ctx, uv, 0);
    let naht = band_knoten(&ctx, u, 0.5, 0.18);
    let ast = band_knoten(&ctx, u, 0.22, 0.05);
    let hell = farbe_knoten(&ctx, [0.62, 0.44, 0.26, 1.0]);
    let dunkel = farbe_knoten(&ctx, [0.30, 0.19, 0.10, 1.0]);
    let grund = mischung_knoten(&ctx, hell, dunkel, naht);
    let basis = mischung_knoten(&ctx, grund, dunkel, ast);
    ausgang(&ctx, "basis", basis);
    let rauh = zahl_knoten(&ctx, 0.62);
    ausgang(&ctx, "rauh", rauh);
    pruefe(&ctx, "holz");
    dokument_json(&ctx, &aus.join("holz.json"));
    swatch(&ctx, &aus.join("holz.png"), None);

    // ── 2 · Metall: poliertes Blech, an Haengen schleifend rau ──────────
    ctx.call("material.new", json!({})).unwrap();
    let steil = eingang_knoten(&ctx, "steigung");
    // Auf der Rampe (Steigung ~8) laeuft das Band von 2 bis 10 — die
    // Rauheit steigt nach rechts, das Blech verliert polierten Glanz.
    let schleif = band_knoten(&ctx, steil, 2.0, 8.0);
    let silber = farbe_knoten(&ctx, [0.85, 0.86, 0.90, 1.0]);
    ausgang(&ctx, "basis", silber);
    let metall = zahl_knoten(&ctx, 1.0);
    ausgang(&ctx, "metallisch", metall);
    let rauh_glatt = grau_knoten(&ctx, 0.18);
    let rauh_matt = grau_knoten(&ctx, 0.55);
    let rauh_mischung = mischung_knoten(&ctx, rauh_glatt, rauh_matt, schleif);
    let rauh = kanal_knoten(&ctx, rauh_mischung, 0);
    ausgang(&ctx, "rauh", rauh);
    pruefe(&ctx, "metall");
    dokument_json(&ctx, &aus.join("metall.json"));
    swatch(&ctx, &aus.join("metall.png"), Some(&rampen));

    // ── 3 · Glas: kaltes Licht, spiegelglatte Rauheit ───────────────────
    ctx.call("material.new", json!({})).unwrap();
    let glas = farbe_knoten(&ctx, [0.55, 0.75, 0.85, 1.0]);
    ausgang(&ctx, "basis", glas);
    let rauh = zahl_knoten(&ctx, 0.05);
    ausgang(&ctx, "rauh", rauh);
    let schimmer = farbe_knoten(&ctx, [0.05, 0.08, 0.10, 1.0]);
    ausgang(&ctx, "emissiv", schimmer);
    pruefe(&ctx, "glas");
    dokument_json(&ctx, &aus.join("glas.json"));
    swatch(&ctx, &aus.join("glas.png"), None);

    // ── 4 · Wasser: tiefblau, Schaum an haengen ─────────────────────────
    ctx.call("material.new", json!({})).unwrap();
    let steil = eingang_knoten(&ctx, "steigung");
    let schaumband = band_knoten(&ctx, steil, 6.0, 3.0);
    let tief = farbe_knoten(&ctx, [0.04, 0.16, 0.30, 1.0]);
    let hell = farbe_knoten(&ctx, [0.55, 0.78, 0.82, 1.0]);
    let basis = mischung_knoten(&ctx, tief, hell, schaumband);
    ausgang(&ctx, "basis", basis);
    let rauh = zahl_knoten(&ctx, 0.08);
    ausgang(&ctx, "rauh", rauh);
    pruefe(&ctx, "wasser");
    dokument_json(&ctx, &aus.join("wasser.json"));
    swatch(&ctx, &aus.join("wasser.png"), Some(&rampen));

    // ── 5 · Nasser Stein: dunkel und glatt unter der Wasserlinie ────────
    ctx.call("material.new", json!({})).unwrap();
    let hoehe = eingang_knoten(&ctx, "hoehe");
    // Das Band zaehlt ab Kante 8 m nach oben — unterhalb liegt die
    // a-Seite der Mischung: unten nass-dunkel-glatt, oben trocken-matt.
    let nass = band_knoten(&ctx, hoehe, 8.0, 4.0);
    let stein_nass = farbe_knoten(&ctx, [0.10, 0.11, 0.13, 1.0]);
    let stein_trocken = farbe_knoten(&ctx, [0.46, 0.46, 0.48, 1.0]);
    let basis = mischung_knoten(&ctx, stein_nass, stein_trocken, nass);
    ausgang(&ctx, "basis", basis);
    let glatt = grau_knoten(&ctx, 0.15);
    let matt = grau_knoten(&ctx, 0.85);
    let rauh_mischung = mischung_knoten(&ctx, glatt, matt, nass);
    let rauh = kanal_knoten(&ctx, rauh_mischung, 0);
    ausgang(&ctx, "rauh", rauh);
    pruefe(&ctx, "nasser stein");
    dokument_json(&ctx, &aus.join("nasser-stein.json"));
    swatch(&ctx, &aus.join("nasser-stein.png"), Some(&rampen));

    eprintln!("entwuerfe geschrieben nach {}", aus.display());
}
