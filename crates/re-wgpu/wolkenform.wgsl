// Wolkenkasten (erster Schlag) — Wolkenverformung: Spiegel von
// `re_render::wolkenform`, Schritt fuer Schritt. Dieselbe Wirbel-
// Scherung (tangentiale Verschiebung plus radiales Einlaufen, ohne
// Sinus), dieselbe Drift, dieselbe Dehnung im Windrahmen, dasselbe
// Rissfeld und dieselben Blenden — in derselben Klammernung. Die
// Wolkenfelder sind Zug-fuer-Zug-Kopien aus `deferred.wgsl`
// (`cloud_hash`, `cloud_noise`, `cloud_fbm`, `cloud_ss`). Das Parity-
// Tor tests/wolkenform.rs gilt fuer gueltige Eingaben: ruhige Sonden
// treffen BITGENAU, gestrmte sitzen innerhalb der FMA-Ulps.

struct Uni {
    anzahl: u32,
    samen: u32,
    flag: u32,
    pad0: u32,
    wx: f32,
    wz: f32,
    zeit: f32,
    zieh: f32,
    streckung: f32,
    risse: f32,
    scale: f32,
    coverage: f32,
    dichte: f32,
    base: f32,
    top: f32,
    band: f32,
    staerke: f32,
    radius: f32,
    auge_l: f32,
    trichter_l: f32,
    kernx: f32,
    kernz: f32,
    pad1: f32,
    pad2: f32,
};

@group(0) @binding(0) var<uniform> uni: Uni;
@group(0) @binding(1) var<storage, read> orte: array<f32>;
@group(0) @binding(2) var<storage, read_write> ergebnis: array<f32>;

const WIND_MIN : f32 = 0.05;
const WIND_REFERENZ : f32 = 20.0;
const EINLAUF : f32 = 0.25;
const STAERKE_MAX : f32 = 3.2;
const DRALL_TORNADO : f32 = 2.4;
const AUGEN_BRUCH : f32 = 0.3;
const TRICHTER_BRUCH : f32 = 0.12;
const RISS_SAMEN : u32 = 913u;
const RISS_STRECK : f32 = 8.0;
const RISS_QUER : f32 = 0.25;

fn cloud_hash(ix : i32, iz : i32, seed : u32) -> u32 {
    var n = ((bitcast<u32>(ix) * 0x27d4eb2du) ^ (bitcast<u32>(iz) * 0x165667b1u)) ^ seed;
    n = n ^ (n >> 15u);
    n = n * 0x2c1b3c6du;
    n = n ^ (n >> 12u);
    n = n * 0x297a2d39u;
    n = n ^ (n >> 15u);
    return n;
}

fn cloud_hash01(a : f32, b : f32, seed : u32) -> f32 {
    return f32(cloud_hash(i32(a), i32(b), seed) >> 8u) * (1.0 / 16777216.0);
}

fn cloud_noise(x : f32, z : f32, seed : u32) -> f32 {
    let bx = floor(x);
    let bz = floor(z);
    let fx = x - bx;
    let fz = z - bz;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let a00 = cloud_hash01(bx, bz, seed);
    let a10 = cloud_hash01(bx + 1.0, bz, seed);
    let a01 = cloud_hash01(bx, bz + 1.0, seed);
    let a11 = cloud_hash01(bx + 1.0, bz + 1.0, seed);
    let s0 = a00 + (a10 - a00) * ux;
    let s1 = a01 + (a11 - a01) * ux;
    return s0 + (s1 - s0) * uz;
}

fn cloud_fbm(x : f32, z : f32, seed : u32) -> f32 {
    var amp = 0.5;
    var freq = 1.0;
    var sum = 0.0;
    var norm = 0.0;
    for (var k = 0u; k < 3u; k = k + 1u) {
        sum = sum + (amp * cloud_noise(x * freq, z * freq, seed + k));
        norm = norm + amp;
        amp = amp * 0.5;
        freq = freq * 2.0;
    }
    return sum / norm;
}

