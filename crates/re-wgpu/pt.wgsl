// M7 Box 1 — progressiver Path-Tracer: WGSL-Spiegel des CPU-Kerns
// `re_render::pt` (getrieben von `re_wgpu::PtGpu`). Paritäts-Doktrin:
// der Kern ist die Referenz, dieser Shader marschiert Zug für Zug
// nach — herstellerneutral, weil er keine eigenen Transzendenten
// kennt:
//
// * Zufall = `u32`-Kette (lowbias32, nur `xor/shr/mul`, bitgenau auf
//   jeder Plattform); Gleichverteilung = 2⁻²⁴-Skalierung (exakt).
// * Cosinus-Richtung = Malley-Projektion mit Verwerfungs-Scheibe:
//   nur `+ - * / sqrt`, kein `sin`/`cos` (`sqrt` ist in WGSL korrekt
//   gerundet; die Regel aus BUG-002).
// * Kamera, Himmel, Suchkonditionen kommen als Datum im Uniform.
// * Die Suche ist der genähte SDF-Kern (`sdf_common.wgsl` über die
//   beiden Naht-Marker dieses Wirts) — einzige Quelle mit dem
//   GI-Pfad; die Bounce-Schleife spiegelt `pt.rs::radiance` Zeile um
//   Zeile, inklusive Klammerung.
//
// Bug-Lehre (BUG-007): die Verwerfungsschleife in `cos_dir` ist eine
// gekappte `for`-Schleife, keine ungebundene `loop` mit `break`.
// Dieselbe Zugfolge brach auf Mesa/Naga als `loop` fehlerhaft
// zusammen — das `x` kam aus einem Voraus-Lesestatus des Stroms,
// obwohl der Strom selbst korrekt lief. Auch der Strom liegt nicht
// als weitergereichter Zeiger, sondern in einer private-Raste je
// Aufruf; das ist Struktur-, keine Zugfolge-Abweichung vom Kern.
//
// Akkumulation: jeder Pass schreibt je Pixel das laufende Mittel in
// `out.rgb` und die Passnummer in `out.w` (read-modify-write, ein
// Thread je Pixel — kein Wettlauf). Die Division durch `f32(pass_no)`
// ist beidseitig eine Division, nie eine Reziprok-Mult.

//@sdf_types

// Uniform-Spiegel zu `PtUni` in `src/pt.rs` — die Felder n_prims,
// max_steps, n_dirs, eps_hit, eps_step, tmax und ambient verlangt der
// genähte Kern; der Rest gehört dem Tracer.
struct PtParams {
    n_prims: u32,     // Anzahl Primitive der Szene
    n_pixels: u32,    // Breite mal Höhe des Bildes
    max_steps: u32,   // harte Schrittgrenze je Suche
    n_dirs: u32,      // nur vom genähten Sammel-Kern gelesen (0)
    pass_no: u32,     // laufender Pass (1-basiert) — Mittel-Divisor
    seed: u32,        // Stromwurzel
    max_depth: u32,   // diffuse Strecken je Pfad
    w: u32,           // Bildbreite in Pixeln
    eps_hit: f32,     // Oberflächenschwelle der Suche
    eps_step: f32,    // kleinster erlaubter Fortschritt
    tmax: f32,        // größte Laufweite
    pt_off: f32,      // Oberflächenabstand nach Streuschritt (= PT_OFF)
    ambient: vec3<f32>, // Himmelsstrahlung (Wort 48: 16-Ausrichtung)
    _pad0: f32,
    cam_pos: vec4<f32>,   // xyz Ursprung, w = pxscale
    cam_right: vec4<f32>,
    cam_up: vec4<f32>,
    cam_fwd: vec4<f32>,
}

@group(0) @binding(0) var<uniform> p: PtParams;
@group(0) @binding(1) var<storage, read> prims: array<SdfPrimG>;
@group(0) @binding(2) var<storage, read> albedo: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> out: array<vec4<f32>>;

//@sdf_common

// lowbias32 — identisch zu `pt.rs::hash32`; u32-Rechnung wrappt, also
// bitgleich auf jeder Plattform.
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

