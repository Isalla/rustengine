// RE M5 — Deferred-Pipeline V2 (ADR-0003, klassische MRT-Quelle).
// Geometrie-Pass schreibt das G-Buffer-Layout deferred_v1 aus
// re-render::gbuffer — Kanal-fuer-Kanal identisch zur CPU-Referenz
// pack()/unpack(); der Pixel-Diff-Test in tests/deferred.rs beweist es.

struct Camera {
    view_proj : mat4x4<f32>,
    light_dir_time : vec4<f32>, // xyz = Lichtrichtung (zum Licht hin), w = Zeit (ungenutzt)
    // Rueckwaertstransformation fuer die Schatten-Rekonstruktion:
    // Clip -> Welt. Der Geometrie-Pass benutzt sie nicht.
    inv_view_proj : mat4x4<f32>,
    // Augenpunkt der Kamera in Weltkoordinaten (Foxel-Nebel braucht
    // die Streuecke — eine Rekonstruktion aus inv_view_proj ginge nur
    // mit perspektivischer Division, der direkte Weg ist billiger).
    // Der Forward-Shader ignoriert das Feld: ein grosses Uniform an
    // einer kleinen Struktur ist erlaubt.
    eye : vec4<f32>,            // xyz = Position, w = 1 (unbenutzt)
};
@group(0) @binding(0) var<uniform> cam : Camera;

struct Batch {
    world : mat4x4<f32>,
    albedo : vec4<f32>,   // rgb = Albedo (linear), a = Metallic
    params : vec4<f32>,   // x = Roughness, y = Material-ID/255
};
@group(1) @binding(0) var<uniform> batch : Batch;

// ── Oktaeder-Kodierung: gespiegelte re-render::gbuffer-Mathe ─────────
fn oct_encode(n : vec3<f32>) -> vec2<f32> {
    let pn = n / max(abs(n.x) + abs(n.y) + abs(n.z), 1e-7);
    var e = pn.xy;
    if (pn.z < 0.0) {
        let sx = select(-1.0, 1.0, e.x >= 0.0);
        let sy = select(-1.0, 1.0, e.y >= 0.0);
        e = vec2<f32>((1.0 - abs(e.y)) * sx, (1.0 - abs(e.x)) * sy);
    }
    return e * 0.5 + vec2<f32>(0.5);
}

fn oct_decode(uv : vec2<f32>) -> vec3<f32> {
    let e = clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)) * 2.0 - vec2<f32>(1.0);
    let z = 1.0 - abs(e.x) - abs(e.y);
    var v : vec3<f32>;
    if (z >= 0.0) {
        v = vec3<f32>(e.x, e.y, z);
    } else {
        let sx = select(-1.0, 1.0, e.x >= 0.0);
        let sy = select(-1.0, 1.0, e.y >= 0.0);
        v = vec3<f32>((1.0 - abs(e.y)) * sx, (1.0 - abs(e.x)) * sy, z);
    }
    let len = length(v);
    if (len <= 1e-7) {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    return v / len;
}

// ── Geometrie-Pass (MRT) ──────────────────────────────────────────────
// Bone-Block (Deferred-Haut-Folge): dieselbe Struktur wie im
// Vorwärtspfad, aber in einer eigenen Gruppe — im geteilten Modul
// belegt @group(1) @binding(3) schon den Lighting-Sampler.
struct Bones {
    n : u32,
    m : array<mat4x4<f32>, 64>,
};
@group(2) @binding(0) var<uniform> bones : Bones;

struct VsIn {
    @location(0) pos : vec3<f32>,
    @location(1) nrm : vec3<f32>,
    @location(2) uv : vec2<f32>,
};

// Haut-Eingang (dieselben Slots wie der Vorwärtspfad): der
// Getrieben-Astein (vs_geometry_gdr) bleibt beim 3-Slot-VsIn.
struct VsInSkin {
    @location(0) pos : vec3<f32>,
    @location(1) nrm : vec3<f32>,
    @location(2) uv : vec2<f32>,
    @location(3) joints : vec4<u32>,
    @location(4) weights : vec4<f32>,
};

// Ein Haut-Einfluss: Null-Gewichte und Gelenke jenseits n zählen
// nicht — Zug um Zug wie blend_bone (Paritäts-Doktrin), wortgleich
// mit shader.wgsl (beide Pfade häuten bitgleich).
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
fn skin_matrix(i : VsInSkin) -> mat4x4<f32> {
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

struct GpOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) nrm : vec3<f32>,
};

@vertex
fn vs_geometry(i : VsInSkin) -> GpOut {
    var o : GpOut;
    var p = vec4<f32>(i.pos, 1.0);
    var n = vec4<f32>(i.nrm, 0.0);
    if (bones.n > 0u) {
        let sk = skin_matrix(i);
        p = sk * p;
        n = sk * n;
    }
    o.clip = cam.view_proj * batch.world * p;
    o.nrm = normalize((batch.world * n).xyz);
    return o;
}

struct GBufferOut {
    @location(0) albedo_metallic : vec4<f32>, // RGBA8: rgb + Metallic
    @location(1) normal_params : vec4<f32>,   // RGBA8: Oktaeder + Roughness + ID
    @location(2) velocity : vec2<f32>,        // RG16F; statisch = 0
};

@fragment
fn fs_geometry(i : GpOut) -> GBufferOut {
    var o : GBufferOut;
    o.albedo_metallic = vec4<f32>(batch.albedo.rgb, batch.albedo.a);
    let enc = oct_encode(normalize(i.nrm));
    o.normal_params = vec4<f32>(enc.x, enc.y, batch.params.x, batch.params.y);
    o.velocity = vec2<f32>(0.0);
    return o;
}

// ── Lighting-Pass (Fullscreen-Dreieck, liest durch surface_at) ──────
@group(1) @binding(0) var gb0 : texture_2d<f32>;
@group(1) @binding(1) var gb1 : texture_2d<f32>;
@group(1) @binding(2) var gb2 : texture_2d<f32>;
@group(1) @binding(3) var samp : sampler;

// Post-Uniform: Belichtung + Kurvenwahl. Dieselben Felder nutzt der
// Tone-Mapping-Pass; der Lighting-Pass braucht nur light_intensity.
struct Post {
    exposure : f32,
    light_intensity : f32,
    curve : f32,   // 0 = Reinhard, 1 = ReinhardExtended, 2 = ACES
    white : f32,   // Weißpunkt für ReinhardExtended
};
@group(1) @binding(4) var<uniform> post : Post;

// ── Geclusterte Punktlichter (M5, Box 2) ──────────────────────────────
// Der Lighting-Pass findet zu jedem Pixel seinen Cluster (Kachel x
// Tiefenscheibe) und addiert nur dessen Lichter. Die Cluster-Index-
// Mathematik spiegelt re_render::cluster (slice_of/index) Kanal-fuer-
// Kanal; die Scheibengrenzen kommen fertig gerechnet vom CPU-Kern
// (cull_lights laeuft ebenfalls dort — der GPU-Compute-Cull folgt).
@group(1) @binding(5) var gb_depth : texture_depth_2d;

struct ClusterInfo {
    tiles_x : u32,
    tiles_y : u32,
    slices : u32,
    light_count : u32,
    near : f32,
    far : f32,
    proj_a : f32,   // proj.x_axis.x = cot(fov_x/2)
    proj_b : f32,   // proj.y_axis.y = cot(fov_y/2)
    width : u32,
    height : u32,
    tile_size : u32,
    n_bounds : u32, // = slices + 1
    // Scheibengrenzen als vec4 gepackt (Uniform-Arrays brauchen
    // Stride-Vielfache von 16): bound i = bounds[i/4][i%4], bis 12.
    bounds : array<vec4<f32>, 3>,
};
@group(1) @binding(6) var<uniform> cinfo : ClusterInfo;

fn bound(info : ClusterInfo, i : u32) -> f32 {
    return info.bounds[i / 4u][i % 4u];
}

// Je Cluster CLUSTER_CAP Eintraege: Slot 0 = Anzahl, Slot 1.. = Licht-
// index. Fixed-Stride statt Offset-Tabelle — fuer die Beweis-Kette
// einfach und exakt; echte Szenen spaeter mit compaction.
const CLUSTER_CAP : u32 = 8u;
@group(1) @binding(7) var<storage, read> cluster_lights : array<u32>;

struct LightGpu {
    pos_range : vec4<f32>,        // xyz = Position im View-Raum, w = Reichweite
    color_intensity : vec4<f32>,  // rgb = Farbe, a = Intensitaet
    sh : vec4<f32>,               // x = Atlas-Slot+1 (0 = unbeschattet), yzw = Welt-Position
};
@group(1) @binding(8) var<storage, read> plights : array<LightGpu>;

// ── Schatten (M5, Shadow 2.0) ─────────────────────────────────────────
// CSM gegen die Depth-Compare-Map des `d-shadow`-Passes. Die Mathematik
// ist die Zug-fuer-Zug-Spiegelung von re_render::shadow: Kaskaden-Wahl
// (cascade_for_depth), Projektion (project_shadow), Neigungs-Bias
// (depth_bias) und PCF-Box 3x3 (pcf_box3x3). Der Compare-Sampler mit
// linearem Filter vergleicht je Tap die vier Texel und mischt die
// Ergebnisse — exakt die Gewichtung des CPU-Kerns. Die Grenzen kommen
// fertig gerechnet vom CPU-Kern (CascadeSetup::boundaries), die
// Kaskaden-Matrizen vom Light-Space-Fit (fit_cascade).
@group(1) @binding(9) var shadow_map : texture_depth_2d_array;
@group(1) @binding(10) var shadow_cmp : sampler_comparison;

struct ShadowUni {
    light_view_proj : array<mat4x4<f32>, 4>, // je Kaskade (fit_cascade)
    bounds : array<vec4<f32>, 2>,            // Grenzen 0..4, gepackt wie beim Cluster
    params : vec4<f32>, // x = Kaskadenzahl, y = Bias konstant, z = Bias Neigung
};
@group(1) @binding(11) var<uniform> sh : ShadowUni;

fn sbnd(i : u32) -> f32 {
    return sh.bounds[i / 4u][i % 4u];
}

/// Sichttiefe → Kaskade — gespiegeltes `cascade_for_depth`: Bereich
/// [grenze[i], grenze[i+1]), Grenze selbst gehoert zur hoheren Kaskade,
/// außerhalb der Reichweite -1 (kein Schatten).
fn shadow_cascade(d : f32, n : u32) -> u32 {
    var c : u32 = 0u;
    for (var i = 1u; i <= n; i = i + 1u) {
        if (d >= sbnd(i)) {
            c = i;
        }
    }
    return c;
}

/// Schattenfaktor des Welt-Punkts: 0.0 = voll im Schatten, 1.0 = frei.
/// `view_d` ist die Sichttiefe (laengs Blick−Z, dieselbe Groesse wie bei
/// den Cluster-Scheiben), `normal` die G-Buffer-Normale.
fn shadow_visibility(world : vec3<f32>, view_d : f32, normal : vec3<f32>) -> f32 {
    let n = u32(sh.params.x);
    if (n == 0u) {
        return 1.0; // Schatten-Pass deaktiviert
    }
    if (view_d < sbnd(0u) || view_d >= sbnd(n)) {
        return 1.0; // hinter der letzten Grenze — kein Schattenwurf
    }
    let c = shadow_cascade(view_d, n);
    let h = sh.light_view_proj[c] * vec4<f32>(world, 1.0);
    let ndc = h.xyz / h.w;
    // Die hochgeladene Matrix ist in y gespiegelt (Speicherung in der
    // Kern-Konvention: Zeile 0 = v 0) — der UV-Bezug spiegelt zurück:
    // uv.y = 0.5 − ndc.y · 0.5 trifft genau den Texel, den der Kern liest.
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return 1.0; // außerhalb der Map — wie der CPU-Kern: kein Eintrag
    }
    // Neigungs-Bias — gespiegeltes depth_bias mit Fallrichtung −light_dir.
    // Er verschiebt die Referenz Richtung Licht (Subtraktion), damit sich
    // flaechennahe Empfaenger nicht selbst schattieren (Acne).
    let toward = normalize(cam.light_dir_time.xyz);
    let ndotl = clamp(dot(normal, toward), 0.0, 1.0);
    let bias = sh.params.y + sh.params.z * (1.0 - ndotl);
    let reference = ndc.z - bias;
    // PCF-Box 3x3: neun Taps im Texelabstand, gleichmaessig gemittelt —
    // der Compare-Sampler (LessEqual: Referenz <= Texel) uebernimmt
    // die vier Texelvergleiche und die bilineare Mischung je Tap.
    let t = 1.0 / f32(textureDimensions(shadow_map).x);
    var sum = 0.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let o = vec2<f32>(f32(dx), f32(dy)) * t;
            // Compare-Sampling mit fester Mip-Stufe 0: coords sind die
            // UV, die Schicht ist der Index, die Referenz der letzte
            // Parameter (textureSampleCompareLevel — die Depth-Form des
            // Hardware-Vergleichs).
            sum = sum + textureSampleCompareLevel(shadow_map, shadow_cmp, uv + o, i32(c), reference);
        }
    }
    return clamp(sum / 9.0, 0.0, 1.0);
}

// ── Punktlicht-Schatten (Shadow 2.0, clustered) ───────────────────────
// Der `d-pshadow`-Pass schreibt je schattierendem Punktlicht sechs
// Gesichter in eine Depth-Array-Map (Schicht = Slot · 6 + Gesicht).
// Alles hier ist die Zug-fuer-Zug-Spiegelung von re_render::pointshadow:
// dieselbe Gesichts-Kaskade (x, dann y, dann z), dieselbe Projektion
// (y-Zeile der Matrix ist beim Upload gespiegelt — der UV-Bezug
// spiegelt wie beim Sonnen-Pass zurueck), derselbe 3x3-Box-PCF gegen
// dieselbe Compare-Richtung.
struct PointShadowUni {
    params : vec4<f32>, // x = Slotanzahl, y = Bias konstant, z = Bias Neigung
};
@group(1) @binding(12) var<storage, read> ps_mats : array<mat4x4<f32>>;
@group(1) @binding(13) var ps_map : texture_depth_2d_array;
@group(1) @binding(14) var ps_cmp : sampler_comparison;
@group(1) @binding(15) var<uniform> psu : PointShadowUni;

/// Dominantes Gesicht der Lichtrichtung — gespiegeltes `face_of`:
/// Achsreihenfolge x, y, z und `>=` entscheiden bei Gleichstand.
fn face_of(rel : vec3<f32>) -> u32 {
    let ax = abs(rel.x);
    let ay = abs(rel.y);
    let az = abs(rel.z);
    if (ax >= ay && ax >= az) {
        if (rel.x >= 0.0) { return 0u; } else { return 1u; }
    }
    if (ay >= az) {
        if (rel.y >= 0.0) { return 2u; } else { return 3u; }
    }
    if (rel.z >= 0.0) { return 4u; } else { return 5u; }
}

