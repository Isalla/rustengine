// VFX-Overlay-Pass (M8, optionale Schnellstraße): dieselbe Charge wie
// `fx.wgsl`, aber als instanzierte Billboard-Quads mit Hardware-Blend.
// Der Sammel-Pass bleibt die Paritäts-Wahrheit (CPU = `re_vfx::raster`);
// dieser Pfad spiegelt deren Zug-für-Zug-Rechnung im Fragment — nur
// sitzt die Addition nicht im Shader, sondern in der additiven Blende
// (One/One) auf einem Rgba16Float-Ziel.
//
// Vertrag mit der CPU-Referenz (`re-vfx/src/raster.rs`):
// * Projektion, Radius (`size·size_scale/cw`) und Fall-off (`(1−d²)²`)
//   sind Zug für Zug dieselben Rechenschritte.
// * Das Quadrat reicht exakt bis `px ± r`; ein Pixelzentrum mit
//   `d ≥ 1` trägt nicht bei (der Sampler wirft es ohnehin mit Beitrag 0
//   heraus — beidseitig dieselbe Schwelle).
// * Hintere (`cw ≤ 0.0001`) und entartete (`size ≤ 0`, `r ≤ 0`)
//   Teilchen werden im Vertex-Shader auf ein Rechteck außerhalb des
//   Bildschirms gelegt — sie erreichen keine Faser.
//
// Die Konstanten (Zentrum, Kehrradius, Farbe) sind auf allen vier
// Ecken dieselben — die Perspektiv-Interpolation einer Konstanten ist
// mathematisch die Identität; sie trägt nur ulp-Rundung, die das
// Halbformat-Band des Tores ohnehin um Größenordnungen unterschreitet.
// (`@flat` verbietet WGSL für Fließkommavariablen.)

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

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) center: vec2<f32>,
    @location(1) inv_r: f32,
    @location(2) farbe: vec4<f32>,
}

@vertex
fn vs_overlay(
    @builtin(vertex_index) vi: u32,
    @builtin(instance_index) ii: u32,
) -> VsOut {
    var ecken = array<vec2<f32>, 4>(
        vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0));
    var aus = VsOut();
    let p = parts[ii];
    if (p.size <= 0.0) {
        aus.clip = vec4(2.0, 2.0, 0.0, 1.0);
        aus.center = vec2(0.0);
        aus.inv_r = 0.0;
        aus.farbe = vec4(0.0);
        return aus;
    }
    let c = uni.view_proj * vec4(p.pos, 1.0);
    let cw = c.w;
    if (cw <= 0.0001) {
        aus.clip = vec4(2.0, 2.0, 0.0, 1.0);
        aus.center = vec2(0.0);
        aus.inv_r = 0.0;
        aus.farbe = vec4(0.0);
        return aus;
    }
    let px = (c.x / cw * 0.5 + 0.5) * uni.res.x;
    let py = (0.5 - c.y / cw * 0.5) * uni.res.y;
    let r = p.size * uni.size_scale / cw;
    if (r <= 0.0) {
        aus.clip = vec4(2.0, 2.0, 0.0, 1.0);
        aus.center = vec2(0.0);
        aus.inv_r = 0.0;
        aus.farbe = vec4(0.0);
        return aus;
    }
    // Ecke in NDC, über cw skaliert: dieselbe Division wie die CPU,
    // nur vor die Clip-Addition gezogen.
    let nx = ecken[vi].x * (2.0 * r / uni.res.x);
    let ny = ecken[vi].y * (2.0 * r / uni.res.y);
    aus.clip = vec4(c.x + c.w * nx, c.y + c.w * ny, 0.0, c.w);
    aus.center = vec2(px, py);
    aus.inv_r = 1.0 / r;
    aus.farbe = p.color;
    return aus;
}

@fragment
fn fs_overlay(
    @builtin(position) fc4: vec4<f32>,
    @location(0) center: vec2<f32>,
    @location(1) inv_r: f32,
    @location(2) farbe: vec4<f32>,
) -> @location(0) vec4<f32> {
    let dx = fc4.x - center.x;
    let dy = fc4.y - center.y;
    let d = sqrt(dx * dx + dy * dy) * inv_r;
    if (d >= 1.0) {
        // Außerhalb der Scheibe: additiver Nullebeitrag (kein discard —
        // die Blende macht aus 0 von allein eine No-Op).
        return vec4(0.0);
    }
    let s = 1.0 - d * d;
    let a = s * s * farbe.a;
    return vec4(farbe.r * a, farbe.g * a, farbe.b * a, a);
}
