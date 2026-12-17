// Screen-Space-God-Rays (M18 Kiste 2, der Web-Boden): der Radial-Tritt
// — Zug-fuer-Zug-Spiegel des CPU-Kerns `re_render::godrays::gluhen`.
//
// Je Pixel wandert ein Taster in festen Schritten zur Sonne, sammelt
// den Masken-Wert am naechsten Texel (runden, kein Mischen) mit
// geometrischer Abblendung und schreibt das gewichtete Mittel mal
// Belichtung, geklemmt. Das `schritt`-Feld traegt den Rust-seitig
// berechneten Quotienten `dichte / stiche` — dasselbe Wort, keine
// zweite Division. Compute-only, Puffer ein/aus — downlevel-freundlich
// wie `field.wgsl` (Browser inklusive).
//
// Bindungen (Layout-Spiegel-Pflicht in `src/godrays.rs`):
//   b0 uniform  GlowUni
//   b1 storage<read>        maske   (n mal f32)
//   b2 storage<read_write>  ausgang (n mal f32)

struct GlowUni {
    breit: u32,
    hoch: u32,
    stiche: u32,
    _pad: u32,
    sonne: vec2<f32>,
    schritt: f32,
    _pad2: f32,
    entscheid: f32,
    gewicht: f32,
    _pad3: f32,
    _pad4: f32,
    _pad5: f32,
    _pad6: f32,
}

@group(0) @binding(0) var<uniform> u: GlowUni;
@group(0) @binding(1) var<storage, read> maske: array<f32>;
@group(0) @binding(2) var<storage, read_write> ausgang: array<f32>;

@compute @workgroup_size(8, 8)
fn cs_glow(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= u.breit || y >= u.hoch) {
        return;
    }
    let bw = f32(u.breit);
    let bh = f32(u.hoch);
    var summe = 0.0;
    var waegung = 0.0;
    var zehr = 1.0;
    var px = f32(x);
    var py = f32(y);
    for (var i: u32 = 0u; i <= u.stiche; i = i + 1u) {
        let ix = round(px);
        let iy = round(py);
        var m = 0.0;
        if (ix >= 0.0 && iy >= 0.0 && ix < bw && iy < bh) {
            m = clamp(maske[u32(iy) * u.breit + u32(ix)], 0.0, 1.0);
        }
        summe = summe + m * zehr;
        waegung = waegung + zehr;
        zehr = zehr * u.entscheid;
        px = px + (u.sonne.x - px) * u.schritt;
        py = py + (u.sonne.y - py) * u.schritt;
    }
    let wert = (summe / waegung) * u.gewicht;
    ausgang[y * u.breit + x] = clamp(wert, 0.0, 1.0);
}