/// Schattenfaktor des Welt-Punkts gegen das Atlas-Gesicht des Slots:
/// 0.0 = voll im Schatten, 1.0 = frei. Außerhalb des Gesichts, hinter
/// dem Licht oder ohne Slot-Eintrag gilt frei — exakt die `None`- und
/// Randfaelle des CPU-Kerns (PointShadowFit::visibility).
fn point_visibility(world : vec3<f32>, light_pos : vec3<f32>, slot : u32, normal : vec3<f32>) -> f32 {
    let rel = world - light_pos;
    let face = face_of(rel);
    let layer = slot * 6u + face;
    let h = ps_mats[layer] * vec4<f32>(world, 1.0);
    if (h.w <= 1e-7) {
        return 1.0; // hinter dem Licht — kein Eintrag im Atlas
    }
    let ndc = h.xyz / h.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if (uv.x < 0.0 || uv.x > 1.0 || uv.y < 0.0 || uv.y > 1.0) {
        return 1.0; // außerhalb der Map — wie der Kern: kein Eintrag
    }
    // Neigungs-Bias wie beim Sonnen-Pass: Richtung Licht (Subtraktion),
    // ndotl gegen die Linie zum Licht — nicht zur Fallrichtung.
    let toward = normalize(light_pos - world);
    let ndotl = clamp(dot(normal, toward), 0.0, 1.0);
    let bias = psu.params.y + psu.params.z * (1.0 - ndotl);
    let reference = ndc.z - bias;
    let t = 1.0 / f32(textureDimensions(ps_map).x);
    var sum = 0.0;
    for (var dy = -1; dy <= 1; dy = dy + 1) {
        for (var dx = -1; dx <= 1; dx = dx + 1) {
            let o = vec2<f32>(f32(dx), f32(dy)) * t;
            sum = sum + textureSampleCompareLevel(ps_map, ps_cmp, uv + o, i32(layer), reference);
        }
    }
    return clamp(sum / 9.0, 0.0, 1.0);
}

/// Scheibe einer Sichttiefe — gespiegeltes `ClusterGrid::slice_of`:
/// Grenzen liegen an der *unteren* Scheibe (partition_point), außerhalb
/// der Spanne kein Cluster (-1).
fn slice_of(d : f32) -> i32 {
    let nb = cinfo.n_bounds;
    if (d < bound(cinfo, 0u) || d > bound(cinfo, nb - 1u)) {
        return -1;
    }
    var pp : u32 = 0u;
    for (var i = 0u; i < nb; i = i + 1u) {
        if (bound(cinfo, i) < d) {
            pp = pp + 1u;
        }
    }
    return i32(min(max(pp, 1u) - 1u, cinfo.slices - 1u));
}

/// Summe aller Punktlicht-Beitraege des Pixels (Lambert + quadrati-
/// scher Distanz-Falloff innerhalb der Reichweite). Lichter mit
/// Atlas-Slot multiplizieren zusaetzlich den Punktlicht-Schatten-Term
/// (Shadow 2.0 clustered) — die Cluster-Entscheidung „welches Licht
/// trifft die Zelle“ bleibt unangetastet, der Schatten verfeinert nur
/// den Beitrag je Licht. `world` ist der rekonstruierte Welt-Punkt des
/// Pixels (aus fs_light — der Loop selbst rechnet im View-Raum).
fn cluster_light_sum(coords : vec2<u32>, normal : vec3<f32>, world : vec3<f32>) -> vec3<f32> {
    var sum = vec3<f32>(0.0);
    if (cinfo.light_count == 0u) {
        return sum;
    }
    let depth = textureLoad(gb_depth, vec2<i32>(coords), 0);
    if (depth >= 1.0) {
        return sum; // Hintergrund ohne Geometrie — kein rekonstruierbarer Punkt
    }
    // Sichttiefe aus nicht-linearem Depth rekonstruieren (perspective_rh,
    // Depth 0..1): d = n*f / (f - z*(f - n)).
    let d = cinfo.near * cinfo.far / (cinfo.far - depth * (cinfo.far - cinfo.near));
    let ndc_x = 2.0 * (f32(coords.x) + 0.5) / f32(cinfo.width) - 1.0;
    let ndc_y = 1.0 - 2.0 * (f32(coords.y) + 0.5) / f32(cinfo.height);
    let pv = vec3<f32>(ndc_x * d / cinfo.proj_a, ndc_y * d / cinfo.proj_b, -d);
    let z = slice_of(d);
    if (z < 0) {
        return sum;
    }
    // Kachel mit Randklemme — gespiegeltes `ClusterGrid::locate`.
    let tx = min(coords.x / cinfo.tile_size, cinfo.tiles_x - 1u);
    let ty = min(coords.y / cinfo.tile_size, cinfo.tiles_y - 1u);
    let cell = (u32(z) * cinfo.tiles_y + ty) * cinfo.tiles_x + tx;
    let base = cell * CLUSTER_CAP;
    let n = min(cluster_lights[base], cinfo.light_count);
    for (var k = 1u; k <= n; k = k + 1u) {
        let li = cluster_lights[base + k];
        let L = plights[li].pos_range;
        let v = L.xyz - pv;
        let dist = length(v);
        let t = clamp(1.0 - dist / L.w, 0.0, 1.0);
        let att = t * t;
        if (att > 0.0) {
            let ndl = max(dot(normal, v / max(dist, 1e-7)), 0.0);
            let ci = plights[li].color_intensity;
            var vis = 1.0;
            let sh = plights[li].sh;
            if (psu.params.x > 0.0 && sh.x >= 1.0) {
                vis = point_visibility(world, sh.yzw, u32(sh.x) - 1u, normal);
            }
            sum = sum + ci.rgb * ci.a * att * ndl * vis;
        }
    }
    return sum;
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) vi : u32) -> @builtin(position) vec4<f32> {
    // Spannt das Viewport-Rechteck in einem Dreieck auf (Standard-Trick).
    let pp = vec2<f32>(f32(i32(vi & 1u) * 4 - 1), f32(i32(vi >> 1u) * 4 - 1));
    return vec4<f32>(pp, 0.0, 1.0);
}

/// Die abstrakte surface_at()-Schnittstelle aus ADR-0003: der Lighting-
/// Pass kennt nur diese Abfrage, nicht die Target-Belegung. Heute die
/// MRT-Quelle; eine Visibility-Buffer-Quelle liefert später dieselbe
/// Struktur aus einem ID-Fetch.
struct SurfaceGpu {
    albedo : vec3<f32>,
    metallic : f32,
    roughness : f32,
    normal : vec3<f32>,
    velocity : vec2<f32>,
};

fn surface_at(coords : vec2<u32>) -> SurfaceGpu {
    let t0 = textureLoad(gb0, coords, 0);
    let t1 = textureLoad(gb1, coords, 0);
    let t2 = textureLoad(gb2, coords, 0);
    var s : SurfaceGpu;
    s.albedo = t0.rgb;
    s.metallic = t0.a;
    s.normal = oct_decode(vec2<f32>(t1.x, t1.y));
    s.roughness = t1.z;
    s.velocity = t2.xy;
    return s;
}

// ── Software-GI auf SDF-Basis (M6, Box 2, Live-Stufe) ────────────────
// Der wandernde Kern (Typen vor den Bindings, Code nach ihnen — WGSL
// verlangt Deklaration vor Verwendung):
//@sdf_types

// Der Compute-Pass `cs_sdfgi` sammelt pro Texel eines Niederauflösungs-
// Rasters ein Streuungs-Ergebnis: Welt-Position und Normale rekonstruiert
// er aus G-Buffer-Tiefe und G-Buffer-Normale (dieselbe Kette wie
// fs_light), die Hemisphäre wandert gegen die analytischen
// Distanzprimitive. Der Such- und Sammelkern ist der genaehte
// sdf_common.wgsl — byte-identisch zum Parity-Kernel von sdf.wgsl,
// dessen Tor (tests/sdf.rs) damit auch DIESEN Code gegen die CPU
// beglaubigt. Abweichung zum Punkt-Kernel: kein Selbsttreffer-Index
// (der Ursprung sitzt um origin_offset von der Flaeche abgesetzt),
// dafuer Maskierung ueber die Distanz nicht noetig ist.
// Das Ergebnis ist ein Strahlungs-Raster (RGBA32F, nicht sampelfilterbar
// nach downlevel-Regeln) — fs_light mischt es manuell bilinear ein.
//
// Uniform-Layout (64+16 Bytes, Wortweise):
//   w0 n_prims  w1 gw      w2 gh       w3 scale
//   w4 eps_hit  w5 eps_step w6 tmax    w7 max_steps
//   w8 n_dirs   w9 full_w   w10 full_h w11 enabled (0/1)
//   w12..14 ambient (vec3, 16-Ausrichtung)  w15 strength  w16 origin_offset
//   w17 rt_on (d-rthw: 1 = Sammlung kam vom Hardware-Zweig, dieser
//       Compute-Pass bleibt ohne Store — das Strahlungs-Raster gehört
//       dann dem Upload; 0 = bitgleicher Software-Pfad)
struct GiParams {
    n_prims : u32,
    gw : u32,
    gh : u32,
    scale : u32,
    eps_hit : f32,
    eps_step : f32,
    tmax : f32,
    max_steps : u32,
    n_dirs : u32,
    full_w : u32,
    full_h : u32,
    enabled : f32,
    ambient : vec3<f32>,
    strength : f32,
    origin_offset : f32,
    rt_on : f32,
}

// fs_light liest das Sammel-Raster als texture_2d auf b16; cs_sdfgi
// schreibt es als Storage-Textur auf b19 — eigene Nummern, weil ein
// WGSL-Modul keinen Binding-Punkt doppelt belegen darf. Keine Pipeline
// sieht beide Variablen. b17/b18 braucht nur der Compute-Pass.
@group(1) @binding(16) var gi_tex : texture_2d<f32>;
@group(1) @binding(17) var<uniform> p : GiParams;
@group(1) @binding(18) var<storage, read> prims : array<SdfPrimG>;
@group(1) @binding(19) var gi_out : texture_storage_2d<rgba32float, write>;

//@sdf_common

/// Bilinear-Mischung des Sammel-Rasters auf Vollaufloesungs-Koordinaten
/// (4 textureLoads — Raster und Gewichte folgen dem Texelzentrum-
/// Bezug wie der Rest der Kette).
fn gi_at(coords : vec2<u32>) -> vec3<f32> {
    let gd = vec2<f32>(f32(textureDimensions(gi_tex).x), f32(textureDimensions(gi_tex).y));
    let gmax = vec2<i32>(textureDimensions(gi_tex)) - vec2<i32>(1, 1);
    let u = (f32(coords.x) + 0.5) / f32(p.full_w) * gd.x - 0.5;
    let v = (f32(coords.y) + 0.5) / f32(p.full_h) * gd.y - 0.5;
    let x0 = i32(floor(u));
    let y0 = i32(floor(v));
    let fx = u - f32(x0);
    let fy = v - f32(y0);
    let c00 = textureLoad(gi_tex, vec2<i32>(clamp(x0, 0, gmax.x), clamp(y0, 0, gmax.y)), 0).rgb;
    let c10 = textureLoad(gi_tex, vec2<i32>(clamp(x0 + 1, 0, gmax.x), clamp(y0, 0, gmax.y)), 0).rgb;
    let c01 = textureLoad(gi_tex, vec2<i32>(clamp(x0, 0, gmax.x), clamp(y0 + 1, 0, gmax.y)), 0).rgb;
    let c11 = textureLoad(gi_tex, vec2<i32>(clamp(x0 + 1, 0, gmax.x), clamp(y0 + 1, 0, gmax.y)), 0).rgb;
    return mix(mix(c00, c10, fx), mix(c01, c11, fx), fy);
}

// ── Foxel-Nebel (M6, Box 3) ──────────────────────────────────────────
// Zug-fuer-Zug-Spiegelung von re-render/src/froxel.rs (CPU-Referenz,
// Tap-fuer-Tap-Tor in tests/froxel.rs). Das Raster ist eine 2D-Array-
// Textur (eine Schicht je Tiefenlage — Kopien und Readback laufen über
// den bewaehrten Schicht-Kanal), Zelleninhalt RGBA: rgb = In-Streuung,
// a = Extinktion. Schichtgrenzen quadratisch in der Sichttiefe:
// bound(i) = far·(i/fz)^2 — keine Transzendenten auf der Grenzspur,
// CPU und GPU rechnen bitgleich. Der Injektions-Pass `d-froxel` fuellt
// die Zellen (Hoehen-Dichte, Sonne und Welt-Punktlichter mit HG-Phase
// entlang der Kamerastrahl-Richtung); `fs_light` marschiert vorn nach
// hinten durch die geschnittenen Schichten.
struct FogUni {
    enabled : f32,        // 0
    fx : u32,             // 1  Raster-Achsen
    fy : u32,             // 2
    fz : u32,             // 3
    near : f32,           // 4  lineare Sichttiefe der Kamera
    far : f32,            // 5  (Raster-Reichweite = cinfo.far)
    plane_y : f32,        // 6
    base_density : f32,   // 7
    falloff : f32,        // 8
    extinction : f32,     // 9
    phase_g : f32,        // 10
    sun_intensity : f32,  // 11
    albedo : vec4<f32>,   // 12..15 rgb, a unbenutzt
    ambient : vec4<f32>,  // 16..19 rgb, a unbenutzt
    light_count : u32,    // 20
    fog_start : f32,      // 21
    fog_end : f32,        // 22
    spot_count : u32,     // 23 Kegel-Produzenten (Lichtschächte)
    acc_alpha : f32,      // 24 Mischung in die Vergangenheit (0..1)
    acc_on : f32,         // 25 temporaler Accumulator an?
    acc_reset : f32,      // 26 keine gültige Vergangenheit → hart übernehmen
    pad27 : f32,          // 27
    cloud_on : f32,       // 28 Wolken-Produzent aktiv?
    cloud_base : f32,     // 29 Untergrenze der Hülle
    cloud_top : f32,      // 30 Obergrenze der Hülle
    cloud_band : f32,     // 31 Dicke der weichen Ränder
    cloud_cover : f32,    // 32 Bewölkungsgrad 0..1
    cloud_dens : f32,     // 33 Maximaldichte
    cloud_scale : f32,    // 34 Rastermaß des Basisfeldes
    cloud_g : f32,        // 35 Vorwärts-Asymmetrie der Phase
    cloud_ms : f32,       // 36 Multi-Scatter-Verstärkung
    pad37 : f32,          // 37
    pad38 : f32,          // 38
    pad39 : f32,          // 39 — Albedo auf 16 Bytes ausgerückt
    cloud_albedo : vec4<f32>, // 40..43 rgb, a unbenutzt
    cloud_seed : u32,     // 44 Seed des Noise-Feldes
    wind_on : f32,        // 45 1 = der Wolkenzweig liest die Wind-Verformung
    wind_x : f32,         // 46 Wind-x (m/s)
    wind_z : f32,         // 47 Wind-z (m/s)
    wind_zeit : f32,      // 48 Weltzeit (s) — vorgefaerbt wie im Spiegel
    wind_zieh : f32,      // 49 Zugfaktor 0..1
    wind_streck : f32,    // 50 Streckung 0..3
    wind_risse : f32,     // 51 Rissgrad 0..1
    wirbel_on : u32,      // 52 1 = Wirbelkern setzt ein
    kernx : f32,          // 53 Wirbel-Kern-x (m)
    kernz : f32,          // 54 Wirbel-Kern-z (m)
    staerke : f32,        // 55 Drall (rad, |x| <= 3.2)
    radius : f32,         // 56 Wirbel-Radius (m)
    auge_l : f32,         // 57 Augen-Anteil 0..1
    trichter_l : f32,     // 58 Trichter-Anteil 0..1
    pad59 : f32,          // 59 — Struct-Groesse 60 Woerter = 240 Bytes
}

@group(1) @binding(20) var<uniform> fu : FogUni;

struct FogLightGpu {
    pos_range : vec4<f32>,        // xyz = Welt-Position, w = Reichweite
    color_intensity : vec4<f32>,  // rgb = Farbe, a = Intensitaet
};
@group(1) @binding(21) var<storage, read> fog_lights : array<FogLightGpu>;

