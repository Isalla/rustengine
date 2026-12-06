// RE1 M1 — Basis-PBR-Light: Lambert + Albedo-Textur oder Basisfarbe.
// Dieselbe Quelle läuft auf Vulkan, DX12, Metal und WebGPU (naga übersetzt).

struct Camera {
    view_proj : mat4x4<f32>,
    light_dir_time : vec4<f32>, // xyz = Lichtrichtung (zum Licht hin), w = Zeit (ungenutzt)
};
@group(0) @binding(0) var<uniform> cam : Camera;

struct Batch {
    world : mat4x4<f32>,
    base_color : vec4<f32>,
    has_texture : vec4<u32>, // .x = 1 → Albedo sampeln, .y = 1 → Billboard (unlit)
    uv_rect : vec4<f32>,     // Sheet-Ausschnitt (u0, v0, du, dv); sonst (0,0,1,1)
};
@group(1) @binding(0) var<uniform> batch : Batch;
@group(1) @binding(1) var albedo : texture_2d<f32>;
@group(1) @binding(2) var samp : sampler;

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

fn material_graph(uv : vec2<f32>) -> MaterialAus {
    // Der Neutralwert braucht die Oberflaechen-UV nicht — ungenutzte
    // Parameter sind in WGSL erlaubt.
    return MaterialAus(
        vec4<f32>(1.0, 1.0, 1.0, 1.0),
        0.0,
        0.5,
        vec4<f32>(0.0, 0.0, 0.0, 1.0),
    );
}
// graph:bis

@fragment
fn fs_graph(i : VsOut) -> @location(0) vec4<f32> {
    let m = material_graph(i.uv);
    // Die Variante ersetzt das Batch-Material: Basisfarbe aus dem
    // Graph, eine gebundene Albedo-Textur multipliziert wie bisher.
    var c = m.basis;
    if (batch.has_texture.x != 0u) {
        c = c * textureSampleLevel(albedo, samp, i.uv, 0.0);
    }
    let ndl = max(dot(normalize(i.nrm), normalize(cam.light_dir_time.xyz)), 0.0);
    // Viewport-Naeherung (ehrlich dokumentiert): Rauhigkeit maessigt
    // den Lambert-Anteil, Metallik daempft ihn, Emissiv addiert.
    // Die Kanalwerte selbst liefert das Kompilat — CPU-paritaetisch.
    let licht = 0.35 + 0.75 * ndl * mix(1.0, 0.35, m.rauh) * (1.0 - 0.6 * m.metallisch);
    let leuchten = m.emissiv.rgb * m.emissiv.a;
    return vec4<f32>(c.rgb * licht + leuchten, c.a);
}
