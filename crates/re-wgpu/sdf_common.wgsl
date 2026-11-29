// sdf_common.wgsl — der wandernde SDF-Kern (M6, Box 2).
//
// build.rs setzt diesen Text in zwei Stücken in `sdf.wgsl` (Parity-
// Kernel gegen den CPU-Kern `re_render::sdf`) UND in `deferred.wgsl`
// (live gesammelte GI-Stufe `cs_sdfgi` der Deferred-Kette) ein: alles
// vor der Trennzeile unten an deren Typ-Marker, alles danach an deren
// Code-Marker. Beide Shader laufen damit auf byte-identischer Such-
// und Sammelmathematik: Was das Parity-Tor (tests/sdf.rs) gegen die
// CPU beweist, ist exakt der Code, den der Lighting-Pass im Frame
// benutzt — kein zweiter Abgleich nötig.
//
// Die Aufteilung in Typ- und Code-Stück ist keine Laune: WGSL
// verlangt Deklaration vor Verwendung. Die Bindings der Gastdateien
// nennen SdfPrimG, bevor sie selbst deklariert sind, die Kern-
// funktionen nennen p und prims, bevor die Gastdateien sie nennen.
//
// Namensvertrag mit den Gastdateien (beidseitig zu erfüllen):
// * `prims` — Storage-Array von `SdfPrimG` (je vier vec4 = 64 Bytes):
//     a = (pos.xyz, art)   b = (ext.xyz, radius)
//     c = (hülle.xyz, hülle_r)   d = (emis.xyz, 0)
//   art: 0 Kugel, 1 Quader, 2 Kapsel, 3 Ebene.
// * `p` — Uniform mit den Feldern n_prims, n_dirs, max_steps, eps_hit,
//   eps_step, tmax (f32-Schrittgrößen) und ambient (vec3). sdf.wgsl
//   nennt es SdfParams, deferred.wgsl GiParams — gleiche Namen,
//   gleiche Typen, eigener Rest.
//
// Konventionen (mit sdf.rs geteilt — Änderung nur beidseitig!):
// * sdf_dist liefert vec2(abstand, index+1); Index 0 = kein Primitiv.
//   Die Hüllkugel leitet nur ab und ändert das Minimum nie.
// * Sphere-Tracing: Treffer bei d < eps_hit, Fortschritt
//   t += max(d, eps_step); Abbruch bei t > tmax oder nach max_steps;
//   Trefferlaufweite = t - d (Nachschieben auf die Oberfläche).
// * GI-Sammlung: n_dirs Hemisphärenrichtungen (ξ1 = Radix-2-Inverse,
//   ξ2 = Radix-3-Inverse); Trefferstrahlung = Emission, Selbsttreffer =
//   Schwarz, Fehlschlag = Ambient; Mittelwert als Division.

struct SdfPrimG {
    a: vec4<f32>,
    b: vec4<f32>,
    c: vec4<f32>,
    d: vec4<f32>,
}

// Kernvertrag mit sdf.rs: dieselben Literale, dieselbe Klammerung.
const TAU: f32 = 6.283185482025146484375;
const DIST_START: f32 = 1000000000000000000000000000000.0;
const NORMAL_H: f32 = 0.001;
const NORMAL_EPS: f32 = 0.00000001;

//@sdf_body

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

// Diffuse GI mit einem Streuschritt für einen Oberflächenpunkt — der
// Zug-um-Zug-Körper von cs_sdf_gather (und damit des CPU-Kerns):
// Trefferstrahlung = Emission, Selbsttreffer (self1 = Index+1 des
// eigenen Primitivs, 0 = keins) = Schwarz, Fehlschlag = Ambient,
// Mittel als Division. `self1` als Parameter, weil die Live-Stufe der
// Deferred-Kette keines maskiert (Ursprung von der Fläche abgesetzt).
fn sdf_gather_body(pos: vec3<f32>, self1: f32, n: vec3<f32>) -> vec3<f32> {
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
    return acc / f32(p.n_dirs);
}