/// Kegel-Produzent eines Lichtschachts — Welt-Position + Reichweite,
/// normierte Achse + Innenrand-Cosinus, Farbe + Intensität, Außenrand.
struct FogSpotGpu {
    pos_range : vec4<f32>,        // xyz = Welt-Position, w = Reichweite
    dir_inner : vec4<f32>,        // xyz = Achse (normiert), w = cos_inner
    color_intensity : vec4<f32>,  // rgb = Farbe, a = Intensität
    outer_pad : vec4<f32>,        // x = cos_outer
};
@group(1) @binding(24) var<storage, read> fog_spots : array<FogSpotGpu>;
/// Vergangenheit des Ping-Pong-Rasters (temporaler Accumulator) — wird
/// je Frame gegen `fog_out` getauscht.
@group(1) @binding(25) var fog_prev : texture_2d_array<f32>;
@group(1) @binding(22) var fog_out : texture_storage_2d_array<rgba32float, write>;
@group(1) @binding(23) var fog_tex : texture_2d_array<f32>;

const FOG_PI : f32 = 3.141592653589793;

/// Dichte-Hoehe: exponentieller Falloff ueber `plane_y` mal
/// Naehe-Aufblende — gespiegeltes `fog_density` des Kerns (Klemmen
/// statt Ausloeschung bei entarteter Spanne).
fn fog_density(world : vec3<f32>, d : f32) -> f32 {
    let span = fu.fog_end - fu.fog_start;
    var u : f32 = 1.0;
    if (span > 1e-6) {
        u = clamp((d - fu.fog_start) / span, 0.0, 1.0);
    }
    let e = -fu.falloff * max(world.y - fu.plane_y, 0.0);
    let h = exp(clamp(e, -20.0, 20.0));
    return fu.base_density * (h * u);
}

/// Henyey-Greenstein, normiert — gespiegeltes `fog_hg`.
fn fog_hg(cos_v : f32, g : f32) -> f32 {
    let a = 1.0 - g * g;
    let b = 1.0 + 2.0 * g * cos_v + g * g;
    return a / max(4.0 * FOG_PI * (b * sqrt(b)), 1e-6);
}

/// Kegel-Blende (Lichtschacht): Smoothstep des Achsen-Cosinus zwischen
/// Außen- und Innenrand; entartete Spanne wird zum harten Sprung —
/// gespiegeltes `fog_cone` des Kerns.
fn fog_cone(cos_v : f32, cos_inner : f32, cos_outer : f32) -> f32 {
    let span = cos_inner - cos_outer;
    var t : f32 = 0.0;
    if (span > 1e-6) {
        t = clamp((cos_v - cos_outer) / span, 0.0, 1.0);
    } else if (cos_v >= cos_inner) {
        t = 1.0;
    }
    return t * t * (3.0 - 2.0 * t);
}

/// Bitgenauer Gitter-Hash (Murmur-artige Mischkette) — Zug fuer Zug
/// `cloud_hash` des Kerns: dieselben u32-Operationen in derselben
/// Reihenfolge (u32 rechnet modulo, wie die Rust-`wrapping`-Kette).
fn cloud_hash(ix : i32, iz : i32, seed : u32) -> u32 {
    var n = ((bitcast<u32>(ix) * 0x27d4eb2du) ^ (bitcast<u32>(iz) * 0x165667b1u)) ^ seed;
    n = n ^ (n >> 15u);
    n = n * 0x2c1b3c6du;
    n = n ^ (n >> 12u);
    n = n * 0x297a2d39u;
    n = n ^ (n >> 15u);
    return n;
}

/// Hash-Zellwert 0..1 — die Halfte von `cloud_noise`s Gitterabfrage;
/// gespiegeltes `h` des Kerns (Eingaenge sind immer Ganzzahlen).
fn cloud_hash01(a : f32, b : f32, seed : u32) -> f32 {
    return f32(cloud_hash(i32(a), i32(b), seed) >> 8u) * (1.0 / 16777216.0);
}

/// Wert-Rauschen 0..1: bilinear ueber Smoothstep-Gewichten —
/// gespiegeltes `cloud_noise` des Kerns.
fn cloud_noise(x : f32, z : f32, seed : u32) -> f32 {
    let bx = floor(x);
    let bz = floor(z);
    let fx = x - bx;
    let fz = z - bz;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let a00 = cloud_hash01(bx, bz, seed);
    let a10 = cloud_hash01(bx + 1.0, bz, seed);
    let a01 = cloud_hash01(bx, bz + 1.0, seed);
    let a11 = cloud_hash01(bx + 1.0, bz + 1.0, seed);
    let s0 = a00 + (a10 - a00) * ux;
    let s1 = a01 + (a11 - a01) * ux;
    return s0 + (s1 - s0) * uz;
}

/// Fractal-Feld 0..1: drei Oktaven — gespiegeltes `cloud_fbm` des
/// Kerns (`seed + k` rechnet u32-modulo wie `wrapping_add`).
fn cloud_fbm(x : f32, z : f32, seed : u32) -> f32 {
    var amp = 0.5;
    var freq = 1.0;
    var sum = 0.0;
    var norm = 0.0;
    for (var k = 0u; k < 3u; k = k + 1u) {
        sum = sum + (amp * cloud_noise(x * freq, z * freq, seed + k));
        norm = norm + amp;
        amp = amp * 0.5;
        freq = freq * 2.0;
    }
    return sum / norm;
}

