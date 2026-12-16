// field.wgsl — GPU-Spiegel des Euler-Windfelds `re_fields::Field`
// (M17, Kasten 1, Box C). Takt für Takt gespiegelt: identische
// Schrittfolge (pin → Relaxation → Wirbelstärke → Drallkraft →
// Divergenz → Jacobi → Gradientenabzug → Advektion → pin),
// identische Formeln, identische Operationsklammerung — nur so
// prüft das Parity-Tor (tests/field.rs) gegen die CPU-Referenz.
// Compute-only, downlevel-tauglich (Storage-Buffer statt Texturen).
//
// Die Turbulenz zieht der Brunnen weiterhin auf der CPU: je Takt
// liegt eine Rauschmatte im Uniform-Vertrag (binding 3), gezogen aus
// derselben SplitMix64-Folge wie im Kern — der Shader selbst rechnet
// keinen Zufall (kein u64 unter downlevel-Limits).
//
// Puffer-Layout (f32, n = w·h, Zeilenmajor, Zellindex i = y·w + x):
// Binding 1 (Hauptpaket):
//   [0·n, 2·n)  vel    (X und Z je Zelle, i·2, i·2+1)
//   [2·n, 3·n)  omega  (Wirbelstärke)
//   [3·n, 4·n)  div    (Divergenz)
//   [4·n, 5·n)  solid  (1 = Feststoff, 0 = Fluid)
//   [5·n, 6·n)  druckA (Jacobi-Region A)
//   [6·n, 7·n)  druckB (Jacobi-Region B)
// Binding 2 (Advektionsquelle — eigener Buffer, wgpu verbietet
// Selbstkopien im selben Buffer):
//   [0·n, 2·n)  src    (XZ wie vel)
// Binding 3 (Rauschmatte des Takts — vom CPU-Brunnen gezogen und
// hochgeladen, XZ je Zelle; Rand und Feststoff null):
//   [0·n, 2·n)  noise
// Die Jacobi-PingPong-Richtung steckt im Uniform (b_src → b_dst),
// der Gradientenabzug liest die Endregion des Takts.

struct Uni {
    w: u32,
    h: u32,
    n: u32,
    _pad: u32,
    wind: vec2<f32>,
    dt: f32,
    cell: f32,
    vort: f32,   // ε der Wirbelstärke-Einschnürung
    eps: f32,    // Drall-Schwelle (DRALL_EPS)
    relax: f32,  // Relaxationsrate zum Grundwind (RELAX)
    turb: f32,   // Stärke der Zufallsstöße (0 = Brunnenruhe)
    b_src: u32, // Druck-Leseregion (Float-Offset)
    b_dst: u32, // Druck-Schreibregion (Float-Offset)
    _pad2: vec2<f32>,
};

@group(0) @binding(0) var<uniform> uni: Uni;
@group(0) @binding(1) var<storage, read_write> buf: array<f32>;
@group(0) @binding(2) var<storage, read_write> srcb: array<f32>;
@group(0) @binding(3) var<storage, read> noise: array<f32>;

// Regionen im Hauptpaket — dieselben Vervielfacher wie der Treiber.
fn o_om() -> u32 {
    return uni.n * 2u;
}
fn o_dv() -> u32 {
    return uni.n * 3u;
}
fn o_so() -> u32 {
    return uni.n * 4u;
}
fn o_pa() -> u32 {
    return uni.n * 5u;
}
fn o_pb() -> u32 {
    return uni.n * 6u;
}

fn solid_at(i: u32) -> bool {
    return buf[o_so() + i] > 0.5;
}

fn vel_at(i: u32) -> vec2<f32> {
    return vec2<f32>(buf[i * 2u], buf[i * 2u + 1u]);
}

fn set_vel(i: u32, v: vec2<f32>) {
    buf[i * 2u] = v.x;
    buf[i * 2u + 1u] = v.y;
}

// Bilineare Mischung — feste Operationsfolge wie `mix` im Kern,
// kein fma: a·(1−t) + b·t mit zwischengespeichertem (1−t).
fn lerp2(a: vec2<f32>, b: vec2<f32>, t: f32) -> vec2<f32> {
    let s = 1.0 - t;
    return vec2<f32>(a.x * s + b.x * t, a.y * s + b.y * t);
}