fn cloud_ss(e0 : f32, e1 : f32, x : f32) -> f32 {
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

@compute @workgroup_size(64)
fn cs_wolkenform(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= uni.anzahl) {
        return;
    }
    let b = i * 3u;
    let px = orte[b];
    let py = orte[b + 1u];
    let pz = orte[b + 2u];
    let sk = uni.scale;
    let blende = max(uni.coverage, 0.02);
    var qx = px;
    var qz = pz;
    var drall = 0.0;
    var auge = 0.0;
    var trichter = 0.0;
    // 1. Der Wirbel — dasselbe Spiel wie im Kern.
    if (uni.flag != 0u) {
        let dx = px - uni.kernx;
        let dz = pz - uni.kernz;
        let r2 = dx * dx + dz * dz;
        if (r2 > 0.0) {
            let r = sqrt(r2);
            let f = max(1.0 - r / uni.radius, 0.0);
            drall = uni.staerke * f * f;
            let h = drall * r;
            let ein = EINLAUF * r * f * (abs(uni.staerke) / STAERKE_MAX);
            let hr = h / r;
            let er = ein / r;
            qx = px - dz * hr - dx * er;
            qz = pz + dx * hr - dz * er;
        }
        let a = max(1.0 - sqrt(r2) / (uni.radius * AUGEN_BRUCH), 0.0);
        auge = uni.auge_l * a * a;
        let gate = clamp((abs(uni.staerke) - DRALL_TORNADO) / (STAERKE_MAX - DRALL_TORNADO), 0.0, 1.0);
        let t = max(1.0 - sqrt(r2) / (uni.radius * TRICHTER_BRUCH), 0.0);
        trichter = uni.trichter_l * gate * t * t;
    }
    // 2. Der Wind: Drift, Dehnung, Rissblende.
    var loch = 0.0;
    let wl = sqrt(uni.wx * uni.wx + uni.wz * uni.wz);
    if (wl > WIND_MIN) {
        let druck = uni.zeit * uni.zieh;
        qx = qx - uni.wx * druck;
        qz = qz - uni.wz * druck;
        let stark = min(wl / WIND_REFERENZ, 1.0);
        let strain = uni.streckung * stark;
        if (strain > 0.0 || uni.risse > 0.0) {
            let ex = uni.wx / wl;
            let ez = uni.wz / wl;
            let along = ex * qx + ez * qz;
            let quer = 0.0 - ez * qx + ex * qz;
            if (strain > 0.0) {
                let qn = quer / (1.0 + strain);
                qx = ex * along - ez * qn;
                qz = ez * along + ex * qn;
                loch = uni.risse * (0.4 + 0.6 * stark) * clamp((0.5 - cloud_noise(along / (sk * RISS_STRECK), qn / (sk * RISS_QUER), uni.samen + RISS_SAMEN)) * 2.0, 0.0, 1.0);
            } else {
                loch = uni.risse * (0.4 + 0.6 * stark) * clamp((0.5 - cloud_noise(along / (sk * RISS_STRECK), quer / (sk * RISS_QUER), uni.samen + RISS_SAMEN)) * 2.0, 0.0, 1.0);
            }
        }
    }
    // 3. Decke lesen, Blenden legen, Schicht maschern.
    let fbm_roh = cloud_fbm(px / sk, pz / sk, uni.samen);
    let bedeckung_roh = clamp((fbm_roh - (1.0 - uni.coverage)) / blende, 0.0, 1.0);
    let fbm = cloud_fbm(qx / sk, qz / sk, uni.samen);
    let decke = clamp((fbm - (1.0 - uni.coverage)) / blende, 0.0, 1.0);
    let bedeckung = clamp(decke * (1.0 - loch) * (1.0 - auge) + trichter, 0.0, 1.0);
    let e = max(uni.band, 1e-3);
    let lower = cloud_ss(uni.base, uni.base + e, py);
    let upper = 1.0 - cloud_ss(uni.top - e, uni.top, py);
    let shell = lower * upper;
    let dichte = uni.dichte * (shell * bedeckung);
    let o = i * 9u;
    ergebnis[o] = qx;
    ergebnis[o + 1u] = qz;
    ergebnis[o + 2u] = drall;
    ergebnis[o + 3u] = loch;
    ergebnis[o + 4u] = auge;
    ergebnis[o + 5u] = trichter;
    ergebnis[o + 6u] = bedeckung;
    ergebnis[o + 7u] = bedeckung_roh;
    ergebnis[o + 8u] = dichte;
}