/// Smoothstep mit eigener Klammer — gespiegeltes `cloud_ss` des Kerns.
fn cloud_ss(e0 : f32, e1 : f32, x : f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

/// Dichte der globalen Wolkentoelle in einem Weltpunkt: weiche
/// Schichtmaske mal Bewoelkungsblende des Fractal-Feldes —
/// gespiegeltes `cloud_density` des Kerns (Parameter aus `fu`).
fn cloud_density(w : vec3<f32>) -> f32 {
    let e = max(fu.cloud_band, 1e-3);
    let lower = cloud_ss(fu.cloud_base, fu.cloud_base + e, w.y);
    let upper = 1.0 - cloud_ss(fu.cloud_top - e, fu.cloud_top, w.y);
    let shell = lower * upper;
    let fbm = cloud_fbm(w.x / fu.cloud_scale, w.z / fu.cloud_scale, fu.cloud_seed);
    let cover = clamp((fbm - (1.0 - fu.cloud_cover)) / max(fu.cloud_cover, 0.02), 0.0, 1.0);
    return fu.cloud_dens * (shell * cover);
}

// Waechter-Konstanten der Wolkenverformung — dieselben Werte wie in
// `wolkenform.wgsl` und `re_render::wolkenform`.
const WIND_MIN : f32 = 0.05;
const WIND_REFERENZ : f32 = 20.0;
const EINLAUF : f32 = 0.25;
const STAERKE_MAX : f32 = 3.2;
const DRALL_TORNADO : f32 = 2.4;
const AUGEN_BRUCH : f32 = 0.3;
const TRICHTER_BRUCH : f32 = 0.12;
const RISS_SAMEN : u32 = 913u;
const RISS_STRECK : f32 = 8.0;
const RISS_QUER : f32 = 0.25;

/// Die verformte Huellendichte eines Weltpunkts — Zug-fuer-Zug der
/// Dichtespur von `cs_wolkenform` (Wolkenkasten, zweiter Schlag: der
/// Froxel-Wolkenzweig kennt die Wind-Uniforme): Wirbel-Scherung, Drift,
/// Dehnung im Windrahmen, Riss-Blende, dann Decke, Blenden, Maske.
/// Die Huelle liest er aus den `cloud_*`-Woertern, der Wind aus den
/// `wind_*`- und Wirbel-Woertern — Klammernung wie im Spiegel.
fn wolken_dichte_wind(w : vec3<f32>) -> f32 {
    let sk = fu.cloud_scale;
    let blende = max(fu.cloud_cover, 0.02);
    let px = w.x;
    let py = w.y;
    let pz = w.z;
    var qx = px;
    var qz = pz;
    var auge = 0.0;
    var trichter = 0.0;
    // 1. Der Wirbel — tangentiale Scherung plus radiales Einlaufen.
    if (fu.wirbel_on != 0u) {
        let dx = px - fu.kernx;
        let dz = pz - fu.kernz;
        let r2 = dx * dx + dz * dz;
        if (r2 > 0.0) {
            let r = sqrt(r2);
            let f = max(1.0 - r / fu.radius, 0.0);
            let drall = fu.staerke * f * f;
            let h = drall * r;
            let ein = EINLAUF * r * f * (abs(fu.staerke) / STAERKE_MAX);
            let hr = h / r;
            let er = ein / r;
            qx = px - dz * hr - dx * er;
            qz = pz + dx * hr - dz * er;
        }
        let a = max(1.0 - sqrt(r2) / (fu.radius * AUGEN_BRUCH), 0.0);
        auge = fu.auge_l * a * a;
        let gate = clamp((abs(fu.staerke) - DRALL_TORNADO) / (STAERKE_MAX - DRALL_TORNADO), 0.0, 1.0);
        let t = max(1.0 - sqrt(r2) / (fu.radius * TRICHTER_BRUCH), 0.0);
        trichter = fu.trichter_l * gate * t * t;
    }
    // 2. Der Wind: Drift, Dehnung, Rissblende.
    var loch = 0.0;
    let wl = sqrt(fu.wind_x * fu.wind_x + fu.wind_z * fu.wind_z);
    if (wl > WIND_MIN) {
        let druck = fu.wind_zeit * fu.wind_zieh;
        qx = qx - fu.wind_x * druck;
        qz = qz - fu.wind_z * druck;
        let stark = min(wl / WIND_REFERENZ, 1.0);
        let strain = fu.wind_streck * stark;
        if (strain > 0.0 || fu.wind_risse > 0.0) {
            let ex = fu.wind_x / wl;
            let ez = fu.wind_z / wl;
            let along = ex * qx + ez * qz;
            let quer = 0.0 - ez * qx + ex * qz;
            if (strain > 0.0) {
                let qn = quer / (1.0 + strain);
                qx = ex * along - ez * qn;
                qz = ez * along + ex * qn;
                loch = fu.wind_risse * (0.4 + 0.6 * stark) * clamp((0.5 - cloud_noise(along / (sk * RISS_STRECK), qn / (sk * RISS_QUER), fu.cloud_seed + RISS_SAMEN)) * 2.0, 0.0, 1.0);
            } else {
                loch = fu.wind_risse * (0.4 + 0.6 * stark) * clamp((0.5 - cloud_noise(along / (sk * RISS_STRECK), quer / (sk * RISS_QUER), fu.cloud_seed + RISS_SAMEN)) * 2.0, 0.0, 1.0);
            }
        }
    }
    // 3. Decke lesen, Blenden legen, Schicht maschern.
    let fbm = cloud_fbm(qx / sk, qz / sk, fu.cloud_seed);
    let decke = clamp((fbm - (1.0 - fu.cloud_cover)) / blende, 0.0, 1.0);
    let bedeckung = clamp(decke * (1.0 - loch) * (1.0 - auge) + trichter, 0.0, 1.0);
    let e = max(fu.cloud_band, 1e-3);
    let lower = cloud_ss(fu.cloud_base, fu.cloud_base + e, py);
    let upper = 1.0 - cloud_ss(fu.cloud_top - e, fu.cloud_top, py);
    let shell = lower * upper;
    return fu.cloud_dens * (shell * bedeckung);
}

/// Schichtgrenze `i` — gespiegeltes `bound` des Kerns.
fn fog_bound(i : u32) -> f32 {
    let r = f32(i) / f32(fu.fz);
    return fu.far * (r * r);
}

/// Schicht, die `d` enthaelt (Grenzen selbst gehoeren eine Schicht
/// tiefer) — geschlossene Form des Kern-`slice_of`, beide mit
/// korrekt gerundeter sqrt.
fn fog_slice(d : f32) -> u32 {
    let q = sqrt(clamp(d, 0.0, fu.far) / fu.far) * f32(fu.fz);
    let z = i32(ceil(q)) - 1;
    return u32(clamp(z, 0, i32(fu.fz) - 1));
}

/// Trilineare Abtastung in Raster-Texelkoordinaten (Zellmitten bei
/// +0.5, Rand klemmend) — gespiegeltes `sample` des Kerns.
fn fog_sample(gx : f32, gy : f32, gz : f32) -> vec4<f32> {
    let fxf = f32(fu.fx);
    let fyf = f32(fu.fy);
    let fzf = f32(fu.fz);
    let px = clamp(gx - 0.5, 0.0, fxf - 1.0);
    let py = clamp(gy - 0.5, 0.0, fyf - 1.0);
    let pz = clamp(gz - 0.5, 0.0, fzf - 1.0);
    let i0 = u32(floor(px));
    let j0 = u32(floor(py));
    let k0 = u32(floor(pz));
    let i1 = min(i0 + 1u, fu.fx - 1u);
    let j1 = min(j0 + 1u, fu.fy - 1u);
    let k1 = min(k0 + 1u, fu.fz - 1u);
    let tx = px - f32(i0);
    let ty = py - f32(j0);
    let tz = pz - f32(k0);
    var out = vec4<f32>(0.0);
    for (var kk = 0u; kk < 2u; kk = kk + 1u) {
        let k = select(k0, k1, kk == 1u);
        let wz = select(1.0 - tz, tz, kk == 1u);
        for (var jj = 0u; jj < 2u; jj = jj + 1u) {
            let j = select(j0, j1, jj == 1u);
            let wy = select(1.0 - ty, ty, jj == 1u);
            for (var ii = 0u; ii < 2u; ii = ii + 1u) {
                let i = select(i0, i1, ii == 1u);
                let wx = select(1.0 - tx, tx, ii == 1u);
                let w = wz * (wy * wx);
                out = out + w * textureLoad(fog_tex, vec2<i32>(i32(i), i32(j)), i32(k), 0);
            }
        }
    }
    return out;
}

/// Marsch durch das Raster bis Sichttiefe `dist` entlang des
/// Pixelstrahls (`ndc` = NDC des Pixels — die Rasterachsen-X/Y sind
/// entlang eines Strahls konstant, nur W steigt). Gibt vec4 zurueck:
/// xyz = In-Streuung, w = Transmittanz. Gespiegeltes `march` des
/// Kerns: Mittig-Punkt je Segment, `T ← T·exp(−σ·Δ)`, Abbruch unter
/// 1/255 Restlicht.
fn march_fog(ndc : vec2<f32>, dist : f32) -> vec4<f32> {
    let gx = (ndc.x * 0.5 + 0.5) * f32(fu.fx);
    let gy = (0.5 - ndc.y * 0.5) * f32(fu.fy);
    let zs = fog_slice(dist);
    var sum = vec3<f32>(0.0);
    var t = 1.0;
    for (var z = 0u; z <= zs; z = z + 1u) {
        let d0 = fog_bound(z);
        let d1 = min(fog_bound(z + 1u), dist);
        if (d1 <= d0) {
            continue;
        }
        let dm = 0.5 * (d0 + d1);
        let w = f32(z) + (dm - d0) / (d1 - d0);
        let c = fog_sample(gx, gy, w);
        sum = sum + c.rgb * ((d1 - d0) * t);
        t = t * exp(-(c.a * (d1 - d0)));
        if (t < 1.0 / 255.0) {
            break;
        }
    }
    return vec4<f32>(sum, t);
}

/// Injektion je Zelle: Dichte, Sonne + Lichter mit HG-Phase entlang
/// der Kamerastrahl-Richtung, Extinktion. Zell-Mittelpunkt-Welt wie in
/// `cs_sdfgi` rekonstruiert — linear bound(z)-bis-bound(z+1)-Mitte in
/// nicht-lineares Depth gewandelt (perspective_rh, 0..1).
@compute @workgroup_size(4, 4, 1)
fn cs_froxel(@builtin(global_invocation_id) gid : vec3<u32>) {
    let gx = gid.x;
    let gy = gid.y;
    let gz = gid.z;
    if (gx >= fu.fx || gy >= fu.fy || gz >= fu.fz || fu.enabled <= 0.5) {
        return;
    }
    let ndc_x = (f32(gx) + 0.5) * 2.0 / f32(fu.fx) - 1.0;
    let ndc_y = 1.0 - (f32(gy) + 0.5) * 2.0 / f32(fu.fy);
    let d0 = fog_bound(gz);
    let d1 = fog_bound(gz + 1u);
    let dm = 0.5 * (d0 + d1);
    let zn = fu.far * (dm - fu.near) / (dm * (fu.far - fu.near));
    let wh = cam.inv_view_proj * vec4<f32>(ndc_x, ndc_y, zn, 1.0);
    let world = wh.xyz / wh.w;
    let dens = fog_density(world, dm);
    let eye = cam.eye.xyz;
    let ry = world - eye;
    let rl = length(ry);
    let omega = ry / max(rl, 1e-7);
    let sun = normalize(cam.light_dir_time.xyz);
    let ph = fog_hg(dot(omega, sun), fu.phase_g);
    var sc = fu.ambient.rgb * dens
        + fu.albedo.rgb * (dens * (fu.sun_intensity * ph));
    for (var li = 0u; li < fu.light_count; li = li + 1u) {
        let L = fog_lights[li].pos_range;
        let lv = L.xyz - world;
        let dist = length(lv);
        let tt = clamp(1.0 - dist / L.w, 0.0, 1.0);
        let att = tt * tt;
        if (att > 0.0) {
            let c = fog_hg(dot(omega, lv / max(dist, 1e-7)), fu.phase_g);
            let ci = fog_lights[li].color_intensity;
            let k = dens * (att * c);
            sc = sc + fu.albedo.rgb * (ci.rgb * (ci.a * k));
        }
    }
    // Kegel-Produzenten (Lichtschächte): dieselbe Reichweiten-Spur wie
    // die Lichter, zusätzlich um eine glatte Kegel-Blende geblendet.
    for (var si = 0u; si < fu.spot_count; si = si + 1u) {
        let S = fog_spots[si].pos_range;
        let D = fog_spots[si].dir_inner;
        let lv = S.xyz - world;
        let dist = length(lv);
        let tt = clamp(1.0 - dist / S.w, 0.0, 1.0);
        let att = tt * tt;
        if (att > 0.0) {
            let dl = max(dist, 1e-7);
            let cv = dot(world - S.xyz, normalize(D.xyz)) / dl;
            let cone = fog_cone(cv, D.w, fog_spots[si].outer_pad.x);
            let c = fog_hg(dot(omega, lv / dl), fu.phase_g);
            let ci = fog_spots[si].color_intensity;
            let k = dens * (att * (cone * c));
            sc = sc + fu.albedo.rgb * (ci.rgb * (ci.a * k));
        }
    }
    // Wolken-Produzent: eigene Dichte, eigene Phase (Vorwaerts-
    // streuung), Multi-Scatter als Zusatzterm zur Sonne; die
    // Extinktion traegt beide Dichten — Zug fuer Zug der Wolkenblock
    // von `inject_with_clouds`. Mit Wind liest die Verformung durch
    // `wolken_dichte_wind` (Wolkenkasten, zweiter Schlag).
    var cd = 0.0;
    if (fu.cloud_on > 0.5) {
        if (fu.wind_on > 0.5) {
            cd = wolken_dichte_wind(world);
        } else {
            cd = cloud_density(world);
        }
        if (cd > 0.0) {
            let pc = fog_hg(dot(omega, sun), fu.cloud_g);
            let k = cd * ((fu.sun_intensity * pc) + fu.cloud_ms);
            sc = sc + fu.cloud_albedo.rgb * k;
        }
    }
    var fresh = vec4<f32>(sc, (dens + cd) * fu.extinction);
    // Temporaler Accumulator: die Zelle mischt sich in die
    // Vergangenheit — dieselbe Klammer wie `FroxelGrid::accumulate`.
    // Ohne gültige Vergangenheit (Reset) wird hart übernommen.
    if (fu.acc_on > 0.5) {
        let prevv = textureLoad(fog_prev, vec2<i32>(i32(gx), i32(gy)), i32(gz), 0);
        let blended = prevv + (fresh - prevv) * fu.acc_alpha;
        fresh = select(fresh, blended, fu.acc_reset < 0.5);
    }
    textureStore(fog_out, vec2<i32>(i32(gx), i32(gy)), i32(gz), fresh);
}

@fragment
fn fs_light(@builtin(position) frag : vec4<f32>) -> @location(0) vec4<f32> {
    let coords = vec2<u32>(u32(frag.x), u32(frag.y));
    let s = surface_at(coords);
    // Lambert + konstanter Ambient fuer die gerichtete Sonne, plus die
    // geclusterten Punktlichter. Das Ziel ist ein Float-Target: Werte
    // ueber 1.0 ueberleben bis zum Tone-Mapping — HDR-Beweis der Kette.
    // Die Sonne ist die einzige geschattete Lichtquelle (Shadow 2.0);
    // der Ambient bleibt ungeschwaecht — dafuer gibt es noch kein
    // Ambient-Occlusion, und ein pauschal beschatteter Ambient waere
    // eine Luege ueber die Qualitaet.
    let depth = textureLoad(gb_depth, vec2<i32>(coords), 0);
    var vis = 1.0;
    var world = vec3<f32>(0.0);
    var view_d = 0.0;
    if (depth < 1.0) {
        // Welt-Rekonstruktion aus Clip — dieselbe Kette wie die
        // Sichttiefe des Cluster-Passes: d = n*f / (f - z*(f - n)).
        let d = cinfo.near * cinfo.far / (cinfo.far - depth * (cinfo.far - cinfo.near));
        let ndc_x = 2.0 * (f32(coords.x) + 0.5) / f32(cinfo.width) - 1.0;
        let ndc_y = 1.0 - 2.0 * (f32(coords.y) + 0.5) / f32(cinfo.height);
        let world_h = cam.inv_view_proj * vec4<f32>(ndc_x, ndc_y, depth, 1.0);
        world = world_h.xyz / world_h.w;
        vis = shadow_visibility(world, d, s.normal);
        view_d = d;
    }
    let ndl = max(dot(s.normal, normalize(cam.light_dir_time.xyz)), 0.0);
    let sum = cluster_light_sum(coords, s.normal, world);
    // Indirektes Licht der SDF-GI-Stufe (M6, Box 2): mittlere
    // Einfallstrahlung mal Albedo, Metalle bleiben aussen vor — der
    // diffuse Austausch ist ihre Domäne nicht. Ohne aktiven GI-Pass
    // (enabled = 0) bleibt der Term exakt Null: alte Bilder, neue Kette.
    var ind = vec3<f32>(0.0);
    if (p.enabled > 0.5 && depth < 1.0) {
        ind = gi_at(coords) * (p.strength * (1.0 - s.metallic));
    }
    let c = s.albedo * (vec3<f32>(0.1 + 0.9 * ndl * vis) + sum + ind) * post.light_intensity;
    // Foxel-Nebel (M6, Box 3): Der Marsch durch das Injektions-Raster
    // dimmt das Surface-Bild um die Transmittanz und addiert die
    // In-Streuung. Hintergrund-Pixel (Depth = 1) marschen bis `far` —
    // Atmosphäre wirkt auch ohne Geometrie. Ohne bestellte Stufe
    // (enabled = 0) bleibt der Zweig unbetreten: alte Bilder.
    var fogged = c;
    if (fu.enabled > 0.5) {
        let surf = select(view_d, cinfo.far, depth >= 1.0);
        let ndc_x = 2.0 * (f32(coords.x) + 0.5) / f32(cinfo.width) - 1.0;
        let ndc_y = 1.0 - 2.0 * (f32(coords.y) + 0.5) / f32(cinfo.height);
        let m = march_fog(vec2<f32>(ndc_x, ndc_y), surf);
        fogged = c * m.w + m.xyz;
    }
    return vec4<f32>(fogged, 1.0);
}

// ── GI-Sammel-Pass (M6, Box 2, Live-Stufe) ───────────────────────────
// Je Texel des Niederauflösungs-Rasters: mittlere Fullres-Pixelachse
// des Rasters nehmen, Welt-Punkt und Normale exakt so rekonstruieren
// wie fs_light (Sichttiefe aus Depth, NDC aus cinfo-Vollmaßen,
// inv_view_proj — inklusive desselben Kamera-Jitters, falls temporal
// gejittert wird), Ursprung an der Normalen absetzen und die
// Hemisphäre mit dem genaehten Sammel-Kern abfragen. Hintergrund-Texel
// (Depth = 1) schreiben Schwarz — unsichtbar, weil fs_light dort ohne
// Geometrie ohnehin nichts beleuchtet.
@compute @workgroup_size(8, 8)
fn cs_sdfgi(@builtin(global_invocation_id) gid : vec3<u32>) {
    let gx = gid.x;
    let gy = gid.y;
    if (gx >= p.gw || gy >= p.gh) {
        return;
    }
    var col = vec4<f32>(0.0);
    // d-rthw (rt_on = 1): die Sammlung kam als Upload herein — dieser
    // Pass darf das Raster nicht überschreiben. Mit rt_on = 0 (alle
    // bestellten Pfade) gilt unverändert die Software-Spur.
    if (p.enabled > 0.5 && p.rt_on < 0.5) {
        let sc = p.scale;
        let fx = min(gx * sc + sc / 2u, p.full_w - 1u);
        let fy = min(gy * sc + sc / 2u, p.full_h - 1u);
        let coords = vec2<u32>(fx, fy);
        let depth = textureLoad(gb_depth, vec2<i32>(coords), 0);
        if (depth < 1.0) {
            let s = surface_at(coords);
            let ndc_x = 2.0 * (f32(fx) + 0.5) / f32(cinfo.width) - 1.0;
            let ndc_y = 1.0 - 2.0 * (f32(fy) + 0.5) / f32(cinfo.height);
            let world_h = cam.inv_view_proj * vec4<f32>(ndc_x, ndc_y, depth, 1.0);
            let world = world_h.xyz / world_h.w;
            let pos = world + s.normal * p.origin_offset;
            col = vec4<f32>(sdf_gather_body(pos, 0.0, s.normal), 0.0);
        }
        textureStore(gi_out, vec2<i32>(i32(gid.x), i32(gid.y)), col);
    }
}

// ── Tone-Mapping-Pass (HDR-float → Display-linear → sRGB-Target) ────
// Die Kurven sind Kanal-fuer-Kanal die gespiegelte CPU-Referenz aus
// re_render::hdr (ACES = Narkowicz; AgX folgt, wenn gespiegelt). Das
// Ziel-Format ist Rgba8UnormSrgb — die Hardware uebernimmt das
// sRGB-Encoding, der Shader liefert display-lineare Werte.
@group(0) @binding(0) var hdr_tex : texture_2d<f32>;
@group(0) @binding(1) var<uniform> post_t : Post;

fn tm_reinhard(x : f32) -> f32 {
    return x / (1.0 + x);
}

fn tm_reinhard_ext(x : f32, white : f32) -> f32 {
    let w = max(white, 1e-3);
    return (x * (1.0 + x / (w * w))) / (1.0 + x);
}

fn tm_aces(x : f32) -> f32 {
    // (x*(2.51x+0.03)) / (x*(2.43x+0.59)+0.14) — hdr.rs, Konstanten identisch.
    return (x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14);
}

fn tonemap_channel(x : f32) -> f32 {
    if (x <= 0.0) {
        return 0.0;
    }
    var y : f32;
    if (post_t.curve < 0.5) {
        y = tm_reinhard(x);
    } else if (post_t.curve < 1.5) {
        y = tm_reinhard_ext(x, post_t.white);
    } else {
        y = tm_aces(x);
    }
    return clamp(y, 0.0, 1.0);
}

@fragment
fn fs_tonemap(@builtin(position) frag : vec4<f32>) -> @location(0) vec4<f32> {
    let coords = vec2<u32>(u32(frag.x), u32(frag.y));
    let c = textureLoad(hdr_tex, coords, 0);
    let exposed = c.rgb * post_t.exposure;
    let mapped = vec3<f32>(
        tonemap_channel(exposed.x),
        tonemap_channel(exposed.y),
        tonemap_channel(exposed.z),
    );
    return vec4<f32>(mapped, c.a);
}

// ── Temporaler Upscaler (M5, Desktop-Stufe, FSR2-art) ────────────────
// Gespiegeltes `re_render::tupscale`: interne HDR-Frame (mit Jitter
// gerendert) werden in Display-Auflösung akkumuliert — Reprojektion
// gegen die History, Box-Clamp der Nachbarschaft in YCoCg, exponentielle
// Mischung. Der Kern liefert die Formel-Kette; dieser Pass ist ihre
// Zug-fuer-Zug-Spiegelung, Pixel für Pixel im selben Operations-
// zusammenzug (Klammerung wie im Rust).
struct TemporalUni {
    dims : vec4<f32>, // x = interne/Display-Breite, y = History gültig (0/1), zw = Rand (unused)
    filt : vec4<f32>, // x = blend, y = Box-k, z = Box-Dehnung, w = unused
    jp   : vec4<f32>, // xy = Jitter-Phase des Frames in internen Pixeln (y hoch), zw = unused
};
@group(0) @binding(0) var tup_src : texture_2d<f32>;  // aktueller interner HDR-Frame
@group(0) @binding(1) var tup_hist : texture_2d<f32>; // History in Display-Grösse
@group(0) @binding(2) var<uniform> tup : TemporalUni;
@group(0) @binding(3) var tup_vel : texture_2d<f32>;  // Velocity-Kanal (gb2, RG16F-Werte)

fn rgb_to_ycocg(c : vec3<f32>) -> vec3<f32> {
    let y = 0.25 * c.x + 0.5 * c.y + 0.25 * c.z;
    let co = c.x - c.z;
    let cg = -0.5 * c.x + c.y - 0.5 * c.z;
    return vec3<f32>(y, co, cg);
}

fn ycocg_to_rgb(c : vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        c.x + 0.5 * c.y - 0.5 * c.z,
        c.x + 0.5 * c.z,
        c.x - 0.5 * c.y - 0.5 * c.z,
    );
}

/// Geklemmtes Punkttexel — naechstes Texel einer Float-Koordinate,
/// ueber den Rand hinaus wird wie bei `tup_bilerp` geklemmt.
fn tup_texel(tex : texture_2d<f32>, xi : i32, yi : i32) -> vec3<f32> {
    let dm = textureDimensions(tex);
    let cx = clamp(xi, 0, i32(dm.x) - 1);
    let cy = clamp(yi, 0, i32(dm.y) - 1);
    return textureLoad(tex, vec2<u32>(u32(cx), u32(cy)), 0).rgb;
}

