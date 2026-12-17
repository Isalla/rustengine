// Film-Kaestchen — Zug-fuer-Zug-Spiegel des CPU-Kerns
// `re_render::film` (M18 Kiste 6). Sechs Compute-Eintraege ueber
// einem einzigen Eingabelager (`daten`) und einem Ausgabenlager
// (`aus`), alle in Pixelkoordinaten — derselbe Block-Grundriss wie
// bei VSM und Glanz (downlevel: maximal vier Storage-Puffer je
// Stufe). Die Zug-Ordnung (Taps, Achsen, Kanale) ist Teil des
// Vertrags; der Kern geht jede Summe genau so.
//
// Feldfolge und Nummern müssen zu `src/film.rs` passen.

struct FilmUni {
    breite: u32,
    hohe: u32,
    rand: u32, // Zelt-/Scheibenradius, bei cs_zug die Schrittzahl
    pad0: u32,
    schwelle: f32,
    staeke: f32,
    fokus: f32,
    skala: f32,
    stoerung: f32,
    korn: f32,
    aberration: f32,
    saat: u32,
};

@group(0) @binding(0) var<uniform> uni: FilmUni;
@group(0) @binding(1) var<storage, read> daten: array<f32>;
@group(0) @binding(2) var<storage, read_write> aus: array<f32>;

fn luma(c: vec3<f32>) -> f32 {
    return 0.299 * c.r + 0.587 * c.g + 0.114 * c.b;
}

fn leuchtpass(c: vec3<f32>, schwelle: f32) -> vec3<f32> {
    let l = luma(c);
    if (l <= schwelle) {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    let k = (l - schwelle) / l;
    return c * k;
}

/// RGB-Texel eines Blocks mit Klemmung an den Rand.
fn texel(block: u32, px: u32, py: u32) -> vec3<f32> {
    let x = min(px, uni.breite - 1u);
    let y = min(py, uni.hohe - 1u);
    let i = (y * uni.breite + x) * 3u + block;
    return vec3<f32>(daten[i], daten[i + 1u], daten[i + 2u]);
}

/// Bilinearer Abzug — Kanal fuer Kanal dieselbe Mischordnung wie der
/// Kern.
fn abzug(block: u32, fx: f32, fy: f32) -> vec3<f32> {
    let gx = clamp(fx, 0.0, f32(uni.breite) - 1.0);
    let gy = clamp(fy, 0.0, f32(uni.hohe) - 1.0);
    let x0 = u32(floor(gx));
    let y0 = u32(floor(gy));
    let x1 = min(x0 + 1u, uni.breite - 1u);
    let y1 = min(y0 + 1u, uni.hohe - 1u);
    let tx = gx - f32(x0);
    let ty = gy - f32(y0);
    let a0 = texel(block, x0, y0);
    let a1 = texel(block, x1, y0);
    let b0 = texel(block, x0, y1);
    let b1 = texel(block, x1, y1);
    let r = (a0.r * (1.0 - tx) + a1.r * tx) * (1.0 - ty)
        + (b0.r * (1.0 - tx) + b1.r * tx) * ty;
    let g = (a0.g * (1.0 - tx) + a1.g * tx) * (1.0 - ty)
        + (b0.g * (1.0 - tx) + b1.g * tx) * ty;
    let b = (a0.b * (1.0 - tx) + a1.b * tx) * (1.0 - ty)
        + (b0.b * (1.0 - tx) + b1.b * tx) * ty;
    return vec3<f32>(r, g, b);
}

/// lowbias32 — Wort fuer Wort der Kern-Hash (Ganzzahloperationen sind
/// auf beiden Seiten exakt).
fn hash32(v: u32) -> u32 {
    var x = v;
    x = x ^ (x >> 16u);
    x = x * 0x7feb352du;
    x = x ^ (x >> 15u);
    x = x * 0x846ca68bu;
    x = x ^ (x >> 16u);
    return x;
}

fn unif(h: u32) -> f32 {
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

fn korn_wert(saat: u32, px: u32, py: u32) -> f32 {
    let h = hash32(saat ^ (px * 374761393u + py * 668265263u));
    return unif(h) * 2.0 - 1.0;
}

fn set_rgb(px: u32, py: u32, c: vec3<f32>) {
    let i = (py * uni.breite + px) * 3u;
    aus[i] = c.r;
    aus[i + 1u] = c.g;
    aus[i + 2u] = c.b;
}

// ── cs_bloomh: Leuchtpass + horizontaler Zelt-Pass ────────────────────

@compute @workgroup_size(8, 8)
fn cs_bloomh(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uni.breite || gid.y >= uni.hohe) {
        return;
    }
    let rn = f32(uni.rand + 1u);
    let norm = vec3<f32>(rn * rn);
    var summe = vec3<f32>(0.0, 0.0, 0.0);
    for (var i = 0u; i <= uni.rand; i = i + 1u) {
        let d = i32(i) - i32(uni.rand);
        let sx = max(0i, min(i32(gid.x) + d, i32(uni.breite) - 1i));
        let w = f32(uni.rand + 1u - u32(abs(d)));
        summe = summe + leuchtpass(texel(0u, u32(sx), gid.y), uni.schwelle) * w;
    }
    set_rgb(gid.x, gid.y, summe / norm);
}

// ── cs_bloomv: vertikaler Zelt-Pass ueber dem Zwischenspiel und
// Verstaerkung des Originals ────────────────────────────────────────────

@compute @workgroup_size(8, 8)
fn cs_bloomv(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uni.breite || gid.y >= uni.hohe) {
        return;
    }
    let zw = 3u * uni.breite * uni.hohe;
    let rn = f32(uni.rand + 1u);
    let norm = vec3<f32>(rn * rn);
    var summe = vec3<f32>(0.0, 0.0, 0.0);
    for (var i = 0u; i <= uni.rand; i = i + 1u) {
        let d = i32(i) - i32(uni.rand);
        let sy = max(0i, min(i32(gid.y) + d, i32(uni.hohe) - 1i));
        let w = f32(uni.rand + 1u - u32(abs(d)));
        summe = summe + texel(zw, gid.x, u32(sy)) * w;
    }
    let b = summe / norm;
    set_rgb(gid.x, gid.y, texel(0u, gid.x, gid.y) + b * uni.staeke);
}

