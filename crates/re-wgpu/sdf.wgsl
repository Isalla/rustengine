// sdf.wgsl — Lumen-artige Software-Raytracing-Grundlage: GPU-Spiegel
// des CPU-Kerns `re_render::sdf` (M6, Box 2). Zug um Zug gespiegelt:
// identische Konventionen, identische Auswertungsreihenfolge,
// identische Literale — nur so prüft das Parity-Tor (tests/sdf.rs)
// Tap für Tap gegen die CPU-Referenz. Compute-only, keine Hardware-RT,
// WebGPU-tauglich (downlevel-Limits, Storage-Buffer statt Texturen).
//
// Konventionen (mit sdf.rs geteilt — Änderung nur beidseitig!):
// * Primitive im Storage: je vier vec4 = 64 Bytes:
//     a = (pos.xyz, art)   b = (ext.xyz, radius)
//     c = (huelle.xyz, huelle_r)   d = (emis.xyz, 0)
//   art: 0 Kugel, 1 Quader, 2 Kapsel, 3 Ebene.
// * sdf_dist liefert vec2(abstand, index+1); Index 0 = kein Primitiv.
//   Die Hüllkugel leitet nur ab und ändert das Minimum nie.
// * Sphere-Tracing: Treffer bei d < eps_hit, Fortschritt
//   t += max(d, eps_step); Abbruch bei t > tmax oder nach max_steps;
//   Trefferlaufweite = t - d (Nachschieben auf die Oberfläche).
// * GI-Sammlung: n_dirs Hemisphärenrichtungen (ξ1 = Radix-2-Inverse,
//   ξ2 = Radix-3-Inverse); Trefferstrahlung = Emission, Selbsttreffer =
//   Schwarz, Fehlschlag = Ambient; Mittelwert als Division.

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

struct SdfPrimG {
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    d: vec4<f32>,
}

@group(0) @binding(0) var<uniform> p: SdfParams;
@group(0) @binding(1) var<storage, read> prims: array<SdfPrimG>;
@group(0) @binding(2) var<storage, read> items: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> out: array<vec4<f32>>;

// Kernvertrag mit sdf.rs: dieselben Literale, dieselbe Klammerung.
const TAU: f32 = 6.283185482025146484375;
const DIST_START: f32 = 1000000000000000000000000000000.0;
const NORMAL_H: f32 = 0.001;
const NORMAL_EPS: f32 = 0.00000001;

fn norm3(v: vec3<f32>) -> vec3<f32> {
    let l = length(v);
    if (l == 0.0) {
        return vec3<f32>(0.0);
    }
    return v / l;
}

fn prim_dist(pr: SdfPrimG, q: vec3<f32>) -> f32 {
    let k = pr.a.w;
    let pos = pr.a.xyz;
    let ext = pr.b.xyz;
    let rad = pr.b.w;
    if (k < 0.5) {
        return length(q - pos) - rad;
    }
    if (k < 1.5) {
        let t = abs(q - pos) - ext;
        let mx = min(max(t.x, max(t.y, t.z)), 0.0);
        return length(max(t, vec3<f32>(0.0))) + mx;
    }
    if (k < 2.5) {
        let pa = q - pos;
        let ba = ext - pos;
        let h = clamp(dot(pa, ba) / dot(ba, ba), 0.0, 1.0);
        return length(pa - ba * h) - rad;
    }
    return dot(q - pos, ext);
}

// Minimum über alle Primitive mit Hüllkugel-Frühausleitung — dieselbe
// Schleifenform und Vergleichsrichtung wie SdfScene::dist im Kern.
fn sdf_dist(q: vec3<f32>) -> vec2<f32> {
    var best = DIST_START;
    var idx: f32 = 0.0;
    for (var j: u32 = 0u; j < p.n_prims; j = j + 1u) {
        let pr = prims[j];
        let dc = length(q - pr.c.xyz);
        if (dc - pr.c.w > best) {
            continue;
        }
        let d = prim_dist(pr, q);
        if (d < best) {
            best = d;
            idx = f32(j) + 1.0;
        }
    }
    return vec2<f32>(best, idx);
}

