// Screen-Space-Glanz (M18 Kiste 3): Zug-fuer-Zug-Spiegel des
// CPU-Kerns `re_render::glanz` — Marsch (`cs_glantz`) und weiche
// Umgebungsverdeckung (`cs_daempfen`).
//
// Feste Auswertungs-Reihenfolge wie im Kern: Klammerung folgt den
// Rust-Ausdruecken Wort fuer Wort; die PCG-Kette ist bitexakt, die
// Teilung durch 4294967296.0 (eine Zweierpotenz) exakt, `round`
// rundet beidseits von der Null weg. Kein Mischen, kein Filtern —
// naechster Texel. Compute-only, Puffer ein/aus, downlevel-freundlich
// wie `godrays.wgsl`.
//
// Bindungen (Layout-Spiegel-Pflicht in `src/glanz.rs`):
//   b0 uniform  GlanzUni      b1 storage<read>        ein    (7n f32)
//   b2 storage<read_write>    aus    (3n f32)
//   b3 uniform  DmpUni        b4 storage<read>        tiefen (n f32)
//   b5 storage<read_write>    ao     (n f32)
//
// Regionen in `ein`: 0=tiefe, n=normalen-x, 2n=y, 3n=z, 4n=rot,
// 5n=gruen, 6n=blau. Regionen in `aus`: 0=rot, n=gruen, 2n=blau.

struct GlanzUni {
    breit: u32,
    hohe: u32,
    schritte: u32,
    modus: u32,
    samen: u32,
    _pad: u32,
    nah: f32,
    fern: f32,
    tangens: f32,
    format: f32,
    weite: f32,
    spreizung: f32,
    dicke: f32,
}

struct DmpUni {
    breit: u32,
    hohe: u32,
    stiche: u32,
    samen: u32,
    nah: f32,
    fern: f32,
    tangens: f32,
    format: f32,
    radius: f32,
    staerke: f32,
}

@group(0) @binding(0) var<uniform> u: GlanzUni;
@group(0) @binding(1) var<storage, read> ein: array<f32>;
@group(0) @binding(2) var<storage, read_write> aus: array<f32>;
@group(0) @binding(3) var<uniform> d: DmpUni;
@group(0) @binding(4) var<storage, read> tiefen: array<f32>;
@group(0) @binding(5) var<storage, read_write> ao: array<f32>;

fn klett(h: u32) -> u32 {
    return h * 747796405u + 2891336453u;
}

fn brutto(h: u32) -> f32 {
    return f32(h) / 4294967296.0;
}

// Zug fuer Zug `sichttiefe` — identische Klammerung.
fn sichttiefe(x: f32, nah: f32, fern: f32) -> f32 {
    let a = nah * fern;
    let b = fern - x * (fern - nah);
    return a / b;
}

// Region in `ein` lesen.
fn lese(n: u32, region: u32, k: u32) -> f32 {
    return ein[region * n + k];
}

// Rueckgabe der Projektion: Texelindex, -1 außerhalb oder vor dem
// Nahe-Schnitt — Zug fuer Zug `projiziere`.
fn projiziere(bw: f32, bh: f32, p: vec3<f32>, ta: f32) -> i32 {
    let fd = -p.z;
    if (fd <= u.nah) {
        return -1;
    }
    let bx = p.x / (fd * ta);
    let by = p.y / (fd * u.tangens);
    let fx = (bx * 0.5 + 0.5) * bw - 0.5;
    let fy = (1.0 - (by * 0.5 + 0.5)) * bh - 0.5;
    let ix = round(fx);
    let iy = round(fy);
    if (ix < 0.0 || iy < 0.0 || ix >= bw || iy >= bh) {
        return -1;
    }
    return i32(u32(iy) * u.breit + u32(ix));
}

// Der Marsch — Zug fuer Zug `marsch` im Kern, inklusive der binären
// Nachlesung (vier Tritte, dieselbe Folge) und der drei Blenden.
fn marsch(n: u32, ta: f32, p0: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    if (r.z >= -1e-5) {
        return vec3<f32>(0.0, 0.0, 0.0);
    }
    let bw = f32(u.breit);
    let bh = f32(u.hohe);
    var vorher = 0.0;
    for (var i: u32 = 1u; i <= u.schritte; i = i + 1u) {
        let dist = u.weite * (f32(i) / f32(u.schritte));
        let q = p0 + r * dist;
        let k = projiziere(bw, bh, q, ta);
        if (k >= 0) {
            let ki = u32(k);
            let td = lese(n, 0u, ki);
            if (td < 1.0) {
                let sl = sichttiefe(td, u.nah, u.fern);
                if (-q.z - sl > u.dicke) {
                    var lo = vorher;
                    var hi = dist;
                    for (var j: u32 = 0u; j < 4u; j = j + 1u) {
                        let mi = (lo + hi) * 0.5;
                        let mq = p0 + r * mi;
                        let k2 = projiziere(bw, bh, mq, ta);
                        if (k2 < 0) {
                            hi = mi;
                        } else {
                            let td2 = lese(n, 0u, u32(k2));
                            if (td2 >= 1.0) {
                                lo = mi;
                            } else {
                                let sl2 = sichttiefe(td2, u.nah, u.fern);
                                if (-mq.z - sl2 > u.dicke) {
                                    hi = mi;
                                } else {
                                    lo = mi;
                                }
                            }
                        }
                    }
                    let dt = (lo + hi) * 0.5;
                    let qp = p0 + r * dt;
                    var kt = u32(projiziere(bw, bh, qp, ta));
                    if (kt == 4294967295u) {
                        kt = ki;
                    }
                    let nrm = vec3<f32>(
                        lese(n, 1u, kt),
                        lese(n, 2u, kt),
                        lese(n, 3u, kt),
                    );
                    let wand = clamp(-(dot(nrm, r)), 0.0, 1.0);
                    let fx = (f32(kt % u.breit) + 0.5) / bw;
                    let fy = (f32(kt / u.breit) + 0.5) / bh;
                    let rand = min(min(fx, 1.0 - fx), min(fy, 1.0 - fy));
                    let kante = clamp(rand * 8.0, 0.0, 1.0);
                    let blende = clamp(1.0 - dt / u.weite, 0.0, 1.0);
                    let gw = (wand * kante) * blende;
                    let f = vec3<f32>(
                        lese(n, 4u, kt),
                        lese(n, 5u, kt),
                        lese(n, 6u, kt),
                    );
                    return f * gw;
                }
            }
        }
        vorher = dist;
    }
    return vec3<f32>(0.0, 0.0, 0.0);
}