// Anheften + Relaxation (Schritte 1 und 2 ohne Turbulenz):
// Feststoff auf Ruhe, Rand auf Grundwind, innere Fluidzellen
// relaxing zum Grundwind. Rand und Feststoff sind von der
// Relaxation ausgeschlossen — dieselbe Teilmenge wie im Kern.
@compute @workgroup_size(8, 8)
fn cs_pin_force(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= uni.w || y >= uni.h) {
        return;
    }
    let i = y * uni.w + x;
    if solid_at(i) {
        set_vel(i, vec2<f32>(0.0, 0.0));
        return;
    }
    if (x == 0u || y == 0u || x == uni.w - 1u || y == uni.h - 1u) {
        set_vel(i, uni.wind);
        return;
    }
    let v = vel_at(i);
    var vx = v.x + ((uni.wind.x - v.x) * uni.relax);
    var vy = v.y + ((uni.wind.y - v.y) * uni.relax);
    // Zufallsstöße aus der hochgeladenen Rauschmatte — dieselbe
    // Guard wie im Kern: bei turbulence = 0 bleibt der Brunnen ruhig.
    if (uni.turb > 0.0) {
        vx += uni.turb * noise[i * 2u];
        vy += uni.turb * noise[i * 2u + 1u];
    }
    set_vel(i, vec2<f32>(vx, vy));
}

// ω = ∂v/∂x − ∂u/∂z (zentrale Differenzen) auf allen inneren
// Zellen — auch an Feststoffen, wie im Kern (Haftbedingung).
@compute @workgroup_size(8, 8)
fn cs_omega(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x == 0u || y == 0u || x >= uni.w - 1u || y >= uni.h - 1u) {
        return;
    }
    let i = y * uni.w + x;
    let l = vel_at(i - 1u);
    let r = vel_at(i + 1u);
    let u = vel_at(i - uni.w);
    let d = vel_at(i + uni.w);
    buf[o_om() + i] = ((r.y - l.y) - (d.x - u.x)) * 0.5;
}

// ω-Klammer über den Regionen-Offset — als Funktion, WGSL hat keine Lambdas.
fn om_at(i: u32) -> f32 {
    return buf[o_om() + i];
}

// Drallkraft ε·cell·dt·(N×ω) mit harter Schwelle gegen Null.
@compute @workgroup_size(8, 8)
fn cs_vortex(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x == 0u || y == 0u || x >= uni.w - 1u || y >= uni.h - 1u) {
        return;
    }
    let i = y * uni.w + x;
    if solid_at(i) {
        return;
    }
    let nx = (abs(om_at(i + 1u)) - abs(om_at(i - 1u))) * 0.5;
    let nz = (abs(om_at(i + uni.w)) - abs(om_at(i - uni.w))) * 0.5;
    let len = sqrt(nx * nx + nz * nz);
    if (len > uni.eps) {
        let inv = 1.0 / len;
        let ox = om_at(i);
        let k = (uni.vort * uni.cell) * uni.dt;
        let v = vel_at(i);
        set_vel(
            i,
            vec2<f32>(v.x + ((k * (nz * inv)) * ox), v.y - ((k * (nx * inv)) * ox)),
        );
    }
}

// Divergenz freier Zellen; Feststoffe: Divergenz und beide
// Druckregionen auf null (Neumann-Rand + Null-Druck, wie im Kern).
@compute @workgroup_size(8, 8)
fn cs_div(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x == 0u || y == 0u || x >= uni.w - 1u || y >= uni.h - 1u) {
        return;
    }
    let i = y * uni.w + x;
    if solid_at(i) {
        buf[o_dv() + i] = 0.0;
        buf[o_pa() + i] = 0.0;
        buf[o_pb() + i] = 0.0;
        return;
    }
    let l = vel_at(i - 1u);
    let r = vel_at(i + 1u);
    let u = vel_at(i - uni.w);
    let d = vel_at(i + uni.w);
    buf[o_dv() + i] = ((r.x - l.x) + (d.y - u.y)) * 0.5;
}

