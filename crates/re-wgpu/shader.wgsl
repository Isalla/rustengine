// RE1 M1 — Basis-PBR-Light: Lambert + Albedo-Textur oder Basisfarbe.
// Dieselbe Quelle läuft auf Vulkan, DX12, Metal und WebGPU (naga übersetzt).

// Spiegel des Rust-Uniforms `CamUni` — die Forward-Pipeline braucht nur
// die ersten zwei Felder; die Relief-Zeile (M16 Kiste 4) steht am Ende,
// damit geteilte Uniforms (Deferred) in ihrenOffsets unangetastet bleiben.
struct Camera {
    view_proj : mat4x4<f32>,
    light_dir_time : vec4<f32>, // xyz = Lichtrichtung (zum Licht hin), w = Zeit (ungenutzt)
    inv_view_proj : mat4x4<f32>,
    eye : vec4<f32>,
    relief : vec4<f32>, // Reliefblatt: (origin.x, origin.z, step, seite-1)
    // Wertblaetter (M17-B3): Feuchte- und Schaum-Matte — dieselbe
    // Rasterregel wie das Reliefblatt, je (origin.x, origin.z, step,
    // seite-1). Am Ende des Uniforms, damit geteilte Offsets bleiben.
    feuchte : vec4<f32>,
    schaum : vec4<f32>,
};
@group(0) @binding(0) var<uniform> cam : Camera;
// Reliefblatt (M16 Kiste 4): das selbe Raster, das der CPU-Interpreter
// tastet — nearest per textureLoad, kein Filter, keine Toleranz.
@group(0) @binding(1) var relief_map : texture_2d<f32>;
// Splat-Karten (M16 Kiste 6): ein Array kachelnder Materialkarten —
// der `schicht`-Knoten tappt zwei Schichten per Index durch samp_kachel
// und mischt sie nach einer Maske. Es haengt an der Kamera-Bindung wie
// das Reliefblatt: das Materialprogramm gilt pro Viewport, darum auch
// sein Karten-Set. Ohne gebundenes Set haelt die weisse 1×1-Fallback-
// Schicht die Bindung; die Basis-Pipeline (`fs`) ruehrt binding(2) nie an.
@group(0) @binding(2) var splats : texture_2d_array<f32>;
// Wertblaetter (M17-B3): Feuchte- und Schaum-Matte als R32Float —
// nearest per textureLoad wie das Reliefblatt, ohne Filter. Ohne
// gebundenes Matte haelt ein 1×1-Nullblatt die Bindung (ehrliche
// Leere); die Basis-Pipeline (`fs`) ruehrt binding(3/4) nie an.
@group(0) @binding(3) var feuchte_map : texture_2d<f32>;
@group(0) @binding(4) var schaum_map : texture_2d<f32>;

struct Batch {
    world : mat4x4<f32>,
    base_color : vec4<f32>,
    has_texture : vec4<u32>, // .x = 1 → Albedo sampeln, .y = 1 → Billboard (unlit)
    uv_rect : vec4<f32>,     // Sheet-Ausschnitt (u0, v0, du, dv); sonst (0,0,1,1)
};
@group(1) @binding(0) var<uniform> batch : Batch;
@group(1) @binding(1) var albedo : texture_2d<f32>;
@group(1) @binding(2) var samp : sampler;
// Kachel-Sampler (M16 Kiste 5): Repeat-Adressierung, hardwaregemischte
// Mips, anisotropische Filterung — fuer den Material-Pfad, damit
// parkettierte Karten keine harten Kanten und keinen Rasterbruch
// zeigen. Die Basis-Pipeline (`fs`, Billboard und Bild-Pins) bleibt
// beim klemmenden `samp` — ihre Bilder aendern sich nicht.
@group(1) @binding(4) var samp_kachel : sampler;

// Bone-Block (Animation Box B): n gültige Bone-Space-Matrizen,
// Index wie Mesh::skin.joints. Das Gegenstück des CPU-Referenzkerns
// re_world::pose::blend_bone — selbe Reihenfolge, selbe Ausfilterung.
struct Bones {
    n : u32,
    m : array<mat4x4<f32>, 64>,
};
@group(1) @binding(3) var<uniform> bones : Bones;

struct VsIn {
    @location(0) pos : vec3<f32>,
    @location(1) nrm : vec3<f32>,
    @location(2) uv : vec2<f32>,
    @location(3) joints : vec4<u32>,
    @location(4) weights : vec4<f32>,
};