@compute @workgroup_size(8, 8)
fn cs_glantz(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= u.breit || y >= u.hohe) {
        return;
    }
    let n = u.breit * u.hohe;
    let k = y * u.breit + x;
    if (lese(n, 0u, k) >= 1.0) {
        aus[k] = 0.0;
        aus[n + k] = 0.0;
        aus[2u * n + k] = 0.0;
        return;
    }
    let bw = f32(u.breit);
    let bh = f32(u.hohe);
    let ta = u.tangens * u.format;
    // oberflaeche — Zug fuer Zug.
    let nx = ((f32(x) + 0.5) * (2.0 / bw)) - 1.0;
    let ny = 1.0 - ((f32(y) + 0.5) * (2.0 / bh));
    let sdt = sichttiefe(lese(n, 0u, k), u.nah, u.fern);
    let p = vec3<f32>(nx * sdt * ta, ny * sdt * u.tangens, -sdt);
    let pl = max(sqrt(p.x * p.x + p.y * p.y + p.z * p.z), 1e-7);
    let v = p / pl;
    let nn = vec3<f32>(
        lese(n, 1u, k),
        lese(n, 2u, k),
        lese(n, 3u, k),
    );
    let dotv = v.x * nn.x + v.y * nn.y + v.z * nn.z;
    var r = vec3<f32>(
        v.x - (2.0 * dotv) * nn.x,
        v.y - (2.0 * dotv) * nn.y,
        v.z - (2.0 * dotv) * nn.z,
    );
    let rl = max(sqrt(r.x * r.x + r.y * r.y + r.z * r.z), 1e-7);
    r = r / rl;
    if (u.modus == 1u) {
        // Streuung: PCG-Versatz — dieselbe Kette wie im Kern.
        let h0 = klett(k ^ u.samen);
        let h1 = klett(h0);
        let h2 = klett(h1);
        let h3 = klett(h2);
        let jx = brutto(h1) * 2.0 - 1.0;
        let jy = brutto(h2) * 2.0 - 1.0;
        let jz = brutto(h3) * 2.0 - 1.0;
        var m = vec3<f32>(
            r.x + (u.spreizung * jx) * (-nn.x),
            r.y + (u.spreizung * jy) * (-nn.y),
            r.z + (u.spreizung * jz) * (-nn.z),
        );
        let ml = max(sqrt(m.x * m.x + m.y * m.y + m.z * m.z), 1e-7);
        m = m / ml;
        let s = marsch(n, ta, p, m);
        aus[k] = s.x * 0.5;
        aus[n + k] = s.y * 0.5;
        aus[2u * n + k] = s.z * 0.5;
    } else {
        let s = marsch(n, ta, p, r);
        aus[k] = s.x;
        aus[n + k] = s.y;
        aus[2u * n + k] = s.z;
    }
}

@compute @workgroup_size(8, 8)
fn cs_daempfen(@builtin(global_invocation_id) gid: vec3<u32>) {
    let x = gid.x;
    let y = gid.y;
    if (x >= d.breit || y >= d.hohe) {
        return;
    }
    let n = d.breit * d.hohe;
    let k = y * d.breit + x;
    let td = tiefen[k];
    if (td >= 1.0) {
        ao[k] = 1.0;
        return;
    }
    let d0 = sichttiefe(td, d.nah, d.fern);
    let halbe = f32(d.hohe) * 0.5;
    let r_px = d.radius * halbe / (d0 * d.tangens);
    let sx = r_px;
    let sy = r_px / d.format;
    let rand_naeh = 0.02 * d.radius;
    var h = klett(k ^ d.samen);
    var deckung = 0.0;
    for (var i: u32 = 0u; i < d.stiche; i = i + 1u) {
        h = klett(h);
        let uu = brutto(h) * 2.0 - 1.0;
        h = klett(h);
        let vv = brutto(h) * 2.0 - 1.0;
        let mx = round(f32(x) + uu * sx);
        let my = round(f32(y) + vv * sy);
        if (mx < 0.0 || my < 0.0 || mx >= f32(d.breit) || my >= f32(d.hohe)) {
            continue;
        }
        let ks = u32(my) * d.breit + u32(mx);
        let ts = tiefen[ks];
        if (ts >= 1.0) {
            continue;
        }
        let hoeh = d0 - sichttiefe(ts, d.nah, d.fern);
        if (hoeh > rand_naeh) {
            deckung = deckung + max(0.0, 1.0 - hoeh / d.radius);
        }
    }
    let mittel = deckung / f32(d.stiche);
    ao[k] = clamp(1.0 - d.staerke * mittel, 0.0, 1.0);
}
