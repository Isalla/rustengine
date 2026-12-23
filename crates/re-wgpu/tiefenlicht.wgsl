// M25 Kiste 3 — Tiefenlicht: Spiegel von
// `re_render::tiefenlicht::tiefen_blick`, Zug fuer Zug. Die
// Normierung des Blicks ist dieselbe sqrt-Form wie im Kern, das
// Snell-Fenster klemmt linear, und der Beer-Fade ist die rationale
// Form aus `brechung.wgsl` — fuer Weg und Kameratiefe. Das
// Parity-Tor tests/tiefenlicht.rs: saubere Achs-Sonden treffen
// BITGENAU, wilde Richtungen sitzen innerhalb der FMA-Ulps.

struct Uni {
    anzahl: u32,
    polster: u32,
    kameratiefe: f32,
    rot: f32,
    gruen: f32,
    blau: f32,
    truebung: f32,
};

@group(0) @binding(0) var<uniform> uni: Uni;
// Sonde zu vier f32: Blick x/y/z (y ist das Lot) und die Strecke.
@group(0) @binding(1) var<storage, read> orte: array<vec4<f32>>;
// Je Sonde zwolf f32: Fenster, Daempfung rgb, Umgebung rgb, Haut rgb,
// zwei Polsterwoerter.
@group(0) @binding(2) var<storage, read_write> ergebnis: array<f32>;

const COS_FENSTER : f32 = 0.75;

fn durchlaessigkeit(strecke : f32, k : f32, g : f32, b : f32, tr : f32) -> vec3<f32> {
    // Rationale Beer-Form — Zug fuer Zug `brechungsdurchlaessigkeit`.
    let d = max(strecke, 0.0);
    let klemme = clamp(tr, 1e-3, 1.0);
    let st = d * 3.0 / klemme;
    return vec3<f32>(
        1.0 / (1.0 + k * st),
        1.0 / (1.0 + g * st),
        1.0 / (1.0 + b * st),
    );
}

@compute @workgroup_size(64)
fn cs_tiefenlicht(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= uni.anzahl) {
        return;
    }
    let s = orte[i];
    // Der Treiber wacht ueber Endlichkeit; hier nur die Rechnung.
    let laenge = sqrt(s.x * s.x + s.y * s.y + s.z * s.z);
    let aufwaerts = s.y / laenge;
    let fenster = clamp((aufwaerts - COS_FENSTER) / (1.0 - COS_FENSTER), 0.0, 1.0);
    // Weg und Kameratiefe durch dieselbe rationale Beer-Form.
    let d = durchlaessigkeit(s.w, uni.rot, uni.gruen, uni.blau, uni.truebung);
    let u = durchlaessigkeit(uni.kameratiefe, uni.rot, uni.gruen, uni.blau, uni.truebung);
    let o = i * 12u;
    ergebnis[o] = fenster;
    ergebnis[o + 1u] = d.x;
    ergebnis[o + 2u] = d.y;
    ergebnis[o + 3u] = d.z;
    ergebnis[o + 4u] = u.x;
    ergebnis[o + 5u] = u.y;
    ergebnis[o + 6u] = u.z;
    ergebnis[o + 7u] = fenster * u.x;
    ergebnis[o + 8u] = fenster * u.y;
    ergebnis[o + 9u] = fenster * u.z;
    ergebnis[o + 10u] = 0.0;
    ergebnis[o + 11u] = 0.0;
}
