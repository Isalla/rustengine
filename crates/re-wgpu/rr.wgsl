// M7 Box 2 — Ray-Reconstruction: WGSL-Spiegel des CPU-Kerns
// `re_render::rr` (getrieben von `re_wgpu::RrGpu`). Paritäts-Doktrin:
// der Kern ist die Referenz, dieser Shader marschiert Zug für Zug
// nach — herstellerneutral:
//
// * Keine Transzendenten: alle Gewichte sind rational
//   (`s²/(s² + d²)`), nur `+ - * /` und eine `sqrt` je Durchgang für
//   die Konfidenzskala. Feste Literalgewichte `[1,2,1]/4`, fester
//   Tast (dy außen, dx innen) — beide Seiten summieren in derselben
//   Reihenfolge.
// * Keine ungebundene `loop` mit `break` in Funktionskörpern — die
//   Lehre aus BUG-007; hier genügen ohnehin gebundene `for`-Stufen.
// * Die Suche ist wieder der genähte SDF-Kern — die Führung stammt
//   aus demselben Jitter-Strom wie der Path-Tracer-Pass, also sitzt
//   sie exakt auf dem Bild, das sie entrauschen soll.
//
// Zwei Kernel: `cs_rr_guide` schreibt je Pixel das Führungsfeld
// (Ersttreffer: Position+Strecke, Normale+Trefferflag, Albedo — drei
// vec4 je Pixel). `cs_rr_level` rechnet eine À-Trous-Stufe mit
// Doppel-Puffer in den zwei Hälften des `pix`-Feldes (das
// Downlevel-Limit kennt nur vier Storage-Buffer je Stufe): Stufe 0
// liest das Rauschbild, das der Treiber vorab in Hälfte 0 legt, jede
// weitere den Ausgang der Vorgängerin. Der Treiber wiederholt die
// Stufe 1..levels und liest das Endfeld aus — Zug um Zug der Swap
// des Kerns.

//@sdf_types

// Uniform-Spiegel zu `RrUni` in `src/rr.rs` — n_prims, n_dirs,
// max_steps, eps_hit, eps_step, tmax und ambient verlangt der
// genähte Kern; der Rest gehört dem Rekonstruktor. `flr` statt
// `floor`: der nackte Name ist in WGSL reserviert.
struct RrParams {
    n_prims: u32,   // Anzahl Primitive der Szene
    n_pixels: u32,  // Breite mal Höhe des Bildes
    w: u32,         // Bildbreite in Pixeln
    h: u32,         // Bildhöhe in Pixeln
    max_steps: u32, // harte Schrittgrenze je Suche
    n_dirs: u32,    // nur vom genähten Sammel-Kern gelesen (0)
    level: u32,     // À-Trous-Stufe (0-basiert)
    pass_no: u32,   // Zähler des entrauschten Fortschritts
    eps_hit: f32,   // Oberflächenschwelle der Suche
    eps_step: f32,  // kleinster erlaubter Fortschritt
    tmax: f32,      // größte Laufweite
    seed: u32,      // Stromwurzel der Führung
    sn2: f32,       // Normale-Signatur²
    sp2: f32,       // Ebenabstands-Signatur²
    sa2: f32,       // Albedo-Signatur²
    tau0: f32,      // Schwellwurf
    flr: f32,       // Helligkeits-Untergrenze der Schwelle
    _pad1: f32,
    _pad2: f32,
    _pad3: f32,
    ambient: vec3<f32>, // Himmelsstrahlung (Wort 20: 16-Ausrichtung)
    _pad4: f32,
    cam_pos: vec4<f32>,   // xyz Ursprung, w = pxscale
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_fwd: vec4<f32>,
}

@group(0) @binding(0) var<uniform> p: RrParams;
@group(0) @binding(1) var<storage, read> prims: array<SdfPrimG>;
@group(0) @binding(2) var<storage, read> albedo: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> guide: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> pix: array<vec4<f32>>;

//@sdf_common

// lowbias32 — identisch zu `pt.rs::hash32` und `pt.wgsl`; die Kette
// ist reiner Ganzzahlbetrieb, also auf jeder Plattform bitgleich.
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

// Separable 3×3-Glocke [1,2,1]/4 — feste Literalgewichte, identisch
// zum Kern.
const WK = array<f32, 3u>(0.25, 0.5, 0.25);

// Helligkeit — dieselbe Klammerung wie `rr.rs::luma`.
fn luma3(c: vec3<f32>) -> f32 {
    return (c.x * 0.299 + c.y * 0.587) + c.z * 0.114;
}

struct Gb {
    pos: vec3<f32>,
    dist: f32,
    nrm: vec3<f32>,
    hit: f32,
    alb: vec3<f32>,
}

// Führungsfeld je Pixel laden (drei vec4: pos+dist, nrm+hit, alb).
fn gb_load(i: u32) -> Gb {
    let a = i * 3u;
    return Gb(guide[a].xyz, guide[a].w, guide[a + 1u].xyz, guide[a + 1u].w,
        guide[a + 2u].xyz);
}

// Quelle einer Stufe: `pix` ist ein Doppel-Puffer in zwei Hälften —
// Stufe k liest Hälfte `k & 1` und schreibt die andere. Stufe 0 liest
// das Rauschbild, das der Treiber vorab in Hälfte 0 gelegt hat. Die
// Felder sind vec4 (WGSL-vec3 hat Schrittweite 16 — vec4 ist das
// dichte Bildformat dieses Spiegels, rgb in .xyz).
fn src_at(i: u32) -> vec3<f32> {
    let base = (p.level & 1u) * p.n_pixels;
    return pix[base + i].xyz;
}