// Der Strom je Aufruf in einer privaten Raste (siehe Kopf-Notiz zu
// BUG-007). Zug um Zug wie `pt.rs::next`: hash vorziehen, abschöpfen.
var<private> rng: u32;

fn next_u() -> f32 {
    rng = hash32(rng);
    return unif(rng);
}

fn seed_pass(seed: u32, pass_no: u32, pix: u32) -> u32 {
    return hash32(seed ^ (pass_no * 0x9E3779B9u) ^ (pix * 0x85EBCA77u));
}

// Tangentialvektor — Achsenwahl mit Gleichstand x<y<z, exakte
// Vergleiche; identisch zu `pt.rs::basis_t`.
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

// Cosinus-gewichtete Richtung (Malley, Verwerfungs-Scheibe) — Zug für
// Zug wie `pt.rs::cos_dir`. Die Verwerfungsschleife ist hart gekappt
// (64 Versuche — die Kette bricht statistisch nie aus): eine
// ungebundene `loop` mit `break` wurde auf Mesa/Naga fehlerhaft
// zusammengeführt (BUG-007).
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

// Ein Streupfad — Spiegel von `pt.rs::radiance`: Suche wie in
// `cs_sdf_trace`, dann Emission (Ende), Diffusfläche (Durchgriff mal
// Albedo, neuer Ursprung um pt_off, cosine-gewichtete Richtung) oder
// Himmel beim Ausstieg. Kein Russian-Roulette: Depth-Cap.
fn radiance(ro: vec3<f32>, rd0: vec3<f32>) -> vec3<f32> {
    var acc = vec3<f32>(0.0);
    var thr = vec3<f32>(1.0);
    var o = ro;
    var d = rd0;
    for (var b: u32 = 0u; b < p.max_depth; b = b + 1u) {
        var t: f32 = 0.0;
        var hit: f32 = 0.0;
        var hpos = vec3<f32>(0.0);
        var hn = vec3<f32>(0.0);
        var he = vec3<f32>(0.0);
        var hidx: f32 = 0.0;
        for (var it: u32 = 0u; it < p.max_steps; it = it + 1u) {
            let q = o + d * t;
            let r = sdf_dist(q);
            if (r.x < p.eps_hit) {
                let t2 = t - r.x;
                hpos = o + d * t2;
                hn = sdf_normal(hpos);
                hidx = r.y;
                if (r.y > 0.0) {
                    he = prims[u32(r.y) - 1u].d.xyz;
                }
                hit = 1.0;
                break;
            }
            t = t + max(r.x, p.eps_step);
            if (t > p.tmax) {
                break;
            }
        }
        if (hit == 0.0) {
            acc = acc + thr * p.ambient;
            break;
        }
        if (he.x > 0.0 || he.y > 0.0 || he.z > 0.0) {
            acc = acc + thr * he;
            break;
        }
        thr = thr * albedo[u32(hidx) - 1u].xyz;
        o = hpos + hn * p.pt_off;
        d = cos_dir(hn);
    }
    return acc;
}

// Ein progressiver Pass: je Pixel ein frischer Strom (Seed aus Saat,
// Passnummer und Pixelindex), Primärstrahl mit Jitter, ein Pfad,
// laufendes Mittel in out.
@compute @workgroup_size(64)
fn cs_pt_pass(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= p.n_pixels) {
        return;
    }
    let h = p.n_pixels / p.w;
    let x = i % p.w;
    let y = i / p.w;
    rng = seed_pass(p.seed, p.pass_no, i);
    let fx = (f32(x) + next_u()) - f32(p.w) * 0.5;
    let fy = (f32(y) + next_u()) - f32(h) * 0.5;
    let px = p.cam_pos.w;
    let ro = p.cam_pos.xyz;
    let rd = norm3(p.cam_fwd.xyz + p.cam_right.xyz * (fx * px) + p.cam_up.xyz * (fy * px));
    let rad = radiance(ro, rd);
    let prev = out[i];
    out[i] = vec4<f32>(prev.xyz + (rad - prev.xyz) / f32(p.pass_no), f32(p.pass_no));
}
