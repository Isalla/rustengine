// Belag-Kaestchen — Zug-fuer-Zug-Spiegel des CPU-Kerns
// `re_render::belag` (M18 Kiste 7). Zwei Compute-Eintraege ueber
// einem gemeinsamen Eingabelager (`daten`: Albedo 3n | Tiefe n) und
// einem Ausgabenlager (`aus`, 3n) — derselbe Block-Grundriss wie bei
// Film und VSM (downlevel: maximal zwei Storage-Puffer je Stufe).
// Die Zug-Ordnung (Blende, Muster, Frische; Mischung) ist Teil des
// Vertrags; der Kern geht jede Summe genau so.
//
// Feldfolge und Nummern müssen zu `src/belag.rs` passen.

struct BelagUni {
    breite: u32,
    hohe: u32,
    rand: u32,     // Halbkante der Wurf-Box in Texel
    teilung: u32,  // Muster-Teilung (1 desktoplich, 2 browser-halb)
    mitx: u32,
    mity: u32,
    art: u32,      // 0 Blut, 1 Russ, 2 Spray
    saat: u32,
    tiefe: f32,    // Box-Mitte in Wand-Tiefeneinheiten
    staeke: f32,
    frisch: f32,   // 1 - alter/lebensdauer, geklemmt (Kern-Vorleistung)
    pad1: f32,
};

const TIEFEN_HALBKANTE: f32 = 0.25;

@group(0) @binding(0) var<uniform> uni: BelagUni;
@group(0) @binding(1) var<storage, read> daten: array<f32>;
@group(0) @binding(2) var<storage, read_write> aus: array<f32>;

/// lowbias32 — Wort fuer Wort der Kern-Hash.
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

/// Das Muster — dieselbe Reihenfolge wie `muster` im Kern.
fn muster(art: u32, qx: u32, qy: u32, saat: u32, dd: f32) -> f32 {
    let n = unif(hash32(saat ^ (qx * 2246822519u + qy * 3266489917u)));
    if (art == 0u) {
        let blob = 0.85 * (0.55 + 0.45 * n);
        if (dd <= blob) {
            return 1.0;
        } else if (n >= 0.96) {
            return 0.5;
        } else {
            return 0.0;
        }
    } else if (art == 1u) {
        let z = min(abs(dd - 0.78) * 4.0, 1.0);
        return (1.0 - z) * (0.6 + 0.4 * n);
    } else {
        if (dd >= 0.9) {
            if (n < 0.15) {
                return 0.4;
            } else {
                return 0.0;
            }
        } else if ((qx / 2u + qy / 2u) % 3u == 0u) {
            return 1.0;
        } else {
            return 0.0;
        }
    }
}

/// Die Deckung eines Texels — Zug fuer Zug `deckung_karte`.
fn deckung(px: u32, py: u32) -> f32 {
    if (uni.frisch == 0.0) {
        return 0.0;
    }
    let dxm = abs(i32(px) - i32(uni.mitx));
    let dym = abs(i32(py) - i32(uni.mity));
    if (dxm > i32(uni.rand) || dym > i32(uni.rand)) {
        return 0.0; // ausserhalb der Box: bitgleich null
    }
    let r = f32(uni.rand);
    let i = py * uni.breite + px;
    let dx = (f32(px) - f32(uni.mitx)) / r;
    let dy = (f32(py) - f32(uni.mity)) / r;
    let dz = abs(daten[3u * uni.breite * uni.hohe + i] - uni.tiefe) / TIEFEN_HALBKANTE;
    let kant = max(max(abs(dx), abs(dy)), dz);
    if (kant >= 1.0) {
        return 0.0;
    }
    let fade = 1.0 - kant;
    let dd = sqrt(dx * dx + dy * dy);
    let deck = muster(uni.art, px / uni.teilung, py / uni.teilung, uni.saat, dd);
    return fade * deck * uni.frisch;
}

fn farbe(art: u32) -> vec3<f32> {
    if (art == 0u) {
        return vec3<f32>(0.32, 0.03, 0.05);
    } else if (art == 1u) {
        return vec3<f32>(0.08, 0.07, 0.06);
    } else {
        return vec3<f32>(0.85, 0.62, 0.10);
    }
}

@compute @workgroup_size(8, 8)
fn cs_deckung(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uni.breite || gid.y >= uni.hohe) {
        return;
    }
    let w = deckung(gid.x, gid.y);
    let i = (gid.y * uni.breite + gid.x) * 3u;
    aus[i] = w;
    aus[i + 1u] = w;
    aus[i + 2u] = w;
}

@compute @workgroup_size(8, 8)
fn cs_abzug(@builtin(global_invocation_id) gid: vec3<u32>) {
    if (gid.x >= uni.breite || gid.y >= uni.hohe) {
        return;
    }
    let i = (gid.y * uni.breite + gid.x) * 3u;
    let w = deckung(gid.x, gid.y) * uni.staeke;
    if (w == 0.0) {
        // bitgleicher Durchgriff — wie im Kern
        aus[i] = daten[i];
        aus[i + 1u] = daten[i + 1u];
        aus[i + 2u] = daten[i + 2u];
        return;
    }
    let f = farbe(uni.art);
    aus[i] = daten[i] * (1.0 - w) + f.r * w;
    aus[i + 1u] = daten[i + 1u] * (1.0 - w) + f.g * w;
    aus[i + 2u] = daten[i + 2u] * (1.0 - w) + f.b * w;
}
