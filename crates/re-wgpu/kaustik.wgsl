// M25 Kiste 2 — Kaustiken auf dem Grund: Spiegel von
// `re_render::kaustik::kaustik_boden`, Zug fuer Zug. Der Abtaster ist
// die bitfeste Bilinear-Mischung aus `meer.wgsl` (dieselbe mix-Form,
// dieselbe i32-Wicklung), die Laplace-Kurve und der Fokus laufen in
// derselben Klammernung, der Beer-Fade ist die rationale Form aus
// `brechung.wgsl`. Das Parity-Tor tests/kaustik.rs: ruhige Blätter
// treffen BITGENAU, krause sitzen innerhalb der FMA-Ulps.

struct Uni {
    anzahl: u32,
    kanten: i32,
    laenge: f32,
    sx: f32,
    sz: f32,
    rot: f32,
    gruen: f32,
    blau: f32,
    truebung: f32,
};

@group(0) @binding(0) var<uniform> uni: Uni;
@group(0) @binding(1) var<storage, read> feld: array<f32>;
@group(0) @binding(2) var<storage, read> orte: array<vec3<f32>>;
@group(0) @binding(3) var<storage, read_write> ergebnis: array<f32>;

const KAUSTIK_K : f32 = 0.25;
const KAPPE : f32 = 6.0;

fn mischen(x : f32, y : f32, a : f32) -> f32 {
    return x * (1.0 - a) + y * a;
}

fn abtast(px : f32, pz : f32) -> f32 {
    let n = uni.kanten;
    let skalen = f32(n) / uni.laenge;
    let u = (px - uni.sx) * skalen;
    let w = (pz - uni.sz) * skalen;
    let i0 = floor(u);
    let j0 = floor(w);
    let fx = u - i0;
    let fz = w - j0;
    let ix0 = (i32(i0) % n + n) % n;
    let iz0 = (i32(j0) % n + n) % n;
    let ix1 = (ix0 + 1) % n;
    let iz1 = (iz0 + 1) % n;
    let h00 = feld[iz0 * n + ix0];
    let h10 = feld[iz0 * n + ix1];
    let h01 = feld[iz1 * n + ix0];
    let h11 = feld[iz1 * n + ix1];
    return mischen(mischen(h00, h10, fx), mischen(h01, h11, fx), fz);
}

@compute @workgroup_size(64)
fn cs_kaustik(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= uni.anzahl) {
        return;
    }
    let masche = uni.laenge / f32(uni.kanten);
    let p = orte[i];
    let tiefe = p.z;
    let hc = abtast(p.x, p.y);
    let hl = abtast(p.x - masche, p.y);
    let hr = abtast(p.x + masche, p.y);
    let hu = abtast(p.x, p.y - masche);
    let hd = abtast(p.x, p.y + masche);
    let lapl = (hl + hr + hu + hd - 4.0 * hc) / (masche * masche);
    let fokus = 1.0 - KAUSTIK_K * tiefe * lapl;
    let helligkeit = clamp(fokus, 0.0, KAPPE);
    // Rationale Beer-Form — Zug fuer Zug `brechungsdurchlaessigkeit`.
    let d = max(tiefe, 0.0);
    let tr = clamp(uni.truebung, 1e-3, 1.0);
    let st = d * 3.0 / tr;
    let o = i * 4u;
    ergebnis[o] = helligkeit;
    ergebnis[o + 1u] = helligkeit * (1.0 / (1.0 + uni.rot * st));
    ergebnis[o + 2u] = helligkeit * (1.0 / (1.0 + uni.gruen * st));
    ergebnis[o + 3u] = helligkeit * (1.0 / (1.0 + uni.blau * st));
}
