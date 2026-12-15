//! Material-Bibliothek-Entwuerfe (M16 Kisten 5/6): sechs Materialien
//! — Holz, Metall, Glas, Wasser, nasser Stein, Boden — gebaut durch
//! dieselben `material.*`-Tueren, die auch die Agentin nutzt.
//!
//! Holz, Metall und nasser Stein sind echte Albedo-Materialien: kuratierte
//! Musterkarten (ComfyUI-Entwuerfe, randgeglaettet — Naht 0 gemessen mit den
//! Werkzeugen unter `.share/references/materialbib/werkzeuge`) im
//! Unterordner `karten/` des
//! MATERIALBIB-Ordners (`holz.png`, `metall.png`, `nasser-stein.png`)
//! tappt der echte Batch-Pfad — dieselbe `albedo_texture_id`-Bindung,
//! die auch dem Fenster Texturen gibt — und `fs_graph` multipliziert sie
//! kachelnd ueber die Graph-Basis. Wasser traegt seine Karte anders:
//! die Basis ist ein Tiefblau-Ton (Farbe entsteht durch Tiefe, nicht durch
//! Albedo), die Caustics-Karte (`wasser.png`) zapft ein `textur`-Knoten
//! als Emissive-Gluhen. Glas ist gar kein Karten-Material — kalter Ton,
//! spiegelglatte Rauheit, ein Hauch Emissive; eine Musterkarte haette
//! dort nichts zu suchen. Der Graph liefert bei Metall/Stein zusaetzlich
//! die Szenen-Kopplung (Band aus hoehe/steigung) und die Rauheit; deshalb
//! ist jeder Entwurf auch ohne Abtastvorlage CPU-auswertbar (Typpruefung
//! und Kompilat brauchen sie nie). Fuer die drei Albedo-Karten und die
//! Wasser-Karte schreibt der test je eine `kontrolle-*.png` als
//! 2×2-Kachel — daran sieht das Auge, ob die Naht haelt.
//!
//! Der Boden (Kiste 6) ist der Splat-Pfad: statt einer Batch-Karte
//! haengt sein Karten-Set (`gras.png`, `fels.png`) am Viewport
//! (`bind_splats`), der Graph zerlegt die Weltlage mit `kachelung` in
//! Meter-Kacheln und legt mit `schicht` an haengen die Fels-Schicht
//! ueber die Gras-Schicht (Band aus steigung). Er laeuft nur, wenn
//! beide Karten im Ordner liegen — ohne Mustergrund kein Entwurf.
//!
//! Die beständige Auslage der Karten und Entwürfe liegt unter
//! `.share/references/materialbib` — `MATERIALBIB` darf direkt
//! darauf zeigen.
//!
//! Der Test ist `#[ignore]`-markiert: er schreibt Entwuerfe (JSON +
//! GPU-Swatch-PNG + Kachel-Kontrolle) in den Ordner, den die
//! Umgebungsvariable `MATERIALBIB` nennt, und dient der Sichtpruefung
//! durch den Autor — Kuratierung per Auge, nicht per Behauptung.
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

const SIZE: u32 = 512;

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

/// Plaette in der Welt-xz-Ebene, 4 m × 4 m, Normal +y — der Grundriss
/// eines Terrain-Stuecks. Nur so sind die Welt-Proben des Splat-Pfads
/// (kachelung zaehlt x und z, das Relief blättert nach x) beide echt:
/// die Vorder-Seiten-Plaette haette ein welt.z konstant 0 und ersaehe
/// nichts als eine Texturzeile.
fn placette_boden() -> Mesh {
    Mesh {
        name: "bodenplaette".into(),
        positions: vec![
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 0.0, 4.0],
            [0.0, 0.0, 4.0],
        ],
        normals: Some(vec![[0.0, 1.0, 0.0]; 4]),
        uvs: Some(vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        indices: Some(vec![0, 1, 2, 0, 2, 3]),
        ..Default::default()
    }
}