/// Bilineares RGB-Sample in Float-Pixelkoordinaten — gespiegeltes
/// `History::sample_bilinear`: Koordinaten sind Texel-Indizes (Pixel-
/// mittig), über den Rand wird geklemmt, Mischreihenfolge identisch
/// (ab, cd, dann über ty — komponentenweise dieselbe Klammerung).
fn tup_bilerp(tex : texture_2d<f32>, fx : f32, fy : f32) -> vec3<f32> {
    let dm = textureDimensions(tex);
    let cx = clamp(fx, 0.0, f32(dm.x - 1u));
    let cy = clamp(fy, 0.0, f32(dm.y - 1u));
    let x0 = u32(floor(cx));
    let y0 = u32(floor(cy));
    let x1 = min(x0 + 1u, dm.x - 1u);
    let y1 = min(y0 + 1u, dm.y - 1u);
    let tx = cx - f32(x0);
    let ty = cy - f32(y0);
    let a = textureLoad(tex, vec2<u32>(x0, y0), 0).rgb;
    let b = textureLoad(tex, vec2<u32>(x1, y0), 0).rgb;
    let c = textureLoad(tex, vec2<u32>(x0, y1), 0).rgb;
    let d = textureLoad(tex, vec2<u32>(x1, y1), 0).rgb;
    let ab = a + (b - a) * tx;
    let cd = c + (d - c) * tx;
    return ab + (cd - ab) * ty;
}

@fragment
fn fs_tup(@builtin(position) frag : vec4<f32>) -> @location(0) vec4<f32> {
    let x = f32(u32(frag.x));
    let y = f32(u32(frag.y));
    let r = tup.dims.x; // interne Pixel je Display-Pixel (z. B. 0.5 bei 2×)
    // Phasenkorrektur — die Akkumulations-Rasterung ist unjittert: die
    // absolute Jitter-Phase tup.jp des Frames (interne Pixel, NDC-mit-y
    // hoch) zieht den Abtastpunkt im internen Bild gegen; da der
    // Framebuffer y runter zaehlt, wirkt die y-Komponente gegenlaeufig.
    let gx = (x + 0.5) * r - 0.5 + tup.jp.x;
    let gy = (y + 0.5) * r - 0.5 - tup.jp.y;
    // Naechstes internes Texel statt Bilinear-Sample: die Akkumulation
    // SELBST ist der Weichzeichner. Jede Phase punktet auf einem anderen
    // Subpixel, ueber den Jitter-Zyklus gemittelt entsteht das
    // 4×-Supersampling — schaerfer als jede Einzelphase-Bilinearkette.
    let sx = i32(floor(gx + 0.5));
    let sy = i32(floor(gy + 0.5));
    let current = tup_texel(tup_src, sx, sy);
    // Velocity-Kanal des G-Buffers: der Geometrie-Pass schreibt ihn in
    // Render-Pixeln — hier auf Display-Pixel umgerechnet (intern je
    // Display-Pixel ist r, also Display-Pixel = Render-Pixel ÷ r). Der
    // statische Fall liefert null — in der unjitterten Rasterung traegt
    // nur die Objekt-Bewegung die Reprojektion.
    let vel_px = textureLoad(tup_vel, vec2<u32>(u32(max(sx, 0)), u32(max(sy, 0))), 0).rg;
    let vel = vel_px / max(r, 1e-6);
    // Reprojektion — gespiegeltes `TemporalUpscaler::step`:
    // hx = pixel − velocity.
    let hx = x - vel.x;
    let hy = y - vel.y;
    let h_rgb = tup_bilerp(tup_hist, hx, hy);
    // Varianzbox der 3×3-Texel-Nachbarschaft des aktuellen Taps in
    // YCoCg — gespiegeltes RgbBox::from_variance + extended_toward +
    // clamp, Summenreihenfolge identisch.
    var mean = vec3<f32>(0.0);
    for (var k = 0; k < 9; k = k + 1) {
        let dx = (k % 3) - 1;
        let dy = (k / 3) - 1;
        let s = rgb_to_ycocg(tup_texel(tup_src, sx + dx, sy + dy));
        mean = mean + s * (1.0 / 9.0);
    }
    var varc = vec3<f32>(0.0);
    for (var k = 0; k < 9; k = k + 1) {
        let dx = (k % 3) - 1;
        let dy = (k / 3) - 1;
        let s = rgb_to_ycocg(tup_texel(tup_src, sx + dx, sy + dy));
        let dlt = s - mean;
        varc = varc + dlt * dlt * (1.0 / 9.0);
    }
    let stdv = sqrt(varc);
    let h_y = rgb_to_ycocg(h_rgb);
    var bmin = mean - stdv * tup.filt.y;
    var bmax = mean + stdv * tup.filt.y;
    if (tup.filt.z > 0.0) {
        // extended_toward zur History (Jimenez-Trick des Kerns) —
        // komponentenweise dieselben drei Rechenstufen wie die Kern-
        // Schleife ueber die Kanale.
        let ctr = (bmin + bmax) * 0.5;
        let pq = ctr + (h_y - ctr) * tup.filt.z;
        bmin = min(bmin, pq);
        bmax = max(bmax, pq);
    }
    let clipped = ycocg_to_rgb(clamp(h_y, bmin, bmax));
    // Mischung: ungültige History (erster Frame, Reset) geht hart durch.
    let t = select(clamp(tup.filt.x, 0.0, 1.0), 1.0, tup.dims.y <= 0.0);
    let out = clipped + (current - clipped) * t;
    return vec4<f32>(out, 1.0);
}

// ── Licht-Culling als Compute-Pass (M5, Box 2b) ──────────────────────
// Ein Thread pro Cluster: View-Raum-AABB aufbauen (gespiegeltes
// cluster_view_aabb) und jede Licht-Kugel dagegen testen (gespiegelte
// sphere_intersects_aabb). Das ist exakt die Mathematik des CPU-
// Referenzkerns re_render::cluster — der Pixel-Diff- und der
// Listen-Vergleich-Test beweisen die Gleichheit Index-fuer-Index.
// Lichter ueber der Cluster-Kapazitaet fallen deterministisch weg
// (hoechste Index zuerst); die Test-Szene bleibt darunter.
@group(0) @binding(0) var<uniform> cinfo_c : ClusterInfo;
@group(0) @binding(1) var<storage, read> plights_c : array<LightGpu>;
@group(0) @binding(2) var<storage, read_write> cluster_out : array<u32>;

struct ClusterAabb {
    mn : vec3<f32>,
    mx : vec3<f32>,
};

/// View-Raum-AABB des Clusters — konservative Huellzelle ueber beide
/// Scheiben-Tiefen (identisch zur CPU: Ecken bei zn und zf).
fn cluster_aabb(tx : u32, ty : u32, z : u32) -> ClusterAabb {
    let zn = bound(cinfo_c, z);
    let zf = bound(cinfo_c, z + 1u);
    let nx0 = 2.0 * f32(tx) / f32(cinfo_c.tiles_x) - 1.0;
    let nx1 = 2.0 * f32(tx + 1u) / f32(cinfo_c.tiles_x) - 1.0;
    let ny1 = 1.0 - 2.0 * f32(ty) / f32(cinfo_c.tiles_y);
    let ny0 = 1.0 - 2.0 * f32(ty + 1u) / f32(cinfo_c.tiles_y);
    // Startwerte: min sucht ab +Riesig, max sucht ab -Riesig — die
    // echten Eckpunkte (Endlichkeit vorausgesetzt) gewinnen immer,
    // damit ist das identisch zum CPU-splat(f32::MAX/MIN). Literal
    // statt f32.max_value: dieses naga kennt Typ-Konstanten hier nicht.
    var mn = vec3<f32>(1e30);
    var mx = vec3<f32>(-1e30);
    let xs = array<f32, 4>(nx0, nx0, nx1, nx1);
    let ys = array<f32, 4>(ny0, ny1, ny0, ny1);
    let ds = array<f32, 2>(zn, zf);
    for (var e = 0u; e < 4u; e = e + 1u) {
        for (var k = 0u; k < 2u; k = k + 1u) {
            let c = vec3<f32>(
                xs[e] * ds[k] / cinfo_c.proj_a,
                ys[e] * ds[k] / cinfo_c.proj_b,
                -ds[k],
            );
            mn = min(mn, c);
            mx = max(mx, c);
        }
    }
    return ClusterAabb(mn, mx);
}

@compute @workgroup_size(64)
fn cs_cull(@builtin(global_invocation_id) gid : vec3<u32>) {
    let cell = gid.x;
    if (cell >= cinfo_c.tiles_x * cinfo_c.tiles_y * cinfo_c.slices) {
        return;
    }
    // Koordinaten aus dem linearen Index — gespiegeltes coords():
    // x am schnellsten, dann y, dann Scheibe.
    let tx = cell % cinfo_c.tiles_x;
    let ty = (cell / cinfo_c.tiles_x) % cinfo_c.tiles_y;
    let z = cell / (cinfo_c.tiles_x * cinfo_c.tiles_y);
    let bx = cluster_aabb(tx, ty, z);
    let base = cell * CLUSTER_CAP;
    var n : u32 = 0u;
    for (var li = 0u; li < cinfo_c.light_count; li = li + 1u) {
        let L = plights_c[li].pos_range;
        // Kugel-AABB-Test: Distanz zum naechsten Punkt der Zelle.
        let closest = clamp(L.xyz, bx.mn, bx.mx);
        let d = closest - L.xyz;
        if (dot(d, d) <= L.w * L.w) {
            if (n < CLUSTER_CAP - 1u) {
                cluster_out[base + 1u + n] = li;
            }
            n = n + 1u;
        }
    }
    cluster_out[base] = min(n, CLUSTER_CAP - 1u);
}

// ── FSR1 (M5, Box 3): EASU + RCAS ──────────────────────────────────────
// Zug-fuer-Zug-Spiegelung von re-render/src/fsr.rs — AMD FidelityFX
// Super Resolution 1.0, Non-Packed 32-Bit (ffx_fsr1.h, MIT). AMDs
// Naeherungs-Instruktionen (rcp/rsqrt) sind auf beiden Seiten durch
// exakte Division ersetzt, die NaN-Pfade der flachen Gebiete durch
// dieselben Epsilon-Klemmen — CPU und GPU rechnen bitidentisch.
// Eingabe ist display-kodiert (Tonemap + sRGB), wie bei AMD Pflicht.

// Gruppe 0, Bindung 0/1 — dieselbe Konvention wie der Tone-Mapping-Pass:
// jede Pipeline traegt ihr eigenes Layout an Position 0 (die
// Modul-Deklarationen teilen sich die Nummern, die Bind-Groups trennen sie).
@group(0) @binding(0) var up_src: texture_2d<f32>;
@group(0) @binding(1) var<uniform> fsr_con: FsrCon;

/// EASU-Konstanten (FsrEasuCon): sk = sw/dw, sh/dh; ofs = 0.5*sk - 0.5;
/// sharp = FsrRcasCon (Blende -> linear). Ein Uniform fuer beide Passes —
/// das haelt die Gruppe-3-Layouts identisch (max_bind_groups=4).
/// (`ofs` statt `of` — das ist in WGSL ein reserviertes Wort.)
struct FsrCon {
    sk: vec2<f32>,
    ofs: vec2<f32>,
    sharp: f32,
    pad: f32,
};

/// Luma mal 2 — AMDs Mehrkanal-Naeherung in derselben Klammereihenfolge.
fn fsr_luma2(c: vec3<f32>) -> f32 {
    return c.b * 0.5 + (c.r * 0.5 + c.g);
}

/// Gespiegeltes FsrEasuSetF: Richtung/Laenge eines Quadranten.
fn easu_set(dir: ptr<function, vec2<f32>>, len: ptr<function, f32>,
            w: f32, lA: f32, lB: f32, lC: f32, lD: f32, lE: f32) {
    var lenX: f32 = abs(lD - lC);
    lenX = max(lenX, abs(lC - lB));
    lenX = 1.0 / max(lenX, 1e-30);
    let dirX: f32 = lD - lB;
    (*dir).x = (*dir).x + dirX * w;
    lenX = clamp(abs(dirX) * lenX, 0.0, 1.0);
    lenX = lenX * lenX;
    (*len) = (*len) + lenX * w;
    var lenY: f32 = abs(lE - lC);
    lenY = max(lenY, abs(lC - lA));
    lenY = 1.0 / max(lenY, 1e-30);
    let dirY: f32 = lE - lA;
    (*dir).y = (*dir).y + dirY * w;
    lenY = clamp(abs(dirY) * lenY, 0.0, 1.0);
    lenY = lenY * lenY;
    (*len) = (*len) + lenY * w;
}

/// Gespiegeltes FsrEasuTapF: modifizierte Lanczos-2-Naeherung,
/// anisotrop gedreht/gestreckt (ohne sin/rcp/sqrt — reine Polynome).
fn easu_tap(aC: ptr<function, vec3<f32>>, aW: ptr<function, f32>,
            off: vec2<f32>, pp: vec2<f32>, dir: vec2<f32>, len2: vec2<f32>,
            lob: f32, clp: f32, c: vec3<f32>) {
    let ox: f32 = off.x - pp.x;
    let oy: f32 = off.y - pp.y;
    let vx: f32 = (ox * dir.x + oy * dir.y) * len2.x;
    let vy: f32 = (ox * (-dir.y) + oy * dir.x) * len2.y;
    let d2: f32 = min(vx * vx + vy * vy, clp);
    var wB: f32 = (2.0 / 5.0) * d2 + (-1.0);
    var wA: f32 = lob * d2 + (-1.0);
    wB = wB * wB;
    wA = wA * wA;
    wB = (25.0 / 16.0) * wB + (-(25.0 / 16.0 - 1.0));
    let w: f32 = wB * wA;
    (*aC) = (*aC) + c * w;
    (*aW) = (*aW) + w;
}

/// Tap-Laderand wie ein Clamp-Sampler (CPU: dieselbe Klemme).
fn fsr_load(f: vec2<i32>, ox: i32, oy: i32, grenze: vec2<i32>) -> vec3<f32> {
    let tc = clamp(f + vec2<i32>(ox, oy), vec2<i32>(0, 0), grenze);
    return textureLoad(up_src, tc, 0).rgb;
}

