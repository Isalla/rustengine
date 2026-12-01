// WGSL-Spiegel des Mesh-DF-Kerns `re_render::meshdf` (M6, Box 2):
// konservative Distanzsuche und exakter Strahltreffer im KD-Baum aus
// der Backen-Stufe. Klammerung, Konstanten und Folgeberechnung sind
// Speichervertrag mit dem CPU-Kern — FMA-Kontraktion kostet auf
// beiden Seiten Rechenpfad-Ulps, das Parity-Tor führt dieselbe
// Toleranz wie die übrigen Spiegel.
//
// Das Feld (Knoten, Blatt-Pool, Dreiecke) wandert als EIN u32-Wort-
// buffer durch die Pipeline — Floats leben bitgecastet in den Wörtern.
// Das hält den Budget-Rahmen der Downlevel-Limits (max. 4 Storage-
// Buffer pro Stufe) und damit die Browser-Tauglichkeit, genau wie der
// Foxel-Haushalt der Deferred-Kette.

/// Startwert des Minimums — identisch zu `MDF_START`.
const MDF_START: f32 = 1.0e30;
/// Kein Kind / kein Treffer — identisch zu `NO_CHILD`.
const NO_CHILD: u32 = 0xFFFFFFFFu;
/// Strahl-Guard gegen exakte Nullen — identisch zu `MDF_EPS`.
const MDF_EPS: f32 = 1.0e-30;
/// Wortgrenzen im Feldpuffer.
const MDF_NODE_WORDS: u32 = 24u;
const MDF_TRI_WORDS: u32 = 16u;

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

fn wf(i: u32) -> f32 {
    return bitcast<f32>(field[i]);
}

fn wv(i: u32) -> vec3f {
    return vec3f(wf(i), wf(i + 1u), wf(i + 2u));
}

// Punktprodukt mit Kernklammerung — wie `dot` im CPU-Kern.
fn mdf_dot(a: vec3f, b: vec3f) -> f32 {
    return (a.x * b.x + a.y * b.y) + a.z * b.z;
}

fn mdf_cross(a: vec3f, b: vec3f) -> vec3f {
    return vec3f(a.y * b.z - a.z * b.y, a.z * b.x - a.x * b.z, a.x * b.y - a.y * b.x);
}

fn mdf_len(v: vec3f) -> f32 {
    return sqrt(mdf_dot(v, v));
}

fn mdf_norm(v: vec3f) -> vec3f {
    let l = mdf_len(v);
    if (l == 0.0) {
        return vec3f(0.0, 0.0, 0.0);
    }
    return v / vec3f(l, l, l);
}

// Exakte Punkt-Dreiecks-Distanz — Spiegel von `tri_dist`. Das Dreieck
// wohnt bei `tri_base + 16*ti` (a, b, c, emis je als vec4-Wortpaar).
fn mdf_tri_dist(t0: u32, p: vec3f) -> f32 {
    let ta = wv(t0);
    let tb = wv(t0 + 4u);
    let tc = wv(t0 + 8u);
    let ab = tb - ta;
    let ac = tc - ta;
    let ap = p - ta;
    let d1 = mdf_dot(ab, ap);
    let d2 = mdf_dot(ac, ap);
    if (d1 <= 0.0 && d2 <= 0.0) {
        return mdf_len(p - ta);
    }
    let bp = p - tb;
    let d3 = mdf_dot(ab, bp);
    let d4 = mdf_dot(ac, bp);
    if (d3 >= 0.0 && d4 <= d3) {
        return mdf_len(p - tb);
    }
    let vc = d1 * d4 - d3 * d2;
    if (vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0) {
        let v = d1 / (d1 - d3);
        return mdf_len(p - (ta + ab * v));
    }
    let cp = p - tc;
    let d5 = mdf_dot(ab, cp);
    let d6 = mdf_dot(ac, cp);
    if (d6 >= 0.0 && d5 <= d6) {
        return mdf_len(p - tc);
    }
    let vb = d5 * d2 - d1 * d6;
    if (vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0) {
        let w = d2 / (d2 - d6);
        return mdf_len(p - (ta + ac * w));
    }
    let va = d3 * d6 - d5 * d4;
    if (va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0) {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return mdf_len(p - (tb + (tc - tb) * w));
    }
    let dn = 1.0 / (va + vb + vc);
    let v = vb * dn;
    let w = vc * dn;
    return mdf_len(p - (ta + ab * v + ac * w));
}

// Konservative Untergrenze — Spiegel von `node_lb`; der Knoten wohnt
// bei `24*ni` (c: Wörter 8..10, center_d 11, sub_mn 12..14,
// sub_mx 16..18, tri0 20, trin 21, child0 22, child1 23).
fn mdf_lb(n0: u32, p: vec3f) -> f32 {
    let smin = wv(n0 + 12u);
    let smax = wv(n0 + 16u);
    let dx = max(max(smin.x - p.x, 0.0), p.x - smax.x);
    let dy = max(max(smin.y - p.y, 0.0), p.y - smax.y);
    let dz = max(max(smin.z - p.z, 0.0), p.z - smax.z);
    let box_d = sqrt((dx * dx + dy * dy) + dz * dz);
    return max(box_d, wf(n0 + 11u) - mdf_len(p - wv(n0 + 8u)));
}

@compute @workgroup_size(64)
fn cs_mdf_dist(@builtin(global_invocation_id) gid: vec3u) {
    let id = gid.x;
    if (id >= uni.n_probes) {
        return;
    }
    let p = vec3f(probes[id * 8u], probes[id * 8u + 1u], probes[id * 8u + 2u]);
    var best = MDF_START;
    var stack: array<u32, 64>;
    var sp: u32 = 1u;
    stack[0] = 0u;
    while (sp > 0u) {
        sp = sp - 1u;
        let n0 = stack[sp] * MDF_NODE_WORDS;
        if (mdf_lb(n0, p) >= best) {
            continue;
        }
        let ch0 = field[n0 + 22u];
        if (ch0 == NO_CHILD) {
            let tri0 = field[n0 + 20u];
            let trin = field[n0 + 21u];
            for (var k = 0u; k < trin; k = k + 1u) {
                let ti = field[uni.pool_base + tri0 + k];
                let d = mdf_tri_dist(uni.tri_base + ti * MDF_TRI_WORDS, p);
                if (d < best) {
                    best = d;
                }
            }
        } else {
            stack[sp] = field[n0 + 23u];
            sp = sp + 1u;
            stack[sp] = ch0;
            sp = sp + 1u;
        }
    }
    out[id] = best;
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