// ── cs_schaerfe: Kreis der Unschuerfe als Kasten-Mittel ───────────────

@compute @workgroup_size(8, 8)
fn cs_schaerfe(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uni.breite || gid.y >= uni.hohe) {
        return;
    }
    let tblock = 3u * uni.breite * uni.hohe;
    let i = gid.y * uni.breite + gid.x;
    let coc = abs(daten[tblock + i] - uni.fokus) * uni.skala;
    if (coc < 1.0) {
        set_rgb(gid.x, gid.y, texel(0u, gid.x, gid.y)); // Fokalebene: heilig
        return;
    }
    let r = min(u32(coc), uni.rand);
    let ri = i32(r);
    var summe = vec3<f32>(0.0, 0.0, 0.0);
    for (var dy = -ri; dy <= ri; dy = dy + 1i) {
        for (var dx = -ri; dx <= ri; dx = dx + 1i) {
            summe = summe + texel(
                0u,
                u32(max(0i, min(i32(gid.x) + dx, i32(uni.breite) - 1i))),
                u32(max(0i, min(i32(gid.y) + dy, i32(uni.hohe) - 1i))),
            );
        }
    }
    let n = f32((2u * r + 1u) * (2u * r + 1u));
    set_rgb(gid.x, gid.y, summe / vec3<f32>(n));
}

// ── cs_zug: gleich schwere Taps entlang der Geschwindigkeit ───────────

@compute @workgroup_size(8, 8)
fn cs_zug(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uni.breite || gid.y >= uni.hohe) {
        return;
    }
    let gblock = 3u * uni.breite * uni.hohe;
    let i = gid.y * uni.breite + gid.x;
    let vx = daten[gblock + i * 2u];
    let vy = daten[gblock + i * 2u + 1u];
    var summe = vec3<f32>(0.0, 0.0, 0.0);
    for (var t = 0u; t <= uni.rand; t = t + 1u) {
        let f = f32(t) / f32(uni.rand);
        summe = summe + abzug(0u, f32(gid.x) - vx * f, f32(gid.y) - vy * f);
    }
    let n = f32(uni.rand + 1u);
    set_rgb(gid.x, gid.y, summe / vec3<f32>(n));
}

