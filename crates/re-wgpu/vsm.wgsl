// Virtuelle Schattenkarte — Zug-fuer-Zug-Spiegel des CPU-Kerns
// `re_render::vsm` (M18 Kiste 5). Ein Dispatch ueber Anfragen: je
// Anfrage eine Licht-UV (0..1 gesamt) plus Empfaenger-Tiefe. Die Spur
// (Platz, Kachel-Texel) beweist die Adressierung, die Sicht den
// kachelbegrenzten 3x3-PCF. Zustandslos: der Einzug (LRU) bleibt im
// Kern — hier wird nur gelesen, was der Kern gestellt hat.
//
// Ein einziges Eingabelager (downlevel: nur vier Storage-Puffer je
// Stufe): [ Anfragen (3 je Fall) | Platz-Tabelle (1 je Seite, -1 =
// unverletzt) | Pool-Depths ]. Spur ausgangsseitig in f32 — Ganzzahlen
// bis 2^24 sind dort wortgetreu.
//
// Feldfolge und Nummern muessen zu `src/vsm.rs` passen.

struct VsmUni {
    seite: u32,
    rand: u32,
    kanten: u32,
    anzahl: u32,
};

@group(0) @binding(0) var<uniform> uni: VsmUni;
@group(0) @binding(1) var<storage, read> daten: array<f32>;
// Ausgabe: Sichtbarkeit je Anfrage.
@group(0) @binding(2) var<storage, read_write> sicht: array<f32>;
// Spur: 3 Worte je Anfrage — Platz, Kachel-Texel x, y (Platz -1 = nicht gestellt).
@group(0) @binding(3) var<storage, read_write> spur: array<f32>;

fn basis_platz() -> u32 {
    return 3u * uni.anzahl;
}

fn basis_pool() -> u32 {
    return basis_platz() + uni.kanten * uni.kanten;
}

/// Ein Depth-Compare-Tap: 1.0, wenn die Referenz nicht hinter dem
/// Pool-Texel liegt. Dieselbe Schwelle wie der Kern (`referenz <= d`).
fn tap(px: u32, cx: u32, cy: u32, referenz: f32) -> f32 {
    let kk = uni.seite + 2u * uni.rand;
    let d = daten[basis_pool() + px * kk * kk + cy * kk + cx];
    return select(0.0, 1.0, referenz <= d);
}

/// Bilinearer Kachel-Vergleich: vier Taps, erst in x, dann in y —
/// Wort fuer Wort die Spur von `vergleich_kachel`.
fn kachel_vergleich(px: u32, x0: f32, y0: f32, fx: f32, fy: f32, referenz: f32) -> f32 {
    let kante = f32(uni.seite + 2u * uni.rand - 1u);
    let cx0 = u32(clamp(x0, 0.0, kante));
    let cy0 = u32(clamp(y0, 0.0, kante));
    let cx1 = u32(clamp(x0 + 1.0, 0.0, kante));
    let cy1 = u32(clamp(y0 + 1.0, 0.0, kante));
    let a = tap(px, cx0, cy0, referenz) * (1.0 - fx) + tap(px, cx1, cy0, referenz) * fx;
    let b = tap(px, cx0, cy1, referenz) * (1.0 - fx) + tap(px, cx1, cy1, referenz) * fx;
    return a * (1.0 - fy) + b * fy;
}

fn spur_verletzt(z: u32) {
    spur[z] = -1.0;
    spur[z + 1u] = 0.0;
    spur[z + 2u] = 0.0;
}

@compute @workgroup_size(64)
fn cs_vsm(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= uni.anzahl) {
        return;
    }
    let uv = vec2<f32>(daten[i * 3u], daten[i * 3u + 1u]);
    let referenz = daten[i * 3u + 2u];
    let z = i * 3u;
    if (uv.x < 0.0 || uv.x >= 1.0 || uv.y < 0.0 || uv.y >= 1.0) {
        sicht[i] = 1.0;
        spur_verletzt(z);
        return;
    }
    let kf = f32(uni.kanten);
    let sx = min(u32(uv.x * kf), uni.kanten - 1u);
    let sy = min(u32(uv.y * kf), uni.kanten - 1u);
    let seite = sy * uni.kanten + sx;
    let pf = daten[basis_platz() + seite];
    if (pf < 0.0) {
        sicht[i] = 1.0;
        spur_verletzt(z);
        return;
    }
    let px = u32(pf);
    // Adressierung: Welt-Texel minus Seitenursprung plus Bleed-Rand.
    let sf = f32(uni.seite);
    let x = uv.x * kf * sf;
    let y = uv.y * kf * sf;
    let tx = min(u32(x - f32(sx) * sf), uni.seite - 1u) + uni.rand;
    let ty = min(u32(y - f32(sy) * sf), uni.seite - 1u) + uni.rand;
    spur[z] = f32(px);
    spur[z + 1u] = f32(tx);
    spur[z + 2u] = f32(ty);
    // uv_in_seite: der gebrochene Teil der Rasterkoordinate.
    let gx = uv.x * kf;
    let gy = uv.y * kf;
    let fx = gx - floor(gx);
    let fy = gy - floor(gy);
    // Seiten-PCF 3x3 — neun Kachel-Vergleiche im Texelschritt,
    // dy aussen, dx innen, dieselbe Summenreihenfolge wie der Kern.
    let t = 1.0 / sf;
    var summe = 0.0;
    for (var dy = -1i; dy <= 1i; dy = dy + 1i) {
        for (var dx = -1i; dx <= 1i; dx = dx + 1i) {
            let ux = fx + f32(dx) * t;
            let uy = fy + f32(dy) * t;
            let vx = ux * sf + f32(uni.rand) - 0.5;
            let vy = uy * sf + f32(uni.rand) - 0.5;
            let x0 = floor(vx);
            let y0 = floor(vy);
            summe = summe + kachel_vergleich(px, x0, y0, vx - x0, vy - y0, referenz);
        }
    }
    sicht[i] = clamp(summe / 9.0, 0.0, 1.0);
}