struct VsOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) uv : vec2<f32>,
    @location(1) nrm : vec3<f32>,
    @location(2) world_y : f32,
    @location(3) world_xz : vec2<f32>,
};

// Ein Haut-Einfluss: Null-Gewichte und Gelenke jenseits n zählen
// nicht — Zug um Zug wie blend_bone (Paritäts-Doktrin).
fn bone_term(j : u32, w : f32) -> mat4x4<f32> {
    if (w == 0.0 || j >= bones.n) {
        return mat4x4<f32>(vec4(0.0), vec4(0.0), vec4(0.0), vec4(0.0));
    }
    return bones.m[j] * w;
}

fn bone_valid(j : u32, w : f32) -> bool {
    return w != 0.0 && j < bones.n;
}

// Lineare Mischung der vier Einflüsse in fester Reihenfolge 0..3.
// Ohne einzigen gültigen Einfluss: Identität (unhäutbarer Vertex).
fn skin_matrix(i : VsIn) -> mat4x4<f32> {
    var acc = bone_term(i.joints.x, i.weights.x);
    var any = bone_valid(i.joints.x, i.weights.x);
    acc += bone_term(i.joints.y, i.weights.y);
    any = any || bone_valid(i.joints.y, i.weights.y);
    acc += bone_term(i.joints.z, i.weights.z);
    any = any || bone_valid(i.joints.z, i.weights.z);
    acc += bone_term(i.joints.w, i.weights.w);
    any = any || bone_valid(i.joints.w, i.weights.w);
    if (!any) {
        return mat4x4<f32>(vec4(1.0, 0.0, 0.0, 0.0), vec4(0.0, 1.0, 0.0, 0.0),
                           vec4(0.0, 0.0, 1.0, 0.0), vec4(0.0, 0.0, 0.0, 1.0));
    }
    return acc;
}

@vertex
fn vs(i : VsIn) -> VsOut {
    var o : VsOut;
    var p = vec4<f32>(i.pos, 1.0);
    var n = vec4<f32>(i.nrm, 0.0);
    if (bones.n > 0u) {
        let sk = skin_matrix(i);
        p = sk * p;
        n = sk * n;
    }
    let w = batch.world * p;
    o.clip = cam.view_proj * w;
    o.uv = batch.uv_rect.xy + i.uv * batch.uv_rect.zw;
    o.nrm = normalize((batch.world * n).xyz);
    o.world_y = w.y;
    o.world_xz = w.xz;
    return o;
}

@fragment
fn fs(i : VsOut) -> @location(0) vec4<f32> {
    var c = batch.base_color;
    if (batch.has_texture.x != 0u) {
        c = c * textureSampleLevel(albedo, samp, i.uv, 0.0);
    }
    let ndl = max(dot(normalize(i.nrm), normalize(cam.light_dir_time.xyz)), 0.0);
    // Billboard: unlit — die Sprite-Pixel enthalten ihre Schattierung schon.
    let light = select(0.35 + 0.75 * ndl, 1.0, batch.has_texture.y != 0u);
    return vec4<f32>(c.rgb * light, c.a);
}

// ── Material-Bindung (Box AD) ─────────────────────────────────────────────
// Der Block zwischen den Marken erhaelt im Varianten-Pipeline-Modul das
// kompilierte Programm des Materialdokuments (Generator aus re-editor,
// formelgleich zum CPU-Interpreter). Im Basis-Modul liegt unten der
// ehrliche Neutralwert — identisch zu den Default-Literalen des
// Generators. Die Basis-Pipeline (`fs`) ruehrt daran nie.

// graph:von
struct MaterialAus {
    basis : vec4<f32>,
    metallisch : f32,
    rauh : f32,
    emissiv : vec4<f32>,
};