// ── cs_korn: Aberration, Vignette, Korn ───────────────────────────────

@compute @workgroup_size(8, 8)
fn cs_korn(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uni.breite || gid.y >= uni.hohe) {
        return;
    }
    let cx = f32(uni.breite - 1u) * 0.5;
    let cy = f32(uni.hohe - 1u) * 0.5;
    let hx = max(cx, 1.0);
    let hy = max(cy, 1.0);
    let fx = f32(gid.x);
    let fy = f32(gid.y);
    let nx = fx - cx;
    let ny = fy - cy;
    let rr = (nx / hx) * (nx / hx) + (ny / hy) * (ny / hy);
    var c: vec3<f32>;
    if (uni.aberration == 0.0) {
        c = texel(0u, gid.x, gid.y);
    } else {
        let s = uni.aberration * rr * 0.25;
        let r = abzug(0u, cx + nx * (1.0 + s), cy + ny * (1.0 + s));
        let g = abzug(0u, cx + nx * 1.0, cy + ny * 1.0);
        let b = abzug(0u, cx + nx * (1.0 - s), cy + ny * (1.0 - s));
        c = vec3<f32>(r.r, g.g, b.b);
    }
    let v = 1.0 - uni.stoerung * min(rr, 1.0);
    let k = korn_wert(uni.saat, gid.x, gid.y) * uni.korn;
    set_rgb(gid.x, gid.y, c * v + vec3<f32>(k));
}

// ── cs_fxaa: der Boden der Glaettungsstufe (Konsole-Klasse) ────────────

@compute @workgroup_size(8, 8)
fn cs_fxaa(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uni.breite || gid.y >= uni.hohe) {
        return;
    }
    let xm = max(gid.x, 1u) - 1u;
    let ym = max(gid.y, 1u) - 1u;
    let xp = min(gid.x + 1u, uni.breite - 1u);
    let yp = min(gid.y + 1u, uni.hohe - 1u);
    let m = texel(0u, gid.x, gid.y);
    let l_m = luma(m);
    let l_n = luma(texel(0u, gid.x, ym));
    let l_s = luma(texel(0u, gid.x, yp));
    let l_w = luma(texel(0u, xm, gid.y));
    let l_e = luma(texel(0u, xp, gid.y));
    let span_min = min(l_m, min(min(l_n, l_s), min(l_w, l_e)));
    let span_max = max(l_m, max(max(l_n, l_s), max(l_w, l_e)));
    let spanne = span_max - span_min;
    if (spanne < max(0.0078125, span_max * 0.125)) {
        set_rgb(gid.x, gid.y, m); // bitgleicher Durchgriff
        return;
    }
    let l_nw = luma(texel(0u, xm, ym));
    let l_ne = luma(texel(0u, xp, ym));
    let l_sw = luma(texel(0u, xm, yp));
    let l_se = luma(texel(0u, xp, yp));
    let dir_x = -((l_nw + l_ne) - (l_sw + l_se));
    let dir_y = (l_nw + l_sw) - (l_ne + l_se);
    let reduce = (l_nw + l_ne + l_sw + l_se) * (0.25 * 0.125);
    let dir_reduce = max(reduce, 0.0078125);
    let rcp = 1.0 / (min(abs(dir_x), abs(dir_y)) + dir_reduce);
    let dx = clamp(dir_x * rcp, -8.0, 8.0);
    let dy = clamp(dir_y * rcp, -8.0, 8.0);
    let fx = f32(gid.x);
    let fy = f32(gid.y);
    let a = abzug(0u, fx + dx * (1.0 / 3.0 - 0.5), fy + dy * (1.0 / 3.0 - 0.5));
    let b = abzug(0u, fx + dx * (2.0 / 3.0 - 0.5), fy + dy * (2.0 / 3.0 - 0.5));
    let rgb_a = 0.5 * (a + b);
    let c = abzug(0u, fx + dx * -0.5, fy + dy * -0.5);
    let d = abzug(0u, fx + dx * 0.5, fy + dy * 0.5);
    let rgb_b = rgb_a * 0.5 + 0.25 * (c + d);
    let l_b = luma(rgb_b);
    let wahle_a = l_b < span_min || l_b > span_max;
    set_rgb(gid.x, gid.y, select(rgb_b, rgb_a, wahle_a));
}