// Ein Jacobi-Schritt: Mittel der Nicht-Feststoff-Nachbarn minus
// Divergenz. Nachbarn in Kern-Reihenfolge: links, rechts, oben,
// unten. b_src/b_dst steuert der Treiber (PingPong).
@compute @workgroup_size(8, 8)
fn cs_jacobi(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x == 0u || y == 0u || x >= uni.w - 1u || y >= uni.h - 1u) {
        return;
    }
    let i = y * uni.w + x;
    if solid_at(i) {
        buf[uni.b_dst + i] = 0.0;
        return;
    }
    var sum = 0.0;
    var cnt = 0.0;
    if (!solid_at(i - 1u)) {
        sum += buf[uni.b_src + (i - 1u)];
        cnt += 1.0;
    }
    if (!solid_at(i + 1u)) {
        sum += buf[uni.b_src + (i + 1u)];
        cnt += 1.0;
    }
    if (!solid_at(i - uni.w)) {
        sum += buf[uni.b_src + (i - uni.w)];
        cnt += 1.0;
    }
    if (!solid_at(i + uni.w)) {
        sum += buf[uni.b_src + (i + uni.w)];
        cnt += 1.0;
    }
    if (cnt > 0.0) {
        buf[uni.b_dst + i] = (sum - buf[o_dv() + i]) / cnt;
    } else {
        buf[uni.b_dst + i] = 0.0;
    }
}

// Gradientenabzug: Nur Nicht-Feststoff-Nachbarn tragen; Feststoff-
// Nachbarn spiegeln den eigenen Druck (Neumann-Hälfte des Randes).
@compute @workgroup_size(8, 8)
fn cs_grad(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x == 0u || y == 0u || x >= uni.w - 1u || y >= uni.h - 1u) {
        return;
    }
    let i = y * uni.w + x;
    if solid_at(i) {
        return;
    }
    let bs = uni.b_src;
    let pl = select(buf[bs + (i - 1u)], buf[bs + i], solid_at(i - 1u));
    let pr = select(buf[bs + (i + 1u)], buf[bs + i], solid_at(i + 1u));
    let pu = select(buf[bs + (i - uni.w)], buf[bs + i], solid_at(i - uni.w));
    let pd = select(buf[bs + (i + uni.w)], buf[bs + i], solid_at(i + uni.w));
    let v = vel_at(i);
    set_vel(i, vec2<f32>(v.x - ((pr - pl) * 0.5), v.y - ((pd - pu) * 0.5)));
}

// Semi-Lagrangisch: zurückverfolgen, bilinear in src abtasten,
// klemmend aufs Gitter — dieselbe Verfolgung wie im Kern.
@compute @workgroup_size(8, 8)
fn cs_advect(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x == 0u || y == 0u || x >= uni.w - 1u || y >= uni.h - 1u) {
        return;
    }
    let i = y * uni.w + x;
    if solid_at(i) {
        return;
    }
    let v = vec2<f32>(srcb[i * 2u], srcb[i * 2u + 1u]);
    let gx = clamp(f32(x) - ((uni.dt * v.x) / uni.cell), 0.0, f32(uni.w - 1u));
    let gz = clamp(f32(y) - ((uni.dt * v.y) / uni.cell), 0.0, f32(uni.h - 1u));
    let ix = u32(gx);
    let iz = u32(gz);
    let ix1 = min(ix + 1u, uni.w - 1u);
    let iz1 = min(iz + 1u, uni.h - 1u);
    let fx = gx - f32(ix);
    let fz = gz - f32(iz);
    let a = vec2<f32>(srcb[(iz * uni.w + ix) * 2u], srcb[(iz * uni.w + ix) * 2u + 1u]);
    let b = vec2<f32>(srcb[(iz * uni.w + ix1) * 2u], srcb[(iz * uni.w + ix1) * 2u + 1u]);
    let c = vec2<f32>(srcb[(iz1 * uni.w + ix) * 2u], srcb[(iz1 * uni.w + ix) * 2u + 1u]);
    let d = vec2<f32>(srcb[(iz1 * uni.w + ix1) * 2u], srcb[(iz1 * uni.w + ix1) * 2u + 1u]);
    let out = lerp2(lerp2(a, b, fx), lerp2(c, d, fx), fz);
    set_vel(i, out);
}

// Anheften am Taktende — Schritt 6 der Doktrin.
@compute @workgroup_size(8, 8)
fn cs_pin(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= uni.w || y >= uni.h) {
        return;
    }
    let i = y * uni.w + x;
    if solid_at(i) {
        set_vel(i, vec2<f32>(0.0, 0.0));
    } else if (x == 0u || y == 0u || x == uni.w - 1u || y == uni.h - 1u) {
        set_vel(i, uni.wind);
    }
}