// Führung bestimmen: Primärstrahl mit Jitter aus dem Strom wie in
// `cs_pt_pass`, dann die Ersttreffer-Suche. Himmel: pos = ro + rd ·
// tmax, nrm = -rd, alb = 0, Trefferflag 0.
@compute @workgroup_size(64)
fn cs_rr_guide(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= p.n_pixels) {
        return;
    }
    let x = i % p.w;
    let y = i / p.w;
    rng = seed_pass(p.seed, p.pass_no, i);
    let fx = (f32(x) + next_u()) - f32(p.w) * 0.5;
    let fy = (f32(y) + next_u()) - f32(p.h) * 0.5;
    let px = p.cam_pos.w;
    let ro = p.cam_pos.xyz;
    let rd = norm3(p.cam_fwd.xyz + p.cam_right.xyz * (fx * px) + p.cam_up.xyz * (fy * px));
    var t: f32 = 0.0;
    var hit: f32 = 0.0;
    var hpos = vec3<f32>(0.0);
    var hn = vec3<f32>(0.0);
    var hd: f32 = 0.0;
    var hidx: f32 = 0.0;
    for (var it: u32 = 0u; it < p.max_steps; it = it + 1u) {
        let q = ro + rd * t;
        let r = sdf_dist(q);
        if (r.x < p.eps_hit) {
            hd = t - r.x;
            hpos = ro + rd * hd;
            hn = sdf_normal(hpos);
            hidx = r.y;
            hit = 1.0;
            break;
        }
        t = t + max(r.x, p.eps_step);
        if (t > p.tmax) {
            break;
        }
    }
    let b = i * 3u;
    if (hit == 0.0) {
        guide[b] = vec4<f32>(ro + rd * p.tmax, p.tmax);
        guide[b + 1u] = vec4<f32>(-rd, 0.0);
        guide[b + 2u] = vec4<f32>(0.0, 0.0, 0.0, 0.0);
        return;
    }
    var alb = vec3<f32>(0.0);
    if (hidx > 0.0) {
        alb = albedo[u32(hidx) - 1u].xyz;
    }
    guide[b] = vec4<f32>(hpos, hd);
    guide[b + 1u] = vec4<f32>(hn, hit);
    guide[b + 2u] = vec4<f32>(alb, 0.0);
}

// Eine À-Trous-Stufe: kantenvermeidender Mittelwert `h` über das
// Nachbarschaftsfeld der Schrittweite d = 2^level (Ort, Normale,
// Ebenabstand, Albedo als Gewichte), Detail `w = f − h`; ist `|w|`
// unter der Rauschschwelle `tau`, übernimmt `h`, sonst bleibt das
// Detail stehen (h + w wie im Kern ausgerechnet — keine Rückführung
// auf f, damit beide Seiten denselben Rundungspfad gehen).
@compute @workgroup_size(64)
fn cs_rr_level(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= p.n_pixels) {
        return;
    }
    let x = i % p.w;
    let y = i / p.w;
    let c = src_at(i);
    let gc = gb_load(i);
    let lc = luma3(c);
    let d = 1u << p.level;
    var sw: f32 = 0.0;
    var cr: f32 = 0.0;
    var cg: f32 = 0.0;
    var cb: f32 = 0.0;
    for (var oy: u32 = 0u; oy < 3u; oy = oy + 1u) {
        for (var ox: u32 = 0u; ox < 3u; ox = ox + 1u) {
            let xx = u32(clamp(i32(x) + (i32(ox) - 1) * i32(d), 0, i32(p.w) - 1));
            let yy = u32(clamp(i32(y) + (i32(oy) - 1) * i32(d), 0, i32(p.h) - 1));
            let q = yy * p.w + xx;
            let gq = gb_load(q);
            let sp = WK[ox] * WK[oy];
            let dn = max(0.0, 1.0 - dot(gc.nrm, gq.nrm));
            let wn = p.sn2 / (p.sn2 + dn * dn);
            let pd = abs(dot(gc.nrm, gq.pos - gc.pos)) / (gc.dist + gq.dist + 1e-3);
            let wp = p.sp2 / (p.sp2 + pd * pd);
            let ra = (abs(gc.alb.x - gq.alb.x) + abs(gc.alb.y - gq.alb.y)
                + abs(gc.alb.z - gq.alb.z))
                / (gc.alb.x + gq.alb.x + gc.alb.y + gq.alb.y + gc.alb.z + gq.alb.z + 1e-3);
            let wa = p.sa2 / (p.sa2 + ra * ra);
            let wgt = sp * wn * wp * wa;
            let v = src_at(q);
            sw = sw + wgt;
            cr = cr + v.x * wgt;
            cg = cg + v.y * wgt;
            cb = cb + v.z * wgt;
        }
    }
    let hr = cr / sw;
    let hg = cg / sw;
    let hb = cb / sw;
    let wr = c.x - hr;
    let wg = c.y - hg;
    let wb = c.z - hb;
    let m = max(max(abs(wr), abs(wg)), abs(wb));
    let s = 1.0 / sqrt(f32(p.pass_no));
    let tau = p.tau0 * s * (abs(lc) + p.flr);
    var res = vec3<f32>(hr, hg, hb);
    if (m > tau) {
        res = vec3<f32>(hr + wr, hg + wg, hb + wb);
    }
    // Zielhälfte = komplementäre Quelle (Doppel-Puffer wie der Swap
    // des Kerns).
    let dst = (1u - (p.level & 1u)) * p.n_pixels;
    pix[dst + i] = vec4<f32>(res, 0.0);
}
