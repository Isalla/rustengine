// sdf.wgsl — Lumen-artige Software-Raytracing-Grundlage: GPU-Spiegel
// des CPU-Kerns `re_render::sdf` (M6, Box 2). Zug um Zug gespiegelt:
// identische Konventionen, identische Auswertungsreihenfolge,
// identische Literale — nur so prüft das Parity-Tor (tests/sdf.rs)
// Tap für Tap gegen die CPU-Referenz. Compute-only, keine Hardware-RT,
// WebGPU-tauglich (downlevel-Limits, Storage-Buffer statt Texturen).
//
// Der wandernde Kern (Primitive, Distanzfunktion, Sphere-Tracing-
// Bausteine, Sammel-Loop) steht in sdf_common.wgsl und wird von
// build.rs an den Marker-Zeilen eingesetzt — dieselben Bytes sieht
// auch der Lighting-Pass der Deferred-Kette (cs_sdfgi in deferred.wgsl).
// Typen muessen vor den Bindings stehen (WGSL: Deklaration vor
// Verwendung), der Code danach (er nennt p und prims).

//@sdf_types

struct SdfParams {
    n_prims: u32,   // Anzahl Primitive der Szene
    n_items: u32,   // Strahlen (trace) bzw. Punkte (gather) der Verordnung
    max_steps: u32, // harte Schrittgrenze jeder Suche
    n_dirs: u32,    // Richtungen je Punkt (nur gather)
    eps_hit: f32,   // Oberflächenschwelle der Suche
    eps_step: f32,  // kleinster erlaubter Fortschritt
    tmax: f32,      // größte Laufweite
    _pad0: f32,
    ambient: vec3<f32>, // Fehlschlagsstrahlung (Wort 32: 16-Ausrichtung)
    _pad1: f32,
}

@group(0) @binding(0) var<uniform> p: SdfParams;
@group(0) @binding(1) var<storage, read> prims: array<SdfPrimG>;
@group(0) @binding(2) var<storage, read> items: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> out: array<vec4<f32>>;

//@sdf_common

// Strahlsuche über die Szenen-Distanzfunktion. Eingabe je Strahl zwei
// vec4: (ro.xyz, tmin) und (rd.xyz, 0). Ausgabe je Strahl drei vec4:
// (trefferpos.xyz, laufweite), (normale.xyz, treffflag), (emis.xyz, idx+1).
@compute @workgroup_size(64)
fn cs_sdf_trace(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= p.n_items) {
        return;
    }
    let ro = items[i * 2u].xyz;
    let tmin = items[i * 2u].w;
    let rd = items[i * 2u + 1u].xyz;
    var t = tmin;
    var hit: f32 = 0.0;
    var hidx: f32 = 0.0;
    var hpos = vec3<f32>(0.0);
    var hn = vec3<f32>(0.0);
    var he = vec3<f32>(0.0);
    for (var it: u32 = 0u; it < p.max_steps; it = it + 1u) {
        let q = ro + rd * t;
        let r = sdf_dist(q);
        let d = r.x;
        if (d < p.eps_hit) {
            let t2 = t - d;
            hpos = ro + rd * t2;
            hn = sdf_normal(hpos);
            hidx = r.y;
            if (r.y > 0.0) {
                he = prims[u32(r.y) - 1u].d.xyz;
            }
            hit = 1.0;
            t = t2;
            break;
        }
        t = t + max(d, p.eps_step);
        if (t > p.tmax) {
            break;
        }
    }
    out[i * 3u] = vec4<f32>(hpos, t);
    out[i * 3u + 1u] = vec4<f32>(hn, hit);
    out[i * 3u + 2u] = vec4<f32>(he, hidx);
}

// Diffuse GI mit einem Streuschritt. Eingabe je Punkt zwei vec4:
// (pos.xyz, eigener Index+1 bzw. 0) und (normale.xyz, 0). Ausgabe je
// Punkt ein vec4: (sammelstrahlung.rgb, 0). Der Loop selbst wohnt in
// sdf_common.wgsl (sdf_gather_body) — identisch zum Live-Pfad.
@compute @workgroup_size(64)
fn cs_sdf_gather(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= p.n_items) {
        return;
    }
    let pos = items[i * 2u].xyz;
    let self1 = items[i * 2u].w;
    let n = items[i * 2u + 1u].xyz;
    out[i] = vec4<f32>(sdf_gather_body(pos, self1, n), 0.0);
}
