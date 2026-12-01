// WGSL-Spiegel des Mesh-DF-Kerns `re_render::meshdf` (M6, Box 2):
// konservative Distanzsuche und exakter Strahltreffer im KD-Baum aus
// der Backen-Stufe. Klammerung, Konstanten und Folgeberechnung sind
// Speichervertrag mit dem CPU-Kern — FMA-Kontraktion kostet auf
// beiden Seiten Rechenpfad-Ulps, das Parity-Tor führt dieselbe
// Toleranz wie die übrigen Spiegel.
//
// Die wandernde Suchmathematik (Konstanten, Wort- und
// Distanzhelfer, `mdf_dist_search`) steht ein einziges Mal in
// `meshdf_common.wgsl`; build.rs naht sie an den Markerzeilen
// `@mdf_types` und `@mdf_common` ein — dieselbe Naht nutzt
// `clipmap.wgsl` für die Weltfeld-Komposition.
//
// Das Feld (Knoten, Blatt-Pool, Dreiecke) wandert als EIN u32-Wort-
// buffer durch die Pipeline — Floats leben bitgecastet in den Wörtern.
// Das hält den Budget-Rahmen der Downlevel-Limits (max. 4 Storage-
// Buffer pro Stufe) und damit die Browser-Tauglichkeit, genau wie der
// Foxel-Haushalt der Deferred-Kette.

//@mdf_types

struct MdfUni {
    n_probes: u32,
    n_nodes: u32,
    tri_base: u32,
    pool_base: u32,
    tmin: f32,
    tmax: f32,
    _p2: f32,
    _p3: f32,
}

@group(0) @binding(0) var<uniform> uni: MdfUni;
/// Feldpuffer: [Knoten | Pool | Dreiecke] in u32-Wörtern.
@group(0) @binding(1) var<storage, read> field: array<u32>;
/// Sonden: je zwei vec4 (Ort/0, Richtung/0).
@group(0) @binding(2) var<storage, read> probes: array<f32>;
@group(0) @binding(3) var<storage, read_write> out: array<f32>;

//@mdf_common

fn mdf_cross(a: vec3f, b: vec3f) -> vec3f {
    return vec3f(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x);
}

fn mdf_norm(v: vec3f) -> vec3f {
    let l = mdf_len(v);
    if (l == 0.0) {
        return vec3f(0.0, 0.0, 0.0);
    }
    return v / vec3f(l, l, l);
}

@compute @workgroup_size(64)
fn cs_mdf_dist(@builtin(global_invocation_id) gid: vec3u) {
    let id = gid.x;
    if (id >= uni.n_probes) {
        return;
    }
    let p = vec3f(probes[id * 8u], probes[id * 8u + 1u], probes[id * 8u + 2u]);
    // Ein Feld im Puffer: Wurzel bei Knoten 0, Offsete aus der Uni.
    out[id] = mdf_dist_search(0u, uni.tri_base, uni.pool_base, p);
}

// Möller–Trumbore, beidseitig — Spiegel von `mdf_ray_tri`; liefert -1
// statt „kein Treffer".
fn mdf_ray_tri(t0: u32, d: vec3f, o: vec3f) -> f32 {
    let ta = wv(t0);
    let tb = wv(t0 + 4u);
    let tc = wv(t0 + 8u);
    let e1 = tb - ta;
    let e2 = tc - ta;
    let pv = mdf_cross(d, e2);
    let det = mdf_dot(e1, pv);
    if (det == 0.0) {
        return -1.0;
    }
    let inv = 1.0 / det;
    let tv = o - ta;
    let u = mdf_dot(tv, pv) * inv;
    if (u < 0.0 || u > 1.0) {
        return -1.0;
    }
    let qv = mdf_cross(tv, e1);
    let v = mdf_dot(d, qv) * inv;
    if (v < 0.0 || u + v > 1.0) {
        return -1.0;
    }
    let tt = mdf_dot(e2, qv) * inv;
    return select(-1.0, tt, tt > 0.0);
}

