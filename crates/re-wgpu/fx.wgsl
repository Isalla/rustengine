// VFX-Billboard-Pass (M8 Box B) — Spiegel von `re_vfx::raster::splat`.
// Der Vertrag (Projektion, Radius, Fall-off, additive Summe) steht in
// den Moduldokumenten von `re-vfx/src/raster.rs`.
//
// Bauform: ein Dreieck über den ganzen Bildschirm, jede Faser summiert
// die Charge im Storage-Buffer in derselben Reihenfolge wie die
// CPU-Schleife — Startfläche zuerst, dann Teilchen für Teilchen.
// Kein Blend-State, kein Pixelkanten-Raten: beide Seiten rechnen
// dieselbe Addition, darum ist die Toleranzfamilie „within“ (ulps von
// Division und `sqrt`). Das ist dieselbe Doktrin wie bei `bake` und
// `offline`: der Kern ist die Wahrheit, der Shader spiegelt Zug für Zug.

struct FxUni {
    view_proj: mat4x4<f32>,
    size_scale: f32,
    count: u32,
    res: vec2<f32>,
    clear: vec4<f32>,
}

struct Part {
    pos: vec3<f32>,
    size: f32,
    color: vec4<f32>,
}

@group(0) @binding(0) var<uniform> uni: FxUni;
@group(0) @binding(1) var<storage, read> parts: array<Part>;

@vertex
fn vs_fx(@builtin(vertex_index) vi: u32) -> @builtin(position) vec4<f32> {
    // Überdimensionales Dreieck: deckt den Viewport mit einem Umlauf.
    var ecken = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    return vec4<f32>(ecken[vi], 0.0, 1.0);
}

@fragment
fn fs_fx(@builtin(position) fc4: vec4<f32>) -> @location(0) vec4<f32> {
    let fc = fc4.xy;
    var sum = uni.clear;
    for (var i: u32 = 0u; i < uni.count; i = i + 1u) {
        let p = parts[i];
        if (p.size <= 0.0) {
            continue;
        }
        let c = uni.view_proj * vec4<f32>(p.pos, 1.0);
        let cw = c.w;
        if (cw <= 0.0001) {
            continue;
        }
        let px = (c.x / cw * 0.5 + 0.5) * uni.res.x;
        let py = (0.5 - c.y / cw * 0.5) * uni.res.y;
        let r = p.size * uni.size_scale / cw;
        if (r <= 0.0) {
            continue;
        }
        // Probe auf dem Pixelzentrum (x+0.5, y+0.5), wie die CPU.
        let dx = fc.x - px;
        let dy = fc.y - py;
        let d = sqrt(dx * dx + dy * dy) / r;
        if (d >= 1.0) {
            continue;
        }
        let s = 1.0 - d * d;
        let a = s * s * p.color.a;
        sum = sum + vec4<f32>(p.color.r * a, p.color.g * a, p.color.b * a, a);
    }
    return sum;
}