@fragment
fn fs_easu(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let sz = textureDimensions(up_src);
    let grenze = vec2<i32>(i32(sz.x) - 1, i32(sz.y) - 1);
    // Position von 'f'; pp ist der gebrochene Rest in der f-Zelle.
    // Achtung: frag.xy ist der PixelMITTELPUNKT (dx+0.5) — die Kette
    // rechnet wie die CPU-Referenz mit dem ganzzahligen Pixelindex.
    let pix = vec2<f32>(floor(frag.x), floor(frag.y));
    var pp = vec2<f32>(pix.x * fsr_con.sk.x + fsr_con.ofs.x,
                       pix.y * fsr_con.sk.y + fsr_con.ofs.y);
    let fp = vec2<f32>(floor(pp.x), floor(pp.y));
    pp = pp - fp;
    let f = vec2<i32>(i32(fp.x), i32(fp.y));
    // 12-Tap-Kernel relativ zu f (b c / e f g h / i j k l / n o).
    let b = fsr_load(f, 0, -1, grenze);
    let c = fsr_load(f, 1, -1, grenze);
    let e = fsr_load(f, -1, 0, grenze);
    let fc = fsr_load(f, 0, 0, grenze);
    let g = fsr_load(f, 1, 0, grenze);
    let h = fsr_load(f, 2, 0, grenze);
    let i = fsr_load(f, -1, 1, grenze);
    let j = fsr_load(f, 0, 1, grenze);
    let k = fsr_load(f, 1, 1, grenze);
    let l = fsr_load(f, 2, 1, grenze);
    let n = fsr_load(f, 0, 2, grenze);
    let o = fsr_load(f, 1, 2, grenze);
    let bL = fsr_luma2(b);
    let cL = fsr_luma2(c);
    let eL = fsr_luma2(e);
    let fL = fsr_luma2(fc);
    let gL = fsr_luma2(g);
    let hL = fsr_luma2(h);
    let iL = fsr_luma2(i);
    let jL = fsr_luma2(j);
    let kL = fsr_luma2(k);
    let lL = fsr_luma2(l);
    let nL = fsr_luma2(n);
    let oL = fsr_luma2(o);

    // Richtung und Laenge ueber die vier Bilinear-Quadranten.
    var dir = vec2<f32>(0.0, 0.0);
    var len: f32 = 0.0;
    easu_set(&dir, &len, (1.0 - pp.x) * (1.0 - pp.y), bL, eL, fL, gL, jL);
    easu_set(&dir, &len, pp.x * (1.0 - pp.y), cL, fL, gL, hL, kL);
    easu_set(&dir, &len, (1.0 - pp.x) * pp.y, fL, iL, jL, kL, nL);
    easu_set(&dir, &len, pp.x * pp.y, gL, jL, kL, lL, oL);

    // Richtung normalisieren (Nullfall -> horizontal), Laenge 0..1 quadrieren.
    let dirR2 = dir.x * dir.x + dir.y * dir.y;
    let zro = dirR2 < (1.0 / 32768.0);
    var dirR: f32 = 1.0 / sqrt(dirR2);
    if (zro) {
        dirR = 1.0;
        dir.x = 1.0;
    }
    dir.x = dir.x * dirR;
    dir.y = dir.y * dirR;
    len = len * 0.5;
    len = len * len;
    // Fenster strecken und die Kante je nach Kantennaehe verschieben.
    let stretch: f32 = (dir.x * dir.x + dir.y * dir.y)
        * (1.0 / max(abs(dir.x), abs(dir.y)));
    let len2 = vec2<f32>(1.0 + (stretch - 1.0) * len, 1.0 + (-0.5) * len);
    let lob: f32 = 0.5 + ((1.0 / 4.0 - 0.04) - 0.5) * len;
    let clp: f32 = 1.0 / lob;

    // Akkumulation in der Tap-Reihenfolge des Originals.
    var aC = vec3<f32>(0.0, 0.0, 0.0);
    var aW: f32 = 0.0;
    easu_tap(&aC, &aW, vec2(0.0, -1.0), pp, dir, len2, lob, clp, b);
    easu_tap(&aC, &aW, vec2(1.0, -1.0), pp, dir, len2, lob, clp, c);
    easu_tap(&aC, &aW, vec2(-1.0, 1.0), pp, dir, len2, lob, clp, i);
    easu_tap(&aC, &aW, vec2(0.0, 1.0), pp, dir, len2, lob, clp, j);
    easu_tap(&aC, &aW, vec2(0.0, 0.0), pp, dir, len2, lob, clp, fc);
    easu_tap(&aC, &aW, vec2(-1.0, 0.0), pp, dir, len2, lob, clp, e);
    easu_tap(&aC, &aW, vec2(1.0, 1.0), pp, dir, len2, lob, clp, k);
    easu_tap(&aC, &aW, vec2(2.0, 1.0), pp, dir, len2, lob, clp, l);
    easu_tap(&aC, &aW, vec2(2.0, 0.0), pp, dir, len2, lob, clp, h);
    easu_tap(&aC, &aW, vec2(1.0, 0.0), pp, dir, len2, lob, clp, g);
    easu_tap(&aC, &aW, vec2(1.0, 2.0), pp, dir, len2, lob, clp, o);
    easu_tap(&aC, &aW, vec2(0.0, 2.0), pp, dir, len2, lob, clp, n);

    // Normieren und an die naechsten 2x2 (f, g, j, k) klemmen (Dering).
    let min4 = min(min(min(fc, g), j), k);
    let max4 = max(max(max(fc, g), j), k);
    let cOut = clamp(aC / aW, min4, max4);
    return vec4<f32>(cOut, 1.0);
}

// RCAS teilt sich Gruppe 3 und dasselbe Layout mit EASU (Quelle +
// FsrCon): das Bind-Group-Objekt des RCAS-Passes tauscht nur die
// Quelle — binding 0 haelt dann das EASU-Zwischenbild.

/// Randklemme wie ein Clamp-Sampler (CPU: dieselbe Klemme).
fn rcas_load(p: vec2<i32>, grenze: vec2<i32>) -> vec3<f32> {
    return textureLoad(up_src, clamp(p, vec2<i32>(0, 0), grenze), 0).rgb;
}

@fragment
fn fs_rcas(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let sz = textureDimensions(up_src);
    let grenze = vec2<i32>(i32(sz.x) - 1, i32(sz.y) - 1);
    let q = vec2<i32>(i32(frag.x), i32(frag.y));
    // 5-Punkt-Kreuz: b oben, d links, e Mitte, f rechts, h unten.
    let b = rcas_load(q + vec2(0, -1), grenze);
    let d = rcas_load(q + vec2(-1, 0), grenze);
    let e = rcas_load(q, grenze);
    let f = rcas_load(q + vec2(1, 0), grenze);
    let hh = rcas_load(q + vec2(0, 1), grenze);
    let mn4 = min(min(min(b, d), f), hh);
    let mx4 = max(max(max(b, d), f), hh);
    // Begrenzer: wie weit darf der Lobe, ohne 0..1 zu verlassen?
    // (Epsilon-Klemmen spiegeln die CPU-Seite; trifft nur exakt 0/1.)
    let hitMin = min(mn4, e) * (1.0 / max(4.0 * mx4, vec3(1e-30)));
    let hitMax = (1.0 - max(mx4, e)) * (1.0 / min(4.0 * mn4 + (-4.0), vec3(-1e-30)));
    let lobe = max(-hitMin, hitMax);
    // FSR_RCAS_LIMIT = 0.25 - 1/16 = 0.1875, mal Blende (FsrRcasCon).
    let lobeF: f32 = max(-0.1875, min(max(max(lobe.x, lobe.y), lobe.z), 0.0)) * fsr_con.sharp;
    let rcpL: f32 = 1.0 / (4.0 * lobeF + 1.0);
    let o = (lobeF * b + lobeF * d + lobeF * hh + lobeF * f + e) * rcpL;
    return vec4<f32>(o, 1.0);
}

// ── GPU-getriebener Draw-Pfad (M5, Box 3) ────────────────────────────
// Referenz: re-render::gdr (CPU-Kern, gespiegelte Entscheidungen).
// Schicht 1: cs_gdr prueft je Instanz Frustum und Hi-Z und kompaktiert
// Sichtbare in die Mesh-Schubladen des Indirect-Arg-Buffers (atomicAdd
// auf dem 2. Feld = instance_count). Schicht 2: der Geometrie-Pass
// zeichnet pro Mesh genau einen indirecten Aufruf aus demselben Buffer.
// Schicht 3: cs_hiz baut am Frameende die Min-Tiefen-Pyramide aus dem
// G-Buffer-Depth — der Naechstframe cullt dagegen (ein Frame spaeter wie
// bei UE4; Frame 1 ist wegen initialisierter 1.0-Pyramide konservativ
// durchlaessig). Die Pyramide wird frameuebergreifend gelesen, darum
// haengt sie im Render-Graph nur als Schreiber an d-geometry.
//
// Bindless-Abweichung (dokumentiert): wgpu kennt kein echtes Bindless;
// die Instanz-Tabelle im Storage-Buffer ist der portable Ersatz —
// Materialwerte liegen je Instanz direkt darin.

struct GdrInst {
    world : mat4x4<f32>,
    aabb_c : vec4<f32>, // xyz = Welt-Zentrum der konservativen Huelle
    aabb_h : vec4<f32>, // xyz = halbe Ausdehnung (CPU: gdr::mesh_bounds)
    albedo : vec4<f32>,   // rgb = Albedo (linear), a = Metallic
    params : vec4<f32>,   // x = Roughness, y = Material-ID/255
    mesh : u32,
    _p0 : u32,
    _p1 : u32,
    _p2 : u32,
};

struct GdrCmd {
    view_proj : mat4x4<f32>,
    size : vec2<f32>,       // interne Zielgroesse (Raster des Culling-Depth)
    hiz_eps : f32,          // Okklusions-Marge (ueblich: negativ, z. B. -0.01)
    n_instances : u32,
    n_mesh : u32,
    hiz_max_mip : u32,
    _pa : u32,
    _pb : u32,
};

// Feld-Layout = DrawIndexedIndirectArgs (20 Byte, dichte Records — so
// liest die API sie beim Multi-Draw). atomic-Felder sind 4-justiert;
// die GPU erhoht nur instance_count (atomicAdd), den Rest schreibt der
// Aufruhr als Frame-Initial. Der Readback-Spiegel liest 20-Byte-Schritte.
struct GdrArgW {
    index_count : atomic<u32>,
    instance_count : atomic<u32>,
    first_index : atomic<u32>,
    base_vertex : atomic<i32>,
    first_instance : atomic<u32>,
};

@group(0) @binding(0) var<uniform> gcmd : GdrCmd;
@group(0) @binding(1) var<storage, read_write> gdr_args : array<GdrArgW>;
@group(0) @binding(2) var<storage, read> gdr_table : array<GdrInst>;
@group(0) @binding(3) var<storage, read_write> gdr_list : array<u32>;
@group(0) @binding(4) var gdr_hiz : texture_2d<f32>;
// Listenanfang je Mesh-Schublade als Storage (16 Einträge): der
// Uniform-Adressraum verlangt 16-Byte-Schrittweite fuer Arrays — im
// Storage bleibt es bei 4, und die Indizierung bleibt direkt.
@group(0) @binding(5) var<storage, read> gdr_bases : array<u32>;

// Zeile i einer Spalten-Matrix (glam-Konvention clip = M·v).
fn gdr_row(m : mat4x4<f32>, i : u32) -> vec4<f32> {
    return vec4<f32>(m[0u][i], m[1u][i], m[2u][i], m[3u][i]);
}

// Konservative AABB-gegen-Ebene-Pruefung wie re_render::cull: innen,
// wenn die signed distance des Zentrums nicht hinter der Kugel mit
// Radius |n|·half liegt. Skalierung der Ebene (normalisiert vs. nicht)
// ist vergleichs-invariant.
fn gdr_plane(p : vec4<f32>, c : vec3<f32>, h : vec3<f32>) -> bool {
    let n = p.xyz;
    let dist = dot(n, c) + p.w;
    let r = abs(n.x) * h.x + abs(n.y) * h.y + abs(n.z) * h.z;
    return dist >= -r;
}

// log2 der Fensterkante, aufgerundet — identisch zur CPU-Formel.
fn gdr_level_for(w : u32, h : u32) -> u32 {
    let m = max(max(w, h), 1u);
    return (31u - countLeadingZeros(m)) + select(0u, 1u, (m & (m - 1u)) != 0u);
}

@compute @workgroup_size(64)
fn cs_gdr(@builtin(global_invocation_id) gid : vec3<u32>) {
    let id = gid.x;
    if (id >= gcmd.n_instances) {
        return;
    }
    let inst = gdr_table[id];
    // Die Huelle liegt je Instanz vorgegeben in der Tabelle — dieselben
    // Werte, die der CPU-Kern aus `gdr::mesh_bounds` einsammelt.
    let c = inst.aabb_c.xyz;
    let h = inst.aabb_h.xyz;
    // Sechs Frustum-Ebenen (Gribb/Hartmann) in CPU-Reihenfolge.
    let r0 = gdr_row(gcmd.view_proj, 0u);
    let r1 = gdr_row(gcmd.view_proj, 1u);
    let r2 = gdr_row(gcmd.view_proj, 2u);
    let r3 = gdr_row(gcmd.view_proj, 3u);
    var vis = gdr_plane(r3 + r0, c, h) && gdr_plane(r3 - r0, c, h)
        && gdr_plane(r3 + r1, c, h) && gdr_plane(r3 - r1, c, h)
        && gdr_plane(r3 + r2, c, h) && gdr_plane(r3 - r2, c, h);
    // Okklusion: Bildschirm-Fenster des AABB, Level aus der Fenster-
    // groesse, 3×3-Minimum der Pyramide um die obere linke Ecke. Eine
    // Ecke hinter der Kamera oder ein Fenster ueber den Rand hinaus
    // laesst keinen Beweis zu — konservativ sichtbar bleiben.
    if (vis) {
        var mnx =  1e30;
        var mxx = -1e30;
        var mny =  1e30;
        var mxy = -1e30;
        var nearz = 1e30;
        for (var k = 0u; k < 8u; k = k + 1u) {
            let corner = c + vec3<f32>(
                select(-h.x, h.x, (k & 1u) != 0u),
                select(-h.y, h.y, (k & 2u) != 0u),
                select(-h.z, h.z, (k & 4u) != 0u),
            );
            let clip = gcmd.view_proj * vec4<f32>(corner, 1.0);
            if (clip.w <= 0.0) {
                vis = true; // Kameraebene geschnitten: kein Beweis
                break;
            }
            let ndc = clip.xyz / clip.w;
            mnx = min(mnx, ndc.x);
            mxx = max(mxx, ndc.x);
            mny = min(mny, ndc.y);
            mxy = max(mxy, ndc.y);
            nearz = min(nearz, ndc.z);
            if (k == 7u) {
                // Fenster in Pixeln (Framebuffer-Zaehlung, y von oben).
                let fx0 = (mnx * 0.5 + 0.5) * gcmd.size.x;
                let fx1 = (mxx * 0.5 + 0.5) * gcmd.size.x;
                let fy0 = (0.5 - mxy * 0.5) * gcmd.size.y;
                let fy1 = (0.5 - mny * 0.5) * gcmd.size.y;
                let sw = u32(gcmd.size.x);
                let sh = u32(gcmd.size.y);
                if (fx0 >= 0.0 && fy0 >= 0.0 && fx1 <= gcmd.size.x && fy1 <= gcmd.size.y) {
                    let x0 = u32(fx0);
                    let x1 = min(u32(ceil(fx1)), sw);
                    let y0 = u32(fy0);
                    let y1 = min(u32(ceil(fy1)), sh);
                    let fw = max(1u, x1 - x0);
                    let fh = max(1u, y1 - y0);
                    let limit = nearz + gcmd.hiz_eps;
                    // Konservativer Beweis in Richtung Hierarchie: auf dem
                    // Level des Fensters AND ueber das deckende Texel-
                    // Rechteck; gilt es, eine Stufe tiefer weiter — Partielle
                    // Texel koennen durch Nachbarn im Knoten verdeckt
                    // erscheinen, der Beweis waere auf grober Raste falsch.
                    // Auf Level 0 zaehlt schliesslich jedes Pixel einzeln.
                    // Ein Scheitern auf irgendeiner Stufe haelt sichtbar;
                    // grosse Fenster ( uber 4096 Pixel) werden auf Level 0
                    // nicht bewiesen — auch dann bleibt es konservativ
                    // sichtbar. Der Kern `ScreenWindow::occluded_by`
                    // spiegelt Zug um Zug.
                    var occl = true;
                    var m = min(gdr_level_for(fw, fh), gcmd.hiz_max_mip);
                    while (occl && m >= 1u) {
                        let tx0 = x0 >> m;
                        let ty0 = y0 >> m;
                        let tx1 = (x0 + fw - 1u) >> m;
                        let ty1 = (y0 + fh - 1u) >> m;
                        var all = true;
                        for (var ty = ty0; ty <= ty1; ty = ty + 1u) {
                            for (var tx = tx0; tx <= tx1; tx = tx + 1u) {
                                if (textureLoad(gdr_hiz, vec2<i32>(i32(tx), i32(ty)), i32(m)).x > limit) {
                                    all = false;
                                }
                            }
                        }
                        occl = all;
                        m = m - 1u;
                    }
                    if (occl) {
                        if (fw * fh > 4096u) {
                            occl = false;
                        } else {
                            var all0 = true;
                            for (var py = y0; py < y0 + fh; py = py + 1u) {
                                for (var px = x0; px < x0 + fw; px = px + 1u) {
                                    if (textureLoad(gdr_hiz, vec2<i32>(i32(px), i32(py)), 0).x > limit) {
                                        all0 = false;
                                    }
                                }
                            }
                            occl = all0;
                        }
                    }
                    if (occl) {
                        vis = false;
                    }
                }
            }
        }
    }
    if (vis) {
        // Direkt in die eigene Schublade: Basis aus der Uniform, Stelle
        // aus dem atomaren Hochzaehler — die Fuellreihenfolge ist damit
        // nicht deterministisch, die Menge je Schublade schon (wie beim
        // Vorbild). CPU-Gegenstueck vergleicht darum als Menge.
        let base = gdr_bases[inst.mesh];
        let cnt = atomicAdd(&gdr_args[inst.mesh].instance_count, 1u);
        gdr_list[base + cnt] = id;
    }
}