// Zentrumsdifferenz des Szenenabstands, normiert — Formel und
// Ausweichnormale wie SdfScene::normal.
fn sdf_normal(q: vec3<f32>) -> vec3<f32> {
    let h = NORMAL_H;
    let gx = sdf_dist(q + vec3<f32>(h, 0.0, 0.0)).x - sdf_dist(q - vec3<f32>(h, 0.0, 0.0)).x;
    let gy = sdf_dist(q + vec3<f32>(0.0, h, 0.0)).x - sdf_dist(q - vec3<f32>(0.0, h, 0.0)).x;
    let gz = sdf_dist(q + vec3<f32>(0.0, 0.0, h)).x - sdf_dist(q - vec3<f32>(0.0, 0.0, h)).x;
    let g = vec3<f32>(gx, gy, gz);
    let l = length(g);
    if (l < NORMAL_EPS) {
        return vec3<f32>(0.0, 1.0, 0.0);
    }
    return g / l;
}

// 32-Bit-Umsatz per Maske-Schiebe-Paare — bitidentisch zu radical2.
fn bitrev(x0: u32) -> u32 {
    var x = x0;
    x = (x >> 16u) | (x << 16u);
    x = ((x & 0x00ff00ffu) << 8u) | ((x >> 8u) & 0x00ff00ffu);
    x = ((x & 0x0f0f0f0fu) << 4u) | ((x >> 4u) & 0x0f0f0f0fu);
    x = ((x & 0x33333333u) << 2u) | ((x >> 2u) & 0x33333333u);
    x = ((x & 0x55555555u) << 1u) | ((x >> 1u) & 0x55555555u);
    return x;
}

fn radical2(i: u32) -> f32 {
    return f32(bitrev(i + 1u)) / 4294967296.0;
}

fn radical3(i: u32) -> f32 {
    var n = i + 1u;
    var inv = 1.0 / 3.0;
    var r = 0.0;
    loop {
        r = r + f32(n % 3u) * inv;
        n = n / 3u;
        if (n == 0u) {
            break;
        }
        inv = inv / 3.0;
    }
    return r;
}

// Gleichmäßige Hemisphärenrichtung um n — Tangentialbasis, Klammerung
// und Reihenfolge wie hemi_dir im Kern.
fn hemi_dir(n: vec3<f32>, i: u32) -> vec3<f32> {
    var up = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(n.y) >= 0.99) {
        up = vec3<f32>(1.0, 0.0, 0.0);
    }
    let tv = norm3(cross(up, n));
    let bv = cross(n, tv);
    let z = radical2(i);
    let phi = TAU * radical3(i);
    let s = sqrt(max(0.0, 1.0 - z * z));
    let d1 = tv * (s * cos(phi)) + bv * (s * sin(phi));
    return norm3(d1 + n * z);
}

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
// Punkt ein vec4: (sammelstrahlung.rgb, 0).
@compute @workgroup_size(64)
fn cs_sdf_gather(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= p.n_items) {
        return;
    }
    let pos = items[i * 2u].xyz;
    let self1 = items[i * 2u].w;
    let n = items[i * 2u + 1u].xyz;
    var acc = vec3<f32>(0.0);
    for (var di: u32 = 0u; di < p.n_dirs; di = di + 1u) {
        let dir = hemi_dir(n, di);
        var t = 0.0;
        var col = p.ambient;
        for (var it: u32 = 0u; it < p.max_steps; it = it + 1u) {
            let q = pos + dir * t;
            let r = sdf_dist(q);
            let d = r.x;
            if (d < p.eps_hit) {
                if (r.y > 0.0) {
                    if (r.y == self1) {
                        col = vec3<f32>(0.0);
                    } else {
                        col = prims[u32(r.y) - 1u].d.xyz;
                    }
                }
                break;
            }
            t = t + max(d, p.eps_step);
            if (t > p.tmax) {
                break;
            }
        }
        acc = acc + col;
    }
    out[i] = vec4<f32>(acc / f32(p.n_dirs), 0.0);
}
