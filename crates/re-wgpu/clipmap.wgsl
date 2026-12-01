// WGSL-Spiegel des Clipmap-Kerns `re_render::clipmap` (M6, Box 3):
// Weltdistanzfeld aus Maschen-Quellen (Komposition) und der
// Oberflächen-Puffer-Marsch (Sammelzug). Die konservative Suche ist
// genäht aus `meshdf_common.wgsl` (`@mdf_types`/
// `@mdf_common`) — einzige Quelle mit dem Mesh-DF-Pfad, damit die
// Feldwerte beiderseits derselben Rechenfolge folgen.
//
// Herstellerneutral wie in BUG-002 dokumentiert: keine eigenen
// Transzendenten, keine interpolierten Routen — die Sonden-
// Richtungsvektoren kommen als DATUM aus `sdf::hemi_dir` herein, und
// alle Index-Quantisierungen laufen durch `qidx` (Rand-Nudge 2^-18,
// zweierpotenzfest, FMA-unknipibel). Komposition und Marsch folgen
// Zug für Zug dem CPU-Kern; das Parity-Tor (`tests/clipmap.rs`)
// vergibt dieselbe Toleranz wie die übrigen Spiegel.

//@mdf_types

// ── Komposition: Weltfeld je Level-Texturel-Mittelpunkt ─────────────
// Ein Invocatio pro (Level, Texturel); Ausgabe interleaved
// (Distanz-Bits, Quellen-Id) in Wortpaaren, Layout zeilenmajor
// ((z·res + y)·res + x) wie der CPU-Kern.

struct ClipCuni {
    /// Anker-Weltposition xyz, Voxelkante des feinsten Levels in w.
    anchor_v: vec4f,
    /// (levels, res, n_src, pad).
    info: vec4u,
}

@group(0) @binding(0) var<uniform> uni: ClipCuni;
/// Verkettete Maschenfelder aller Quellen: je [Knoten | Pool |
/// Dreiecke] in u32-Wörtern; Kind-Indizes beim Upload global nachge-
/// tragen (`mdf_dist_search` startet bei der knotenweisen Wurzelbasis).
@group(0) @binding(1) var<storage, read> field: array<u32>;
/// Je Quelle zwei vec4u: (tri_base, pool_base, node_base, pad) und
/// bitgecastete Verschiebung (at.x, at.y, at.z, 0).
@group(0) @binding(2) var<storage, read> srcs: array<vec4u>;
@group(0) @binding(3) var<storage, read_write> out_c: array<u32>;

//@mdf_common

fn qidx(v: f32) -> u32 {
    let nudged = v + max(abs(v), 1.0) * 0.000003814697265625; // 2^-18
    return u32(max(nudged, 0.0));
}

@compute @workgroup_size(64)
fn cs_compose(@builtin(global_invocation_id) gid: vec3u) {
    let res = uni.info.y;
    let per = res * res * res;
    let total = per * uni.info.x;
    let g = gid.x;
    if (g >= total) {
        return;
    }
    let level = g / per;
    let rem = g - level * per;
    let x = rem % res;
    let y = (rem / res) % res;
    let z = rem / (res * res);
    // Voxelkante voxel0 · 2^level — als Exponentenbit konstruiert:
    // exakt, ohne Transzendente, ohne FMA-Risiko.
    let v = uni.anchor_v.w * bitcast<f32>((127u + level) << 23u);
    let half = f32(res) * 0.5;
    let p = vec3f(
        uni.anchor_v.x + ((f32(x) + 0.5) - half) * v,
        uni.anchor_v.y + ((f32(y) + 0.5) - half) * v,
        uni.anchor_v.z + ((f32(z) + 0.5) - half) * v,
    );
    var best = MDF_START;
    var sid: u32 = NO_CHILD;
    for (var s = 0u; s < uni.info.z; s = s + 1u) {
        let m = srcs[s * 2u];
        let w = srcs[s * 2u + 1u];
        let a = vec3f(bitcast<f32>(w.x), bitcast<f32>(w.y), bitcast<f32>(w.z));
        let d = mdf_dist_search(m.z, m.x, m.y, p - a);
        if (d < best) {
            best = d;
            sid = s;
        }
    }
    out_c[g * 2u] = bitcast<u32>(best);
    out_c[g * 2u + 1u] = sid;
}

// ── Oberflächen-Puffer: Kugelverfolgung im Level-0-Feld ────────────
// Die Sonden (Ort, Normale, Richtungsvektoren) liefert der CPU-Kern
// als Datum — der Shader sammelt nur. Das Level-0-Feld kommt
// interleaved (Distanz-Bits, Quellen-Id) aus der Komposition.

struct ClipGuni {
    anchor_v: vec4f,
    /// (treffer-/schwellwert thr, gather_max, halbe kante, 1/k_dirs).
    params: vec4f,
    sky: vec4f,
    /// (res, k_dirs, n_probes, marschschritte).
    info: vec4u,
}

@group(1) @binding(0) var<uniform> guni: ClipGuni;
@group(1) @binding(1) var<storage, read> l0: array<u32>;
@group(1) @binding(2) var<storage, read> emis: array<vec4f>;
/// Je Sonde (2 + k_dirs) vec4: pos/0, n/0, dann die Richtungen.
@group(1) @binding(3) var<storage, read> probes: array<vec4f>;
@group(1) @binding(4) var<storage, read_write> rad_out: array<vec4f>;

@compute @workgroup_size(64)
fn cs_gather(@builtin(global_invocation_id) gid: vec3u) {
    let j = gid.x;
    if (j >= guni.info.z) {
        return;
    }
    let k = guni.info.y;
    let res = guni.info.x;
    let thr = guni.params.x;
    let gmax = guni.params.y;
    let half = guni.params.z;
    let ivk = guni.params.w;
    let v0 = guni.anchor_v.w;
    let base = j * (2u + k);
    let pos = probes[base].xyz;
    let nrm = probes[base + 1u].xyz;
    let o = pos + nrm * thr;
    var acc = vec3f(0.0, 0.0, 0.0);
    for (var di = 0u; di < k; di = di + 1u) {
        let dir = probes[base + 2u + di].xyz;
        var t = thr;
        var hit: u32 = 0u;
        var sid: u32 = NO_CHILD;
        for (var st = 0u; st < guni.info.w; st = st + 1u) {
            let p = o + dir * t;
            let tx = qidx((p.x - guni.anchor_v.x) / v0 + half) % res;
            let ty = qidx((p.y - guni.anchor_v.y) / v0 + half) % res;
            let tz = qidx((p.z - guni.anchor_v.z) / v0 + half) % res;
            let i2 = ((tz * res + ty) * res + tx) * 2u;
            let d = bitcast<f32>(l0[i2]);
            let id = l0[i2 + 1u];
            if (d <= thr) {
                hit = 1u;
                sid = id;
                break;
            }
            t = t + max(d, thr);
            if (t > gmax) {
                break;
            }
        }
        if (hit == 1u && sid != NO_CHILD) {
            acc = acc + emis[sid].xyz;
        } else {
            acc = acc + guni.sky.xyz;
        }
    }
    rad_out[j] = vec4f(acc.x * ivk, acc.y * ivk, acc.z * ivk, 0.0);
}