fn material_graph(uv : vec2<f32>, welt : vec3<f32>, hoehe : f32, steigung : f32, neigung : f32, feuchte : f32, schaum : f32) -> MaterialAus {
    // Der Neutralwert braucht die Szenen-Eingaenge nicht — ungenutzte
    // Parameter sind in WGSL erlaubt.
    return MaterialAus(
        vec4<f32>(1.0, 1.0, 1.0, 1.0),
        0.0,
        0.5,
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}
// graph:bis

// ── Szenen-Eingaenge (M16 Kiste 4) ──────────────────────────────────────
// Das Reliefblatt ist das selbe Raster, das der CPU-Interpreter tastet:
// naechster Texel in reiner Ganzzahl-Rechnung, kein Filter — CPU und GPU
// lesen bitgleiche Werte. Aufserhalb des Blattes klemmt die Regel an
// den Rand (ehrliche Grenze, dokumentiert).

// Texel-Achse: naechster Ganzzahl-Index, gequetscht auf 0..seite-1.
fn relief_achse(w : f32, ursprung : f32) -> i32 {
    let t = floor((w - ursprung) / cam.relief.z + 0.5);
    return i32(clamp(t, 0.0, cam.relief.w));
}

fn relief_hoehe(xz : vec2<f32>) -> f32 {
    let texel = vec2<i32>(relief_achse(xz.x, cam.relief.x), relief_achse(xz.y, cam.relief.y));
    return textureLoad(relief_map, texel, 0).r;
}

// Hangmasse: mittlere Differenz in x und z, Laenge pro Meter.
// Dieselbe f32-Kette wie der CPU-Kern `re_editor::material::steigung_im_blatt`.
fn relief_steigung(xz : vec2<f32>) -> f32 {
    let seite = i32(cam.relief.w);
    let ix = relief_achse(xz.x, cam.relief.x);
    let iz = relief_achse(xz.y, cam.relief.y);
    let dx = textureLoad(relief_map, vec2<i32>(min(ix + 1, seite), iz), 0).r
        - textureLoad(relief_map, vec2<i32>(max(ix - 1, 0), iz), 0).r;
    let dz = textureLoad(relief_map, vec2<i32>(ix, min(iz + 1, seite)), 0).r
        - textureLoad(relief_map, vec2<i32>(ix, max(iz - 1, 0)), 0).r;
    return sqrt(dx * dx + dz * dz) / (2.0 * cam.relief.z);
}

// Wertblatt-Tastwert (M17-B3): naechster Texel mit Randklemme ueber
// das eigene Raster — wortgleich die CPU-Kette `Wertblatt::achse` in
// `re_editor::material`. CPU und GPU lesen bitgleiche Mattenwerte.
fn wert_achse(w : f32, rast : vec4<f32>) -> i32 {
    let t = floor((w - rast.x) / rast.z + 0.5);
    return i32(clamp(t, 0.0, rast.w));
}

fn blatt_wert(map : texture_2d<f32>, rast : vec4<f32>, xz : vec2<f32>) -> f32 {
    let texel = vec2<i32>(wert_achse(xz.x, rast), wert_achse(xz.y, rast));
    return textureLoad(map, texel, 0).r;
}

@fragment
fn fs_graph(i : VsOut) -> @location(0) vec4<f32> {
    let welt = vec3<f32>(i.world_xz.x, i.world_y, i.world_xz.y);
    // M16 Kiste 7: die Neigung der gezeichneten Haut — 1 − |n · oben|,
    // flach 0, Wand 1. Sie stammt aus derselben Normale, die auch das
    // Licht formt; das Terrain-Programm maskeiert mit ihr die Karten.
    let neigung = 1.0 - abs(dot(normalize(i.nrm), vec3<f32>(0.0, 1.0, 0.0)));
    let m = material_graph(
        i.uv,
        welt,
        relief_hoehe(i.world_xz),
        relief_steigung(i.world_xz),
        neigung,
        blatt_wert(feuchte_map, cam.feuchte, i.world_xz),
        blatt_wert(schaum_map, cam.schaum, i.world_xz),
    );
    // Die Variante ersetzt das Batch-Material: Basisfarbe aus dem
    // Graph, eine gebundene Albedo-Textur multipliziert wie bisher.
    var c = m.basis;
    if (batch.has_texture.x != 0u) {
        // Kacheln ohne Naht (M16 Kiste 5): Repeat + implizites LOD auf
        // der Kachel-Karte — weiche Mip-Uebergaenge statt hartem
        // Texelbruch. Der Textur-Knoten im Kompilat tappt denselben
        // Sampler; die Basis-Pipeline (`fs`) bleibt beim Level-0-Tast.
        c = c * textureSample(albedo, samp_kachel, i.uv);
    }
    let ndl = max(dot(normalize(i.nrm), normalize(cam.light_dir_time.xyz)), 0.0);
    // Viewport-Naeherung (ehrlich dokumentiert): Rauhigkeit maessigt
    // den Lambert-Anteil, Metallik daempft ihn, Emissiv addiert.
    // Die Kanalwerte selbst liefert das Kompilat — CPU-paritaetisch.
    let licht = 0.35 + 0.75 * ndl * mix(1.0, 0.35, m.rauh) * (1.0 - 0.6 * m.metallisch);
    let leuchten = m.emissiv.rgb * m.emissiv.a;
    return vec4<f32>(c.rgb * licht + leuchten, c.a);
}
