// rc.wgsl — Radiance Cascades: GPU-Spiegel des CPU-Kerns
// `re_render::gi` (M6, Box 1). Zug um Zug gespiegelt: identische
// Konventionen, identische Abtastreihenfolge, identische Formeln —
// nur so prüft das Parity-Tor (tests/gi.rs) Tap für Tap gegen die
// CPU-Referenz. Compute-only, keine Hardware-RT, WebGPU-tauglich
// (downlevel-Limits, Storage-Buffer statt Storage-Texturen).
//
// Konventionen (mit gi.rs geteilt — Änderung nur beidseitig!):
// * Level 0 ist die feinste Kaskade; der letzte Level endet in
//   Emission + Ambient.
// * Richtung z von n zeigt auf θ = 2π·z/n mit Vektor (cos θ, sin θ) —
//   die Vektoren kommen aus der CPU-Tabelle (Binding 3, Werte aus
//   `gi::direction`), NIE aus Shader-eigenem cos/sin: Vendor-
//   Approximationen divergieren um ulps und kippen die
//   Index-Quantisierung (BUG-002).
// * Layout je Level: Floats bei offs + ((y·g + x)·n + z)·3 + k —
//   dasselbe zeilenmajor-flache Feld wie der CPU-Vektor.
// * Extinktion erster Ordnung T = 1 − α·slw mit slw = sl·ws; Schritt
//   in Welt-Texeln ≥ 1 und Midpoint-Deckung ≥ 0.5 tilgen T komplett;
//   Guard clamp(0, 2·max_dim).
// * Weltfenster: das Kaskadenraster spannt ein Fenster [fox, fox+ws]
//   × [foy, foy+ws] in Szenen-Norm auf — jede Szenenprobe rechnet
//   Fenster-Koordinate k zu k·ws + f, Gitter- und Flugindex bleiben
//   Fenster-Raum (wie im Kern). Bei fox = foy = 0, ws = 1 fallen alle
//   Proben bitgenau auf die Vollbild-Koordinaten zurück.
// * Index-Quantisierung stets über `qidx` (Rand-Nudge 2^-18,
//   identisch zum Kern) — rohes u32() entscheidet an
//   Ganzzahlgrenzen nach Vendor-FMA-Laune.

struct RcParams {
    width: u32,     // Szenenbreite in Texel
    height: u32,    // Szenenhöhe in Texel
    max_dim: u32,   // längere Bildkante — bestimmt Guard und Raster
    level: u32,     // Level dieser Verordnung (nur Kennzeichnung)
    n: u32,         // Richtungen dieses Levels
    g: u32,         // Gitterkantenlänge dieses Levels
    step: u32,      // Schrittweite dieses Levels in Texeln
    offs: u32,      // Anfangs-Float-Index dieses Levels im Kaskadenfeld
    n1: u32,        // Richtungen des groberen Levels
    g1: u32,        // Gitterkantenlänge des groberen Levels
    offs1: u32,     // Anfangs-Float-Index des groberen Levels
    is_last: u32,   // 1 = Endlevel: endet in Emission + Ambient
    s: f32,         // Pixelgröße dieses Levels in Fenster-Norm
    doffs: u32,     // Anfangs-Float-Index dieses Levels in der Richtungstabelle
    fox: f32,       // Weltfenster: linke untere Ecke x (Szenen-Norm)
    foy: f32,       // Weltfenster: linke untere Ecke y
    ws: f32,        // Weltfenster: Kantenlänge (1 = Vollbild)
    _pad1: f32,
    _pad2: f32,
    _pad3: f32,
    ambient: vec3<f32>, // bei Wort 20: vec3-Ausrichtung 16 erfüllt
    _pad4: f32,
}

@group(0) @binding(0) var<uniform> p: RcParams;
@group(0) @binding(1) var<storage, read> scene: array<u32>; // RGBA gepackt
@group(0) @binding(2) var<storage, read_write> cas: array<f32>;
@group(0) @binding(3) var<storage, read> dirs: array<f32>; // (cos,sin) je Richtung

// Rand-Nudge für Index-Quantisierung — derselbe Vertrag wie
// `re_render::gi::qidx`: Nudge = 2^-18 · max(|v|, 1), Zweierpotenz,
// darum Multiplikation exakt und FMA-unknipibel; beide Seiten
// quantisieren bitgleich.
fn qidx(v: f32) -> u32 {
    let nudged = v + max(abs(v), 1.0) * 0.000003814697265625; // 2^-18
    return u32(max(nudged, 0.0));
}

fn texel_opacity(u: f32, v: f32) -> f32 {
    if (u < 0.0 || u >= 1.0 || v < 0.0 || v >= 1.0) {
        return 0.0; // die Welt endet an der Bildkante, kein Himmel
    }
    let x = min(qidx(u * f32(p.width)), p.width - 1u);
    let y = min(qidx(v * f32(p.height)), p.height - 1u);
    return f32(scene[y * p.width + x] >> 24u) / 255.0;
}