fn cam_top() -> Camera {
    let mut c = Camera::orthographic(
        glam::Vec3::new(2.0, 5.0, 2.0),
        glam::Vec3::new(2.0, 0.0, 2.0),
        glam::Vec3::Z,
        4.4,
        1.0,
    );
    c.clear_color = [0.05, 0.06, 0.08, 1.0];
    c
}

/// Das Haengungs-Blatt fuer den Splat-Swatch: eine Kante, die ueber
/// 4 m nach x auslaeuft — links flach (Steigung 0, Gras), rechts steil
/// (Steigung ueber 1, Fels), der Uebergang fegt durchs Band um 0.6.
/// Zeilenweise gleich, damit die Kante im Grundriss gerade faellt.
fn haengungs_blatt() -> Reliefblatt {
    // (h[ix+1] - h[ix-1]) / (2 * 0.5 m) ist die Steigung der Spalte.
    let rand = [0.0, 0.0, 0.05, 0.25, 0.7, 1.5, 2.8, 4.5];
    let mut werte = Vec::with_capacity(64);
    for _ in 0..8 {
        werte.extend_from_slice(&rand);
    }
    Reliefblatt {
        origin: [0.0, 0.0],
        step: 0.5,
        seite: 8,
        werte,
    }
}

/// Material mit Musterkarte (oder ohne — Glas braucht keine): dieselbe
/// Pfad-Bindung, die auch das Fenster einem Batch gibt (`ensure_texture`
/// laedt und legt Mips an). Weisse Basis — die Karte soll unverfaerbt
/// sprechen.
fn karten_material(karte: Option<&std::path::Path>) -> Material {
    Material {
        name: String::new(),
        base_color: [1.0, 1.0, 1.0, 1.0],
        metallic: 0.0,
        roughness: 0.7,
        emissive: [0.0; 3],
        double_sided: true,
        albedo_texture_id: karte.map(|p| p.display().to_string()),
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

/// Textur-Knoten: zapft auf der GPU die am Batch gebundene Karte
/// (der Name ist die CPU-Abtastvorlage — Typpruefung und Kompilat
/// brauchen sie nicht).
fn textur_knoten(ctx: &EditorContext, name: &str) -> u64 {
    knoten(ctx, json!({ "art": "textur", "textur": name }))
}

/// Kachelungs-Knoten (M16 Kiste 6): Welt-xz durch Meter-Teilung.
fn kachelung_knoten(ctx: &EditorContext, teilung: f64) -> u64 {
    knoten(ctx, json!({ "art": "kachelung", "teilung": teilung }))
}

/// Splat-Schicht-Knoten: Index ins am Viewport gebundene Karten-Array.
fn schicht_knoten(ctx: &EditorContext, karte_a: u64, karte_b: u64) -> u64 {
    knoten(
        ctx,
        json!({ "art": "schicht", "karte_a": karte_a, "karte_b": karte_b }),
    )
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

/// Ein Swatch: Plaette vorn, Graph (und Blatt) gebunden, Musterkarte
/// optional am Batch — derselbe Pfad, den das Fenster geht:
/// `albedo_texture_id` laedt `ensure_texture`, `fs_graph` multipliziert
/// die Karte kachelnd (Repeat, Mip-Mischung, Anisotropie) ueber die
/// Graph-Basis. `None` laesst die Karte ganz weg (Glas).
fn swatch(
    ctx: &EditorContext,
    pfad: &std::path::Path,
    blatt: Option<&Reliefblatt>,
    karte: Option<&std::path::Path>,
) {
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
    let mat = karten_material(karte);
    let batches = vec![DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
        terrain: false,
    }];
    be.render(&cam_front(), &batches).expect("render");
    let (w, h, img) = be.readback_rgba().expect("readback");
    let bild = image::RgbaImage::from_raw(w, h, img).expect("bildform");
    bild.save(pfad).expect("png schreiben");
}

/// Splat-Swatch (M16 Kiste 6): wie `swatch`, aber ohne Batch-Karte —
/// stattdessen das Splat-Set am Viewport gebunden (`bind_splats`) —
/// und im Grundriss von oben, denn kachelung und Relief zaehlen Welt-xz:
/// von vorn waere welt.z konstant und der Swatch kaeme als eine
/// seulengestreifte Texturzeile heraus.
fn swatch_splat(
    ctx: &EditorContext,
    pfad: &std::path::Path,
    blatt: &Reliefblatt,
    set: &[std::path::PathBuf],
) {
    let kompilat = ctx.call("material.compile", json!({})).expect("kompiliert")["wgsl"]
        .as_str()
        .expect("wgsl")
        .to_string();
    let mut be = WgpuBackend::new();
    assert!(be.init().is_ok(), "GPU da, init schlaegt fehl");
    be.resize(SIZE, SIZE);
    be.bind_relief(blatt.origin, blatt.step, blatt.seite, &blatt.werte)
        .expect("rampen-blatt");
    let pfade: Vec<String> = set.iter().map(|p| p.display().to_string()).collect();
    be.bind_splats(&pfade).expect("splat-set");
    be.bind_material_graph(Some(&kompilat));
    let mesh = placette_boden();
    let mat = karten_material(None);
    let batches = vec![DrawBatch {
        mesh: &mesh,
        material: &mat,
        world: glam::Mat4::IDENTITY,
        sprite: None,
        cell: None,
        bones: None,
        terrain: false,
    }];
    be.render(&cam_top(), &batches).expect("render");
    let (w, h, img) = be.readback_rgba().expect("readback");
    let bild = image::RgbaImage::from_raw(w, h, img).expect("bildform");
    bild.save(pfad).expect("png schreiben");
}

/// 2×2-Kachelkontrolle: die Karte halbiert und viermal gesetzt — eine
/// unehrliche Naht (Versatz, Streifen, Geisterbild) springt hier zuerst
/// ins Auge. Kein Engine-Pfad, reine Auslage fuer die Kuratierung.
fn kachel_kontrolle(karte: &std::path::Path, ziel: &std::path::Path) {
    let offen = image::open(karte).expect("karte lesen").to_rgba8();
    let (w, h) = (offen.width() / 2, offen.height() / 2);
    let halb = image::imageops::resize(&offen, w, h, image::imageops::FilterType::Triangle);
    let mut flies = image::RgbaImage::new(w * 2, h * 2);
    for (ix, iy) in [(0u32, 0u32), (w, 0), (0, h), (w, h)] {
        image::imageops::overlay(&mut flies, &halb, ix as i64, iy as i64);
    }
    flies.save(ziel).expect("kontrolle schreiben");
}

/// Die Musterkarte eines Stoffs — fehlende Karten brechen ehrlich ab,
/// statt blinde Farbkaesten vorzuspielen.
fn karte(karten: &std::path::Path, name: &str) -> std::path::PathBuf {
    let p = karten.join(format!("{name}.png"));
    assert!(p.exists(), "fehlende Musterkarte: {}", p.display());
    p
}

#[test]
#[ignore = "schreibt Entwuerfe in den MATERIALBIB-Ordner (Sichtpruefung)"]
fn bibliothek_entwuerfe_durch_die_tueren() {
    let aus = std::path::PathBuf::from(
        std::env::var("MATERIALBIB").expect("MATERIALBIB-Zielordner setzen"),
    );
    std::fs::create_dir_all(&aus).expect("ordner");
    let karten = aus.join("karten");
    let ctx = EditorContext::new(glam::Vec3::ZERO);
    let rampen = rampen_blatt();

    // Die Karten bringen das Muster, die Graphen modifizieren: holz zeigt
    // die Karte pur, metall die Rauheits-Kopplung an haengen, glas kommt
    // ohne Karte aus, wasser zapft die Karte als Emissive-Gluhen, und
    // der nasse Stein koppelt sie an die hoehe aus dem Reliefblatt.

    // ── 1 · Holz: Dielenkarte, rau wie gebeiztes Eichenbrett ─────────────
    ctx.call("material.new", json!({})).unwrap();
    let weiss = farbe_knoten(&ctx, [1.0, 1.0, 1.0, 1.0]);
    ausgang(&ctx, "basis", weiss);
    let rauh = zahl_knoten(&ctx, 0.62);
    ausgang(&ctx, "rauh", rauh);
    pruefe(&ctx, "holz");
    let k = karte(&karten, "holz");
    dokument_json(&ctx, &aus.join("holz.json"));
    swatch(&ctx, &aus.join("holz.png"), None, Some(&k));
    kachel_kontrolle(&k, &aus.join("kontrolle-holz.png"));

    // ── 2 · Metall: Blechkarte, an Haengen schleifend matt ───────────────
    ctx.call("material.new", json!({})).unwrap();
    let silber = farbe_knoten(&ctx, [0.85, 0.86, 0.90, 1.0]);
    ausgang(&ctx, "basis", silber);
    let metall = zahl_knoten(&ctx, 1.0);
    ausgang(&ctx, "metallisch", metall);
    let steil = eingang_knoten(&ctx, "steigung");
    let schleif = band_knoten(&ctx, steil, 2.0, 8.0);
    let rauh_glatt = grau_knoten(&ctx, 0.18);
    let rauh_matt = grau_knoten(&ctx, 0.55);
    let rauh_mischung = mischung_knoten(&ctx, rauh_glatt, rauh_matt, schleif);
    let rauh = kanal_knoten(&ctx, rauh_mischung, 0);
    ausgang(&ctx, "rauh", rauh);
    pruefe(&ctx, "metall");
    let k = karte(&karten, "metall");
    dokument_json(&ctx, &aus.join("metall.json"));
    swatch(&ctx, &aus.join("metall.png"), Some(&rampen), Some(&k));
    kachel_kontrolle(&k, &aus.join("kontrolle-metall.png"));

    // ── 3 · Glas: kein Karten-Material — Detail kaeme aus Spiegelung ──────
    ctx.call("material.new", json!({})).unwrap();
    let glas = farbe_knoten(&ctx, [0.55, 0.75, 0.85, 1.0]);
    ausgang(&ctx, "basis", glas);
    let rauh = zahl_knoten(&ctx, 0.05);
    ausgang(&ctx, "rauh", rauh);
    let schimmer = farbe_knoten(&ctx, [0.05, 0.08, 0.10, 1.0]);
    ausgang(&ctx, "emissiv", schimmer);
    pruefe(&ctx, "glas");
    dokument_json(&ctx, &aus.join("glas.json"));
    swatch(&ctx, &aus.join("glas.png"), None, None);

    // ── 4 · Wasser: Tiefblau-Ton als Basis, Caustics-Karte als Gluhen ────
    ctx.call("material.new", json!({})).unwrap();
    // Farbe entsteht durch Tiefe, nicht durch Albedo: die Basis traegt
    // den Ton, die Karte am Batch gibt die Grund-Struktur — und ein
    // Textur-Knoten zapft dieselbe Karte als Emissive-Gluhen fuer die
    // hellen Caustics-Ruecken (der Glanzpfad des echten Meeres bleibt
    // davon unberuehrt, das ist der Beweispfad der Pins).
    let tief = farbe_knoten(&ctx, [0.05, 0.18, 0.32, 1.0]);
    ausgang(&ctx, "basis", tief);
    let ruecken = textur_knoten(&ctx, "wasser.png");
    let schwarz = farbe_knoten(&ctx, [0.0, 0.0, 0.0, 1.0]);
    let staerke = zahl_knoten(&ctx, 0.35);
    let gluhen = mischung_knoten(&ctx, schwarz, ruecken, staerke);
    ausgang(&ctx, "emissiv", gluhen);
    let rauh = zahl_knoten(&ctx, 0.08);
    ausgang(&ctx, "rauh", rauh);
    pruefe(&ctx, "wasser");
    let k = karte(&karten, "wasser");
    dokument_json(&ctx, &aus.join("wasser.json"));
    swatch(&ctx, &aus.join("wasser.png"), None, Some(&k));
    kachel_kontrolle(&k, &aus.join("kontrolle-wasser.png"));

    // ── 5 · Nasser Stein: Plattenkarte, unter der Wasserlinie dunkel ─────
    ctx.call("material.new", json!({})).unwrap();
    let hoehe = eingang_knoten(&ctx, "hoehe");
    // Das Band zaehlt ab Kante 8 m nach oben — unterhalb liegt die
    // a-Seite der Mischung: unten nass-dunkel, oben ungedaempfte Karte.
    let nass = band_knoten(&ctx, hoehe, 8.0, 4.0);
    let stein_nass = farbe_knoten(&ctx, [0.10, 0.11, 0.13, 1.0]);
    let weiss = farbe_knoten(&ctx, [1.0, 1.0, 1.0, 1.0]);
    let basis = mischung_knoten(&ctx, stein_nass, weiss, nass);
    ausgang(&ctx, "basis", basis);
    let glatt = grau_knoten(&ctx, 0.15);
    let matt = grau_knoten(&ctx, 0.85);
    let rauh_mischung = mischung_knoten(&ctx, glatt, matt, nass);
    let rauh = kanal_knoten(&ctx, rauh_mischung, 0);
    ausgang(&ctx, "rauh", rauh);
    pruefe(&ctx, "nasser stein");
    let k = karte(&karten, "nasser-stein");
    dokument_json(&ctx, &aus.join("nasser-stein.json"));
    swatch(&ctx, &aus.join("nasser-stein.png"), Some(&rampen), Some(&k));
    kachel_kontrolle(&k, &aus.join("kontrolle-nasser-stein.png"));

    // ── 6 · Boden (M16 Kiste 6): Gras↔Fels gesplatet, Fels an haengen ───
    // Splat-Pfad statt Batch-Karte: das Karten-Set haengt am Viewport,
    // der Graph zerlegt die Weltlage in 25-cm-Kacheln und legt an
    // haengen die Fels-Schicht ueber die Gras-Schicht. Laeuft nur, wenn
    // beide kuratierten Karten im Ordner liegen — sonst fehlt die
    // Mustergrundlage und der Entwurf bleibt, bis ComfyUI sie liefert.
    let gras = karten.join("gras.png");
    let fels = karten.join("fels.png");
    if gras.exists() && fels.exists() {
        ctx.call("material.new", json!({})).unwrap();
        let kach = kachelung_knoten(&ctx, 0.25);
        let steil = eingang_knoten(&ctx, "steigung");
        let felsband = band_knoten(&ctx, steil, 0.6, 0.5);
        let splat = schicht_knoten(&ctx, 0, 1);
        link(&ctx, splat, "uv", kach);
        link(&ctx, splat, "maske", felsband);
        ausgang(&ctx, "basis", splat);
        let rauh = zahl_knoten(&ctx, 0.82);
        ausgang(&ctx, "rauh", rauh);
        pruefe(&ctx, "boden");
        dokument_json(&ctx, &aus.join("boden.json"));
        swatch_splat(
            &ctx,
            &aus.join("boden.png"),
            &haengungs_blatt(),
            &[gras.clone(), fels.clone()],
        );
        kachel_kontrolle(&gras, &aus.join("kontrolle-gras.png"));
        kachel_kontrolle(&fels, &aus.join("kontrolle-fels.png"));
    } else {
        eprintln!(
            "boden-entwurf uebersprungen: karten/gras.png und karten/fels.png fehlen \
             (Kuratierte ComfyUI-Karten noetig)"
        );
    }

    eprintln!("entwuerfe geschrieben nach {}", aus.display());
}