// Ein Slab-Achsschnitt — dieselbe Folge wie die Achsschleife in
// `ray_hit`: inv, zwei T-Werte, min/max, tn heben, tf senken,
// Totengebur (tn > tf) als drittes Wort.
fn mdf_slab(tn: f32, tf: f32, dk: f32, ok: f32, mnk: f32, mxk: f32) -> vec3f {
    let inv = 1.0 / dk;
    let t1 = (mnk - ok) * inv;
    let t2 = (mxk - ok) * inv;
    let a = min(t1, t2);
    let b = max(t1, t2);
    var tn2 = tn;
    if (a > tn2) {
        tn2 = a;
    }
    var tf2 = tf;
    if (b < tf2) {
        tf2 = b;
    }
    let dead = select(0.0, 1.0, !(tn2 <= tf2));
    return vec3f(tn2, tf2, dead);
}

@compute @workgroup_size(64)
fn cs_mdf_ray(@builtin(global_invocation_id) gid: vec3u) {
    let id = gid.x;
    if (id >= uni.n_probes) {
        return;
    }
    let b = id * 8u;
    let o = vec3f(probes[b], probes[b + 1u], probes[b + 2u]);
    let d0 = vec3f(probes[b + 4u], probes[b + 5u], probes[b + 6u]);
    let d = vec3f(
        select(d0.x, MDF_EPS, d0.x == 0.0),
        select(d0.y, MDF_EPS, d0.y == 0.0),
        select(d0.z, MDF_EPS, d0.z == 0.0),
    );
    var best_t = uni.tmax;
    var best_tri: u32 = NO_CHILD;
    var stack: array<u32, 64>;
    var sp: u32 = 1u;
    stack[0] = 0u;
    while (sp > 0u) {
        sp = sp - 1u;
        let n0 = stack[sp] * MDF_NODE_WORDS;
        // Slab-Test gegen die Dreieckshülle des Teilraums — Achsfolge
        // x, y, z wie im Kern.
        let smin = wv(n0 + 12u);
        let smax = wv(n0 + 16u);
        var r = mdf_slab(0.0, 3.4028235e+38, d.x, o.x, smin.x, smax.x);
        if (r.z <= 0.0) {
            r = mdf_slab(r.x, r.y, d.y, o.y, smin.y, smax.y);
        }
        if (r.z <= 0.0) {
            r = mdf_slab(r.x, r.y, d.z, o.z, smin.z, smax.z);
        }
        if (r.z > 0.0 || r.x > best_t) {
            continue;
        }
        let ch0 = field[n0 + 22u];
        if (ch0 == NO_CHILD) {
            let tri0 = field[n0 + 20u];
            let trin = field[n0 + 21u];
            for (var k = 0u; k < trin; k = k + 1u) {
                let ti = field[uni.pool_base + tri0 + k];
                let tt = mdf_ray_tri(uni.tri_base + ti * MDF_TRI_WORDS, d, o);
                if (tt > uni.tmin && (tt < best_t || (tt == best_t && ti < best_tri))) {
                    best_t = tt;
                    best_tri = ti;
                }
            }
        } else {
            stack[sp] = field[n0 + 23u];
            sp = sp + 1u;
            stack[sp] = ch0;
            sp = sp + 1u;
        }
    }
    let row = id * 12u;
    if (best_tri == NO_CHILD) {
        for (var k = 0u; k < 12u; k = k + 1u) {
            out[row + k] = 0.0;
        }
        return;
    }
    let pos = o + d * best_t;
    let t0 = uni.tri_base + best_tri * MDF_TRI_WORDS;
    var nn = mdf_norm(mdf_cross(wv(t0 + 4u) - wv(t0), wv(t0 + 8u) - wv(t0)));
    if (mdf_dot(nn, d) > 0.0) {
        nn = -nn;
    }
    out[row] = pos.x;
    out[row + 1u] = pos.y;
    out[row + 2u] = pos.z;
    out[row + 3u] = best_t;
    out[row + 4u] = nn.x;
    out[row + 5u] = nn.y;
    out[row + 6u] = nn.z;
    out[row + 7u] = 1.0;
    out[row + 8u] = wf(t0 + 12u);
    out[row + 9u] = wf(t0 + 13u);
    out[row + 10u] = wf(t0 + 14u);
    out[row + 11u] = f32(best_tri + 1u);
}