fn texel_emission(u: f32, v: f32) -> vec3<f32> {
    if (u < 0.0 || u >= 1.0 || v < 0.0 || v >= 1.0) {
        return vec3<f32>(0.0);
    }
    let x = min(qidx(u * f32(p.width)), p.width - 1u);
    let y = min(qidx(v * f32(p.height)), p.height - 1u);
    let pk = scene[y * p.width + x];
    return vec3<f32>(
        f32(pk & 255u),
        f32((pk >> 8u) & 255u),
        f32((pk >> 16u) & 255u),
    ) / 255.0;
}

// Ein Zug je Gitterpunkt und Richtung. Der Treiber verordnet dieses
// Kernel Level für Level vom grobsten abwärts (grob speist fein) und
// wiederholt — dieselbe Reihenfolge wie `RcCascades::update`.
@compute @workgroup_size(64)
fn cs_rc_update(@builtin(global_invocation_id) gid: vec3<u32>) {
    let n = p.n;
    let g = p.g;
    if (gid.x >= g * g * n) {
        return;
    }
    let z = gid.x % n;
    let cell = gid.x / n;
    let x = cell % g;
    let y = cell / g;
    let s = p.s;
    let gx = (f32(x) + 0.5) * s;
    let gy = (f32(y) + 0.5) * s;
    // Richtungsvektor aus der CPU-Tabelle (Werte aus `gi::direction`)
    // — nie aus cos/sin dieses Shaders (BUG-002, siehe Kopf).
    let dx = dirs[p.doffs + z * 2u];
    let dy = dirs[p.doffs + z * 2u + 1u];
    let e0 = texel_emission(p.fox + gx * p.ws, p.foy + gy * p.ws);
    let ib = p.offs + gid.x * 3u;
    if (p.is_last != 0u) {
        // Ende der Kaskade: nur Emission + Ambient — ungeklemmt wie
        // im Kern (die Werte sind klein; Guard gilt dem Flugzweig).
        cas[ib] = e0.x + p.ambient.x;
        cas[ib + 1u] = e0.y + p.ambient.y;
        cas[ib + 2u] = e0.z + p.ambient.z;
        return;
    }
    let sl = f32(p.step);
    let slw = sl * p.ws; // Schrittweite in Welt-Texeln (gezoomt kleiner)
    let mx = gx + 0.5 * s * dx;
    let my = gy + 0.5 * s * dy;
    let am = texel_opacity(p.fox + mx * p.ws, p.foy + my * p.ws);
    let em = texel_emission(p.fox + mx * p.ws, p.foy + my * p.ws);
    // Extinktion erster Ordnung; ein voller Welt-Texel-Schritt durch
    // undurchsichtige Mitte tilgt die Transmittanz komplett.
    var tau = 1.0 - am * slw;
    if (slw >= 1.0 && am >= 0.5) {
        tau = 0.0;
    }
    let t0 = max(tau, 0.0);
    // Das Flugziel liegt im groberen Level: Gitterindex per
    // floor(ziel·g₁) mit Klemmung (max(0) vor dem u32-Sturz, weil
    // WGSL negative Stürze nicht wie Rust satiiert), Winkel
    // `bf = z·n₁/n`, Mischung der zwei Nachbarwinkel.
    let g1 = p.g1;
    let n1 = p.n1;
    let nx = gx + s * dx;
    let ny = gy + s * dy;
    let fx = min(qidx(nx * f32(g1)), g1 - 1u);
    let fy = min(qidx(ny * f32(g1)), g1 - 1u);
    var bf = f32(z) * f32(n1) / f32(n);
    bf = max(min(bf, f32(n1) - 0.001), 0.0);
    let a0 = u32(bf) % n1;
    let f = bf - floor(bf);
    let a1 = (a0 + 1u) % n1;
    let base = p.offs1 + ((fy * g1 + fx) * n1) * 3u;
    let cap = 2.0 * f32(p.max_dim);
    let tr = 0.5 * sl * (e0 + em);
    var o: vec3<f32>;
    o.x = clamp(tr.x + t0 * mix(cas[base + a0 * 3u], cas[base + a1 * 3u], f), 0.0, cap);
    o.y = clamp(tr.y + t0 * mix(cas[base + a0 * 3u + 1u], cas[base + a1 * 3u + 1u], f), 0.0, cap);
    o.z = clamp(tr.z + t0 * mix(cas[base + a0 * 3u + 2u], cas[base + a1 * 3u + 2u], f), 0.0, cap);
    cas[ib] = o.x;
    cas[ib + 1u] = o.y;
    cas[ib + 2u] = o.z;
}