// ── Meshlet-Pfad (M19, Box 1) ─────────────────────────────────────────
// Referenz: re-render::meshlet (CPU-Kern, gespiegelte Entscheidungen).
// Dieselben drei Schichten wie beim Getrieben-Pfad M5, nur eine Fein-
// stufe tiefer: Schublade ist das Meshlet, nicht das Mesh. cs_msl
// prueft je (Instanz, Meshlet)-Paar — erst die Instanz-Huelle gegen den
// Frustum (faellt sie, fallen konservativ alle ihre Meshlets; KEIN
// Hi-Z auf Instanzebene, die Kugel-Fenster der Meshlets halten andere
// Nah-Tiefe als die Quader-Huelle, ein Aus hier waere ein False-
// Negative), dann je Meshlet Welt-Kugel gegen Frustum und Fenster gegen
// Pyramide — Zug um Zug zu `re_render::meshlet::cull`. Die Geometrie-
// Pass-Shader des Getrieben-Pfads dienen unveraendert mit: sie lesen
// Material ueber die Liste, und die Liste traegt hier dieselben
// Instanz-IDs — Kanal-Paritaet folgt damit aus der Bauart.

struct MslDesc {
    index_offset : u32,   // absolut in den Meshlet-Index-Pool
    tri_count : u32,
    _p0 : u32,
    _p1 : u32,
    sphere : vec4<f32>,   // xyz = Mittelpunkt (mesh-lokal), w = Radius
};

struct MslMesh {
    first_msl : u32,      // erstes Meshlet dieses Meshes
    n_msl : u32,
    list_first : u32,     // Listenanfang des ersten Meshlets (Praefix)
    count : u32,          // Instanzen dieses Meshes = Schubladen-Kapazitaet
};

struct MslCmd {
    view_proj : mat4x4<f32>,
    size : vec2<f32>,       // interne Zielgroesse (Raster des Culling-Depth)
    hiz_eps : f32,          // Okklusions-Marge (ueblich: negativ, z. B. -0.01)
    n_instances : u32,
    n_msl : u32,            // Meshlets gesamt (Groesse von args und desc)
    hiz_max_mip : u32,
    _pa : u32,
    _pb : u32,              // Fuellmaterial: Struct auf 112 Byte
};

@group(0) @binding(0) var<uniform> mcmd : MslCmd;
// Dieselben 20-Byte-Records wie beim Vorbild; der Geometrie-Pass liest
// sie als DrawIndexedIndirectArgs, cs_msl erhoht nur instance_count.
@group(0) @binding(1) var<storage, read_write> msl_args : array<GdrArgW>;
// Instanz-Tabelle = die des Getrieben-Pfads (gleiches Binding, gleicher
// Buffer); Mesh-Schublade ist hier das Feld `mesh` in MslMesh.
@group(0) @binding(2) var<storage, read> msl_table : array<GdrInst>;
@group(0) @binding(3) var<storage, read_write> msl_list : array<u32>;
@group(0) @binding(4) var msl_hiz : texture_2d<f32>;
@group(0) @binding(5) var<storage, read> msl_desc : array<MslDesc>;
@group(0) @binding(6) var<storage, read> msl_mesh : array<MslMesh>;

// Kugel gegen Ebene, vergleichs-invariant wie `gdr_plane`: innen, wenn
// die signed distance des Zentrums nicht hinter der Ebene mal Kugel-
// radius liegt. Ebene unnormalisiert erlaubt (laengennormiert).
fn msl_sphere(p : vec4<f32>, c : vec3<f32>, r : f32) -> bool {
    let dist = dot(p.xyz, c) + p.w;
    return dist >= -length(p.xyz) * r;
}

@compute @workgroup_size(64)
fn cs_msl(@builtin(global_invocation_id) gid : vec3<u32>) {
    let id = gid.x;
    if (id >= mcmd.n_instances) {
        return;
    }
    let inst = msl_table[id];
    // Frustum vorab je Instanz an der Huelle — fruehes Aus, konservativ
    // (eine enthaltene Kugel kann dann nicht uebrig bleiben).
    let c = inst.aabb_c.xyz;
    let h = inst.aabb_h.xyz;
    let r0 = gdr_row(mcmd.view_proj, 0u);
    let r1 = gdr_row(mcmd.view_proj, 1u);
    let r2 = gdr_row(mcmd.view_proj, 2u);
    let r3 = gdr_row(mcmd.view_proj, 3u);
    if (!(gdr_plane(r3 + r0, c, h) && gdr_plane(r3 - r0, c, h)
        && gdr_plane(r3 + r1, c, h) && gdr_plane(r3 - r1, c, h)
        && gdr_plane(r3 + r2, c, h) && gdr_plane(r3 - r2, c, h))) {
        return;
    }
    // Konservative Skalen-Obergrenze (laengste Basis-Spalte) — Zug um
    // Zug wie `scl` im CPU-Kern.
    let scl = max(
        max(length(inst.world[0].xyz), length(inst.world[1].xyz)),
        length(inst.world[2].xyz),
    );
    let mr = msl_mesh[inst.mesh];
    for (var m = 0u; m < mr.n_msl; m = m + 1u) {
        let k = mr.first_msl + m;
        let d = msl_desc[k];
        let wc = (inst.world * vec4<f32>(d.sphere.xyz, 1.0)).xyz;
        let r = d.sphere.w * scl;
        if (!(msl_sphere(r3 + r0, wc, r) && msl_sphere(r3 - r0, wc, r)
            && msl_sphere(r3 + r1, wc, r) && msl_sphere(r3 - r1, wc, r)
            && msl_sphere(r3 + r2, wc, r) && msl_sphere(r3 - r2, wc, r))) {
            continue;
        }
        // Okklusion: Bildschirm-Fenster der Kugel (= AABB der Kugel),
        // konservativer Pyramiden-Beweis Zug um Zug zu cs_gdr und zum
        // Kern `ScreenWindow::occluded_by`. Kein Fenster (Kameraebene,
        // ueber den Rand) haelt konservativ sichtbar.
        var vis = true;
        var mnx =  1e30;
        var mxx = -1e30;
        var mny =  1e30;
        var mxy = -1e30;
        var nearz = 1e30;
        for (var q = 0u; q < 8u; q = q + 1u) {
            let corner = wc + vec3<f32>(
                select(-r, r, (q & 1u) != 0u),
                select(-r, r, (q & 2u) != 0u),
                select(-r, r, (q & 4u) != 0u),
            );
            let clip = mcmd.view_proj * vec4<f32>(corner, 1.0);
            if (clip.w <= 0.0) {
                vis = true;
                break;
            }
            let ndc = clip.xyz / clip.w;
            mnx = min(mnx, ndc.x);
            mxx = max(mxx, ndc.x);
            mny = min(mny, ndc.y);
            mxy = max(mxy, ndc.y);
            nearz = min(nearz, ndc.z);
            if (q == 7u) {
                let fx0 = (mnx * 0.5 + 0.5) * mcmd.size.x;
                let fx1 = (mxx * 0.5 + 0.5) * mcmd.size.x;
                let fy0 = (0.5 - mxy * 0.5) * mcmd.size.y;
                let fy1 = (0.5 - mny * 0.5) * mcmd.size.y;
                let sw = u32(mcmd.size.x);
                let sh = u32(mcmd.size.y);
                if (fx0 >= 0.0 && fy0 >= 0.0 && fx1 <= mcmd.size.x && fy1 <= mcmd.size.y) {
                    let x0 = u32(fx0);
                    let x1 = min(u32(ceil(fx1)), sw);
                    let y0 = u32(fy0);
                    let y1 = min(u32(ceil(fy1)), sh);
                    let fw = max(1u, x1 - x0);
                    let fh = max(1u, y1 - y0);
                    let limit = nearz + mcmd.hiz_eps;
                    var occl = true;
                    var lv = min(gdr_level_for(fw, fh), mcmd.hiz_max_mip);
                    while (occl && lv >= 1u) {
                        let tx0 = x0 >> lv;
                        let ty0 = y0 >> lv;
                        let tx1 = (x0 + fw - 1u) >> lv;
                        let ty1 = (y0 + fh - 1u) >> lv;
                        var all = true;
                        for (var ty = ty0; ty <= ty1; ty = ty + 1u) {
                            for (var tx = tx0; tx <= tx1; tx = tx + 1u) {
                                if (textureLoad(msl_hiz, vec2<i32>(i32(tx), i32(ty)), i32(lv)).x > limit) {
                                    all = false;
                                }
                            }
                        }
                        occl = all;
                        lv = lv - 1u;
                    }
                    if (occl) {
                        if (fw * fh > 4096u) {
                            occl = false;
                        } else {
                            var all0 = true;
                            for (var py = y0; py < y0 + fh; py = py + 1u) {
                                for (var px = x0; px < x0 + fw; px = px + 1u) {
                                    if (textureLoad(msl_hiz, vec2<i32>(i32(px), i32(py)), 0).x > limit) {
                                        all0 = false;
                                    }
                                }
                            }
                            occl = all0;
                        }
                    }
                    if (occl) {
                        vis = false;
                    }
                }
            }
        }
        if (vis) {
            // In die Meshlet-Schublade: Praefix + m * Kapazitaet, Stelle
            // aus dem atomaren Hochzaehler — Fuellreihenfolge undeter-
            // ministisch, Menge je Schublade deterministisch (Vorbild).
            let base = mr.list_first + m * mr.count;
            let cnt = atomicAdd(&msl_args[k].instance_count, 1u);
            msl_list[base + cnt] = id;
        }
    }
}

// ── Hi-Z-Pyramide: 2×2-Min-Reduktion je Level ────────────────────────
// Level 0 ist eine 1:1-Kopie des G-Buffer-Depth (der Abwaerts-Beweis in
// `cs_gdr` liest Level 0 pixelgenau — ohne Fuellung traege sie die
// initiale 1.0 und verdeckte nichts); Level 1 liest das Depth direkt,
// groessere Levels die Pyramide selbst (Level L-1). Ungerade Kanten
// lesen das Rand-Texel doppelt — am Minimum nichts aendernd, identisch
// zur CPU-Reduktion `HiZPyramid::build_from_depth`.
struct HizUni {
    dims : vec2<f32>, // Level-0-Kantenlaenge
    level : u32,      // zu schreibendes Level (>= 0)
    _pa : u32,
    _pb : u32,
    _pc : u32, // Fuellmaterial: vec2-Alignment macht den Struct 24 Byte
};

@group(0) @binding(0) var<uniform> hzu : HizUni;
@group(0) @binding(1) var d_src : texture_depth_2d;
// Ziel-Level als eigenes View je Bind-Group: eine Storage-Binding statt
// dreizehn — die Adapter-Limits (downlevel: 4 Storage-Texturen je
// Stage) erlauben die Ketten-Fassung nicht, und der View trägt die
// Level-Auswahl ohnehin schon.
@group(0) @binding(2) var hz_out : texture_storage_2d<r32float, write>;
@group(0) @binding(3) var p_src : texture_2d<f32>;

fn hiz_src(a : i32, b : i32) -> f32 {
    if (hzu.level == 1u) {
        return textureLoad(d_src, vec2<i32>(a, b), 0);
    }
    return textureLoad(p_src, vec2<i32>(a, b), i32(hzu.level) - 1).x;
}

fn hiz_level_dim(d0 : u32, l : u32) -> u32 {
    // wgpu-Mip-Treue (BUG-001): Level l ist max(1, d0 >> l) — Floor,
    // nicht ceil. Die Dispatch- und Schreibgrenzen halten sich sonst
    // an eine Pyramidenform, die es auf dem Device nicht gibt.
    return max(1u, d0 >> l);
}

@compute @workgroup_size(8, 8)
fn cs_hiz(@builtin(global_invocation_id) gid : vec3<u32>) {
    let l = hzu.level;
    let w0 = u32(hzu.dims.x);
    let h0 = u32(hzu.dims.y);
    if (l == 0u) {
        // Level 0: Tiefen-Kopie Zug um Zug.
        if (gid.x >= w0 || gid.y >= h0) {
            return;
        }
        let pq = vec2<i32>(i32(gid.x), i32(gid.y));
        textureStore(hz_out, pq, vec4<f32>(textureLoad(d_src, pq, 0)));
        return;
    }
    if (gid.x >= hiz_level_dim(w0, l) || gid.y >= hiz_level_dim(h0, l)) {
        return;
    }
    let ws = hiz_level_dim(w0, l - 1u);
    let hs = hiz_level_dim(h0, l - 1u);
    let ax = min(i32(gid.x * 2u), i32(ws) - 1);
    let ay = min(i32(gid.y * 2u), i32(hs) - 1);
    let bx = min(ax + 1, i32(ws) - 1);
    let by = min(ay + 1, i32(hs) - 1);
    var m = hiz_src(ax, ay);
    m = min(m, hiz_src(bx, ay));
    m = min(m, hiz_src(ax, by));
    m = min(m, hiz_src(bx, by));
    textureStore(hz_out, vec2<i32>(i32(gid.x), i32(gid.y)), vec4<f32>(m));
}

// ── Geometrie-Pass des Getrieben-Pfads ────────────────────────────────
// Dieselben Vertex-Attribute und dieselben G-Buffer-Kanale wie der
// klassisch-per-Batch-Pass — nur kommt die Transformations- und
// Materialquelle aus der Instanz-Tabelle, adressiert ueber die
// sichtbaren Listen. Die Positions-Huelle haelt wie im klassischen
// Pfad statisch 0 (Velocity).
@group(1) @binding(0) var<storage, read> gdr_table_g : array<GdrInst>;
@group(1) @binding(1) var<storage, read> gdr_list_g : array<u32>;

struct GdrOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) nrm : vec3<f32>,
    @location(1) @interpolate(flat) albedo : vec4<f32>, // rgb + Metallic
    @location(2) @interpolate(flat) params : vec4<f32>, // x Roughness, y ID/255
};

@vertex
fn vs_geometry_gdr(i : VsIn, @builtin(instance_index) ii : u32) -> GdrOut {
    var o : GdrOut;
    // Tabelle und Liste liest nur der Vertex-Shader — der Fragment-
    // Shader erhaelt das Material interpolationsfrei (flat) durchge-
    // reicht und braucht damit keine Storage-Sicht auf die Tabelle.
    let inst = gdr_table_g[gdr_list_g[ii]];
    o.clip = cam.view_proj * inst.world * vec4<f32>(i.pos, 1.0);
    o.nrm = normalize((inst.world * vec4<f32>(i.nrm, 0.0)).xyz);
    o.albedo = inst.albedo;
    o.params = inst.params;
    return o;
}

