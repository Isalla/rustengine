// M7 Box 3 — Bake-Modus: WGSL-Spiegel des CPU-Kerns `re_render::bake`
// (getrieben von `re_wgpu::BakeGpu`). Paritäts-Doktrin: der Kern ist
// die Referenz, dieser Shader marschiert Zug für Zug nach —
// herstellerneutral:
//
// * Cosine-gewichtete Primärstrahlen aus demselben trigonometrie-
//   freien Malley-Wurf wie der Path-Tracer (gekappte
//   Verwerfungsschleife — die Lehre aus BUG-007), Stromwurzel
//   `seed_pass(seed, texel, muster)` — dieselbe Mischung, nur mit
//   Texel- und Musterstelle vertauscht.
// * Kein Transzendenter-Aufruf: das π ist eine Konstante in exakter
//   f32-Dezimaldarstellung — bitgleich zu `core::f32::consts::PI`.
// * Beide Seiten summieren in derselben Reihenfolge (Zeile für
//   Zeile, Muster aufsteigend) und teilen erst am Ende durch die
//   Musterzahl: `acc * (PI / f32(samples))`.
// * Die Suche ist wieder der genähte SDF-Kern — der Ersttreffer
//   liefert Emission, sonst gilt die Himmelsstrahlung aus dem
//   Uniform. Das Bake-Feld ist virtuell: es schwebt (um `pt_off`
//   erhöht) über der Geometrie.

//@sdf_types

// Uniform-Spiegel zu `BakeUni` in `src/bake.rs` — n_prims … ambient
// verlangt der genähte Kern; der Rest gehört dem Backofen.
struct BakeParams {
    n_prims: u32,   // Anzahl Primitive der Szene
    n_texels: u32,  // res mal res — Feldgröße
    res: u32,       // Kantenlänge des Feldes in Texeln
    samples: u32,   // Muster je Texel
    max_steps: u32, // harte Schrittgrenze je Suche
    n_dirs: u32,    // nur vom genähten Sammel-Kern gelesen (0)
    seed: u32,      // Stromwurzel
    eps_hit: f32,   // Oberflächenschwelle der Suche
    eps_step: f32,  // kleinster erlaubter Fortschritt
    tmax: f32,      // größte Laufweite
    pt_off: f32,    // Abstand des Feldes von der Oberfläche (= PT_OFF)
    _pad0: f32,
    ambient: vec3<f32>, // Himmelsstrahlung (Wort 12: 16-Ausrichtung)
    _pad1: f32,
    patch_o: vec4<f32>, // Ursprung des Feldes
    patch_u: vec4<f32>, // Kantenvektor u
    patch_v: vec4<f32>, // Kantenvektor v
    patch_n: vec4<f32>, // Flächenormale (Halbkugel)
}

@group(0) @binding(0) var<uniform> p: BakeParams;
@group(0) @binding(1) var<storage, read> prims: array<SdfPrimG>;
@group(0) @binding(2) var<storage, read_write> texels: array<vec4<f32>>;

//@sdf_common

// lowbias32 — identisch zu `pt.rs::hash32`, `pt.wgsl` und `rr.wgsl`.
fn hash32(x0: u32) -> u32 {
    var x = x0;
    x = x ^ (x >> 16u);
    x = x * 0x7feb352du;
    x = x ^ (x >> 15u);
    x = x * 0x846ca68bu;
    x = x ^ (x >> 16u);
    return x;
}

fn unif(x: u32) -> f32 {
    return f32(x >> 8u) * (1.0 / 16777216.0);
}

// Strom je Aufruf in der private-Raste (BUG-007-Regel: kein Zeiger).
var<private> rng: u32;

fn next_u() -> f32 {
    rng = hash32(rng);
    return unif(rng);
}

fn seed_pass(seed: u32, pass_no: u32, px: u32) -> u32 {
    return hash32(seed ^ (pass_no * 0x9E3779B9u) ^ (px * 0x85EBCA77u));
}

// Tangente zur Normale — Zug für Zug wie `pt.rs::basis_t` und
// `pt.wgsl` (Achse mit dem kleinsten Betrag, dann normiertes Kreuz).
fn basis_t(n: vec3<f32>) -> vec3<f32> {
    let ax = abs(n.x);
    let ay = abs(n.y);
    let az = abs(n.z);
    var e = vec3<f32>(0.0, 0.0, 1.0);
    if (ax <= ay && ax <= az) {
        e = vec3<f32>(1.0, 0.0, 0.0);
    } else if (ay <= az) {
        e = vec3<f32>(0.0, 1.0, 0.0);
    }
    return norm3(cross(e, n));
}

// Cosine-gewichtete Richtung um `n` (Malley, beidseitig auf 64
// Versuche gekappt) — identisch zu `pt.wgsl` im BUG-007-Endstand.
fn cos_dir(n: vec3<f32>) -> vec3<f32> {
    var x: f32 = 0.0;
    var y: f32 = 0.0;
    for (var k: u32 = 0u; k < 64u; k = k + 1u) {
        x = 2.0 * next_u() - 1.0;
        y = 2.0 * next_u() - 1.0;
        if (x * x + y * y <= 1.0) {
            break;
        }
    }
    let z = sqrt(max(0.0, 1.0 - x * x - y * y));
    let t = basis_t(n);
    let b = cross(n, t);
    return t * x + b * y + n * z;
}

// π als exakte f32-Dezimalextension — bitgleich zu
// `core::f32::consts::PI` des Kerns.
const PI: f32 = 3.1415927410125732421875;

// Ein Texel: Feldpunkt, dann `samples` cosine-gewichtete Muster über
// die Halbkugel; jeder Musterwert ist die Emission des Ersttreffers
// oder Himmel. Der Schätzer `π · Mittel(L)` ist unverzerrt.
@compute @workgroup_size(64)
fn cs_bake(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= p.n_texels) {
        return;
    }
    let x = i % p.res;
    let y = i / p.res;
    let fu = (f32(x) + 0.5) / f32(p.res);
    let fv = (f32(y) + 0.5) / f32(p.res);
    let pos = ((p.patch_o.xyz + p.patch_u.xyz * fu) + p.patch_v.xyz * fv)
        + p.patch_n.xyz * p.pt_off;
    let nn = p.patch_n.xyz;
    var acc = vec3<f32>(0.0);
    for (var s: u32 = 0u; s < p.samples; s = s + 1u) {
        rng = seed_pass(p.seed, i, s);
        let rd = cos_dir(nn);
        var t: f32 = 0.0;
        var col = p.ambient;
        for (var it: u32 = 0u; it < p.max_steps; it = it + 1u) {
            let q = pos + rd * t;
            let r = sdf_dist(q);
            if (r.x < p.eps_hit) {
                if (r.y > 0.0) {
                    col = prims[u32(r.y) - 1u].d.xyz;
                }
                break;
            }
            t = t + max(r.x, p.eps_step);
            if (t > p.tmax) {
                break;
            }
        }
        acc = acc + col;
    }
    let k = PI / f32(p.samples);
    texels[i] = vec4<f32>(acc * k, 0.0);
}
