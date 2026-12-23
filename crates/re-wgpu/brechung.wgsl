// M25 Kiste 1 — Brechungs-Abtaster: Spiegel von `re_render::brechung`,
// Schritt für Schritt. Dieselbe Normalisierung (sqrt des Skalar-
// produkts), dieselbe Parallaxen-Regel tiefe*(1-N_LOT)*h/cos,
// dasselbe Schlick-Polynom in derselben Klammernung, dieselbe
// rationale Beer-Form 1/(1+k*st). Der CPU-Kern wacht vor dem Upload,
// das Geraet vertraut den Sonden — die Paritaet des Tores
// tests/brechung.rs gilt fuer gueltige Eingaben.

struct Uni {
    anzahl: u32,
    rot: f32,
    gruen: f32,
    blau: f32,
    truebung: f32,
};

@group(0) @binding(0) var<uniform> uni: Uni;
@group(0) @binding(1) var<storage, read> orte: array<f32>;
@group(0) @binding(2) var<storage, read_write> ergebnis: array<f32>;

const N_LOT: f32 = 0.75;
const F0_WASSER: f32 = 0.02;
const COS_MIN: f32 = 0.02;

@compute @workgroup_size(64)
fn cs_brechung(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= uni.anzahl) {
        return;
    }
    let b = i * 5u;
    let n = normalize(vec3<f32>(orte[b], orte[b + 1u], orte[b + 2u]));
    let tiefe = orte[b + 3u];
    let cos = max(orte[b + 4u], COS_MIN);
    let o = i * 6u;
    // Parallaxe: die Waagerecht-Anteile der EINHEITS-Normalen —
    // derselbe Bruch wie im Kern (tiefe*(1-N_LOT)*n.xz/cos), bei
    // ebener Flaeche exakt Null.
    ergebnis[o] = tiefe * (1.0 - N_LOT) * n.x / cos;
    ergebnis[o + 1u] = tiefe * (1.0 - N_LOT) * n.z / cos;
    // Fresnel: Schlick-Polynom, dieselbe Klammernung wie im Kern.
    let u = 1.0 - cos;
    let u2 = u * u;
    let u4 = u2 * u2;
    ergebnis[o + 2u] = min(F0_WASSER + (1.0 - F0_WASSER) * (u4 * u), 1.0);
    // Tiefen-Fade: rationale Beer-Form je Kanal.
    let strecke = tiefe / cos;
    let tr = min(max(uni.truebung, 0.001), 1.0);
    let st = strecke * 3.0 / tr;
    ergebnis[o + 3u] = 1.0 / (1.0 + uni.rot * st);
    ergebnis[o + 4u] = 1.0 / (1.0 + uni.gruen * st);
    ergebnis[o + 5u] = 1.0 / (1.0 + uni.blau * st);
}