@fragment
fn fs_geometry_gdr(i : GdrOut) -> GBufferOut {
    var o : GBufferOut;
    o.albedo_metallic = i.albedo;
    let enc = oct_encode(normalize(i.nrm));
    o.normal_params = vec4<f32>(enc.x, enc.y, i.params.x, i.params.y);
    o.velocity = vec2<f32>(0.0);
    return o;
}

// ── Sichtpuffer-Pfad (M19, Box 2) ─────────────────────────────────────
// ADR-0003: der Geometrie-Stiefel tauscht, der Beleuchtungs-Pass bleibt.
// Die Dreiecke schreiben nur noch das gepackte Sicht-Wort
// (Meshlet 15 | Schiene 12 | Dreieck 5) in ein R32Uint-Target plus
// Tiefe ins Depth; die Oberflaeche holt sich `cs_vis` per naechstem
// Texel aus Pool, Tabelle, Platte und Palette. Referenz:
// re-render::sichtpuffer (CPU-Spiegel, Zug um Zug gespiegelt).
//
// Der Schluessel traegt alles, was der Abruf braucht:
//   (Meshlet << 11) | (Dreieck << 6) | lokale Stelle.
// Das Dreieck im Schluessel ersetzt den experimental-gesperrten
// triangle_index — alle drei Eintraege eines Dreiecks fuellen
// dieselbe Kennung, die flat-Interpolation macht sie im
// Fragment-Schritt ueberfluessig.

fn unpack_vis_key(key : u32) -> vec3<u32> {
    return vec3<u32>(key >> 11u, (key >> 6u) & 31u, key & 63u);
}

// Ein Pool-Vertex (48 Byte, Zug um Zug zu `VtxVisPod` in deferred.rs).
struct PoolVtx {
    pos : vec4<f32>,
    nrm : vec4<f32>,
    uv : vec2<f32>,
};

// Geometrie-Seiten des Zeichen-Passes: Vertex-Offset je Meshlet und
// der Vertex-Pool — zu Tabelle und Liste des Getrieben-Asts an den
// Slots 0 und 1 (dieselbe Spur wie der Maschen-Pfad). Die Arg-Saetze
// (Slot 2) geben die Listenbasis: `instance_index` traegt die
// erste Instanz des Satzes als Absolut-Aufschlag (draw_indirect-
// Regel), die Schiene im Sicht-Wort ist aber die lokale Stelle.
@group(1) @binding(3) var<storage, read> vis_voff_g : array<u32>;
@group(1) @binding(4) var<storage, read> vis_pool_g : array<PoolVtx>;

struct VsKeyIn {
    @location(0) key : u32,
};

// Nur-Les-Sicht auf die Arg-Saetze: die Stelle liegt als Plain-u32
// im selben Speicher wie `GdrArgW` (atomar), gelesen wird hier nur
// die Listenbasis — kein atomic, also genuegt Storage read-only.
struct VisArgRo {
    index_count : u32,
    instance_count : u32,
    first_index : u32,
    base_vertex : i32,
    first_instance : u32,
};

@group(1) @binding(2) var<storage, read> vis_args_g : array<VisArgRo>;

struct VisGpOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) @interpolate(flat) word : u32,
};

@vertex
fn vs_geometry_vis(i : VsKeyIn, @builtin(instance_index) ii : u32) -> VisGpOut {
    var o : VisGpOut;
    let kk = unpack_vis_key(i.key);
    let v = vis_pool_g[vis_voff_g[kk.x] + kk.z];
    let inst = gdr_table_g[gdr_list_g[ii]];
    o.clip = cam.view_proj * inst.world * vec4<f32>(v.pos.xyz, 1.0);
    // Schiene = lokale Stelle im Schubladen-Satz: der Index kommt
    // absolut aus der Liste (draw-Satz zaehlt ab first_instance),
    // das Sicht-Wort traegt die Stelle relativ — Zug um Zug zum
    // CPU-Spiegel (`fetch` addiert first_instance selbst).
    let slot = ii - vis_args_g[kk.x].first_instance;
    o.word = (kk.x << 17u) | (slot << 5u) | kk.y;
    return o;
}

struct FsVisOut {
    @location(0) word : vec4<u32>,
    @location(1) vel : vec4<f32>,
};

@fragment
fn fs_geometry_vis(i : VisGpOut) -> FsVisOut {
    var o : FsVisOut;
    o.word = vec4<u32>(i.word, 0u, 0u, 0u);
    // Velocity: der Sichtpfad kennt keine Bewegung — schwarz, wie der
    // Maschen-Pfad es fuer stehende Szenen schreibt (keine
    // Motion-Vektoren in dieser Ausbaustufe, dokumentiert).
    o.vel = vec4<f32>(0.0, 0.0, 0.0, 0.0);
    return o;
}

// ── Material-Suche (cs_vis) ───────────────────────────────────────────
// Die bindless-artige Palette: gleich grosse RGBA8-Ebenen, getastet mit
// Nichtfilter-Sampler (Naechster-Texel-Regel, bitgleich zum CPU-Spiegel
// `TextureArray::sample`). Das Material-Record (64 Byte, Zug um Zug zu
// `re_render::sichtpuffer::VisMaterial`) haelt je Instanz Albedo/
// Metallic, Roughness/ID, uv-Maßstab/-Versatz, Palette-Schicht und die
// Graph-Mischung.

struct VisMat {
    albedo : vec4<f32>,   // rgb = Albedo (linear), a = Metallic
    params : vec4<f32>,   // x = Roughness, y = Material-ID/255
    uv_scale : vec2<f32>,
    uv_offset : vec2<f32>,
    base_layer : u32,     // 0xFFFFFFFF = keine Palette (Konstante)
    graph_mix : f32,      // 0 = Record, 1 = Graph-Programm
};

struct VisUni {
    size : vec2<f32>,
    _pa : vec2<f32>,      // Fuellmaterial: vec4-Alignment
    clear0 : vec4<f32>,   // gb0-Hintergrund (Clear-Farbe, 1/255-quantisiert)
    clear1 : vec4<f32>,   // gb1-Hintergrund
    has_graph : u32,      // 1 = ein Materialprogramm ist gebunden
    pal_w : u32,          // Palette: Texelmasse und Seitenraster
    pal_h : u32,          //   (Ebene 0; Zug um Zug zum Kachelstrom)
    pal_gx : u32,
    pal_gy : u32,
    _pb : u32,            // Fuellmaterial: drei einzelne u32 — ein
    _pc : u32,            // vec3 wuerde auf 16 alignieren und die
    _pd : u32,            // Struct auf 96 strecken (zu lang fuer uns)
};

@group(0) @binding(7)  var<uniform> visu : VisUni;
@group(0) @binding(8)  var<storage, read> vis_keys : array<u32>;
@group(0) @binding(9)  var<storage, read> vis_mats : array<VisMat>;
@group(0) @binding(10) var vis_tex_in : texture_2d<u32>;
@group(0) @binding(11) var vis_gb0_out : texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(12) var vis_gb1_out : texture_storage_2d<rgba8unorm, write>;
// Seitenvermittelte Palette (M19, Kiste 5): die Ebenen liegen in
// 64er-Seiten auf Slot-Paaren eines 128er-Arrays; die Tabelle
// Seite→Slot pflegt der Kachelstrom (0xFFFFFFFF = fehlende Seite).
@group(0) @binding(14) var vis_pal : texture_2d_array<f32>;
@group(0) @binding(16) var<storage, read> vis_pal_pages : array<u32>;

// ── Material-Bindung (M19, Box 2) ─────────────────────────────────────
// Der Block zwischen den Marken erhaelt im Sichtpuffer-Modul das
// kompilierte Programm des Materialdokuments (Generator aus re-editor,
// formelgleich zum CPU-Interpreter, identisch zum Vorwaertspfad).
// Im Basis-Modul liegt unten der ehrliche Neutralwert — identisch zu
// den Default-Literalen des Generators.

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

fn vis_edge(a : vec2<f32>, b : vec2<f32>, c : vec2<f32>) -> f32 {
    return (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
}

/// Naechster Texelindex mit Repeat — Zug um Zug zum CPU-Spiegel
/// (`re_render::sichtpuffer::wrap_floor`): `floor(u * seite)`, Klemmung
/// an der Integer-Grenze, modulo in den Bereich [0, seite). Die
/// Klemmung zaehlt mit: die Spiegel-Rechnung klemmt bei
/// 2.147.483.000, und die saturierende f32→i32-Umwandlung allein
/// landete bei 2.147.483.647 — ein anderer Rest.
fn pal_wrap(u : f32, seite : u32) -> u32 {
    let t = floor(u * f32(seite));
    var ti = i32(t);
    if (t >= 2147483000.0) {
        ti = 2147483000;
    } else if (t <= -2147483000.0) {
        ti = -2147483000;
    }
    let s = i32(seite);
    return u32(((ti % s) + s) % s);
}

@compute @workgroup_size(8, 8)
fn cs_vis(@builtin(global_invocation_id) gid : vec3<u32>) {
    if (gid.x >= u32(visu.size.x) || gid.y >= u32(visu.size.y)) {
        return;
    }
    let p = vec2<i32>(i32(gid.x), i32(gid.y));
    let word = textureLoad(vis_tex_in, p, 0).x;
    if (word == 0xFFFFFFFFu) {
        // Freies Pixel: Hintergrund wie der Clear des Maschen-Pfads —
        // die Velocity uebernimmt der Fragment-Shader (Schwarz).
        textureStore(vis_gb0_out, p, visu.clear0);
        textureStore(vis_gb1_out, p, visu.clear1);
        return;
    }
    let k = word >> 17u;
    let slot = (word >> 5u) & 4095u;
    let prim = word & 31u;
    let inst_id = msl_list[atomicLoad(&msl_args[k].first_instance) + slot];
    let inst = msl_table[inst_id];
    let d = msl_desc[k];
    let rec = vis_mats[inst_id];
    let wp = cam.view_proj * inst.world;
    let sw = visu.size;
    // Die drei Eckpunkte des Dreiecks: Projektion Zug um Zug zum
    // Vertex-Shader (Viewport mit y-Kippung), Attribute aus dem Pool.
    var px3 : array<vec2<f32>, 3>;
    var w3 : array<f32, 3>;
    var uv3 : array<vec2<f32>, 3>;
    var n3 : array<vec3<f32>, 3>;
    var pos3 : array<vec3<f32>, 3>;
    for (var j : u32 = 0u; j < 3u; j = j + 1u) {
        let key = vis_keys[d.index_offset + prim * 3u + j];
        let kk = unpack_vis_key(key);
        let v = vis_pool_g[vis_voff_g[kk.x] + kk.z];
        let clip = wp * vec4<f32>(v.pos.xyz, 1.0);
        let inv = 1.0 / clip.w;
        px3[j] = vec2<f32>(
            (clip.x * inv * 0.5 + 0.5) * sw.x,
            (0.5 - clip.y * inv * 0.5) * sw.y,
        );
        w3[j] = clip.w;
        uv3[j] = v.uv;
        n3[j] = v.nrm.xyz;
        pos3[j] = v.pos.xyz;
    }
    let c = vec2<f32>(f32(gid.x) + 0.5, f32(gid.y) + 0.5);
    let area = vis_edge(px3[0u], px3[1u], px3[2u]);
    let s = select(1.0, -1.0, area < 0.0);
    let aa = abs(area);
    // Rohe (bildschirm-lineare) Kantengewichte der Gegenkanten,
    // dann perspektivische Korrektur durch clip.w — Zug um Zug zu
    // `screen_bary`/`perspective` des CPU-Spiegels.
    var g = array<f32, 3>();
    var sum = 0.0;
    for (var j : u32 = 0u; j < 3u; j = j + 1u) {
        let li = s * vis_edge(px3[(j + 1u) % 3u], px3[(j + 2u) % 3u], c) / aa;
        g[j] = li / w3[j];
        sum = sum + g[j];
    }
    var uvi = vec2<f32>(0.0);
    var nrm = vec3<f32>(0.0);
    var welt = vec3<f32>(0.0);
    for (var j : u32 = 0u; j < 3u; j = j + 1u) {
        let wj = g[j] / sum;
        uvi = uvi + wj * uv3[j];
        nrm = nrm + wj * n3[j];
        welt = welt + wj * pos3[j];
    }
    // Die Normale geht ins Welt — Zug um Zug zum Vertex-Shader beider
    // Zeichenstufen (`inst.world * n`): gb1 traegt Weltnormalen, und
    // der Licht-Pass rechnet in ihnen.
    nrm = normalize((inst.world * vec4<f32>(nrm, 0.0)).xyz);
    let uvq = uvi * rec.uv_scale + rec.uv_offset;
    var tex = vec4<f32>(1.0);
    if (rec.base_layer != 0xFFFFFFFFu) {
        // Seitenvermittelte Naechsttastung (M19, Kiste 5): Texel →
        // 64er-Seite → Slot; Slot k liegt in Ebene k/4, Unterzelle
        // (k%4)%2 × (k%4)/2. Fehlende Seite bleibt weiß wie einst
        // die 1×1-Attrappe. Der Naechstwert ist Ganzzahl-Rechnerei
        // — bitgleich dem CPU-Spiegel, ohne Hardware-Filter-Versprechen.
        let tx = pal_wrap(uvq.x, visu.pal_w);
        let ty = pal_wrap(uvq.y, visu.pal_h);
        let px = tx / 64u;
        let py = ty / 64u;
        let page = (rec.base_layer * visu.pal_gy + py) * visu.pal_gx + px;
        let slot = vis_pal_pages[page];
        if (slot != 0xFFFFFFFFu) {
            let sub = slot % 4u;
            let ort = vec2<i32>(
                i32(tx - px * 64u + (sub % 2u) * 64u),
                i32(ty - py * 64u + (sub / 2u) * 64u),
            );
            tex = textureLoad(vis_pal, ort, i32(slot / 4u), 0);
        }
    }
    // Szenen-Eingaenge des Graph-Programms: dieselbe Semantik wie im
    // Vorwaertspfad, so ehrlich wie verfuegbar — hoehe = Welt-y,
    // neigung = 1 − |n · oben|. Ein Reliefblatt haengt am Vorwaertspfad
    // und hat hier keine Quelle: steigung, feuchte und schaum sind 0.
    let neigung = 1.0 - abs(nrm.y);
    let aus = material_graph(uvi, welt, welt.y, 0.0, neigung, 0.0, 0.0);
    // Mischung Zug um Zug zum CPU-Spiegel: a + (b − a) * mix — bei
    // mix 0 exakt das Record-Material (Kanal-Paritaet zum Maschen-Pfad).
    // Ohne gebundenes Programm gilt der Mischgrad nicht: der Spiegel
    // fuehrt dann die Variante `graph = None` — die Mischung ist 0.
    let basis = rec.albedo.xyz * tex.xyz;
    let m = select(0.0, rec.graph_mix, visu.has_graph == 1u);
    let albedo = basis + (aus.basis.xyz - basis) * m;
    let metall = rec.albedo.w + (aus.metallisch - rec.albedo.w) * m;
    let rauh = rec.params.x + (aus.rauh - rec.params.x) * m;
    let enc = oct_encode(nrm);
    textureStore(vis_gb0_out, p, vec4<f32>(albedo, metall));
    textureStore(vis_gb1_out, p, vec4<f32>(enc.x, enc.y, rauh, rec.params.y));
}
