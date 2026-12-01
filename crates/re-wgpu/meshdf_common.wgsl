// Wandernder Mesh-DF-Kern (build.rs naht ihn in `meshdf.wgsl` und
// `clipmap.wgsl` ein — einzige Quelle der Suchmathematik, M6 Box 2/3).
// Der Wirt muss vor der Code-Naht einen Storage-Puffer namens `field`
// (u32-Wörter) deklariert haben; die Wortlagen folgen `MdfNode::pack`
// und der 16-Wort-Dreieckszeile des CPU-Kerns `re_render::meshdf`.
//
// Klammerung und Folgeberechnung sind Speichervertrag mit dem CPU-Kern
// — FMA-Kontraktion kostet auf beiden Seiten Rechenpfad-Ulps, die
// Parity-Tore führen dieselbe Toleranz wie die übrigen Spiegel.

/// Startwert des Minimums — identisch zu `MDF_START`.
const MDF_START: f32 = 1.0e30;
/// Kein Kind / kein Treffer — identisch zu `NO_CHILD`.
const NO_CHILD: u32 = 0xFFFFFFFFu;
/// Strahl-Guard gegen exakte Nullen — identisch zu `MDF_EPS`.
const MDF_EPS: f32 = 1.0e-30;
/// Wortgrenzen im Feldpuffer.
const MDF_NODE_WORDS: u32 = 24u;
const MDF_TRI_WORDS: u32 = 16u;

//@mdf_body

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

fn mdf_len(v: vec3f) -> f32 {
    return sqrt(mdf_dot(v, v));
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

// Die konservative Suche — Spiegel von `MeshDF::distance`. Die Basen
// sind Wortoffsets im Feldpuffer des Wirtes: `node_base` in KNOTEN
// (Index des Wurzelknotens), `tri_base`/`pool_base` in Wörtern. Der
// Mesh-DF-Pfad setzt alle drei auf null bzw. seine Uni-Offset; die
// Clipmap-Komposition verschachtelt mehrere Felder in EINEN Puffer
// und trägt die Kind-Indizes der Knoten beim Upload global nach.
fn mdf_dist_search(node_base: u32, tri_base: u32, pool_base: u32, p: vec3f) -> f32 {
    var best = MDF_START;
    var stack: array<u32, 64>;
    var sp: u32 = 1u;
    stack[0] = node_base;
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
                let ti = field[pool_base + tri0 + k];
                let d = mdf_tri_dist(tri_base + ti * MDF_TRI_WORDS, p);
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
    return best;
}
