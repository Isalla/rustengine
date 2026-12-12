// M14 Kasten 4b — scrollendes Abtasten der See-Kachel: Spiegel von
// `re_render::ocean::abtasten`, Schritt für Schritt. Dieselbe mix-Form
// (x*(1-a)+y*a), dieselbe i32-Wicklung, dieselbe floor-Reihenfolge.
// Auf dem Gitter (Faktor 0) liefert die mix-Form den Upload-Wert
// bit-treu zurück — die Gitter-Parität des Tores tests/meer.rs hält
// deshalb OHNE Toleranz; abseits des Gitters kostet die mögliche
// FMA-Kontraktion Rechenpfad-Ulps, wie es die Clipmap-Tore kennen.

struct Uni {
    kanten: i32,
    anzahl: u32,
    laenge: f32,
    sx: f32,
    sz: f32,
};

@group(0) @binding(0) var<uniform> uni: Uni;
@group(0) @binding(1) var<storage, read> feld: array<f32>;
@group(0) @binding(2) var<storage, read> orte: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read_write> hoehen: array<f32>;

fn mischen(x: f32, y: f32, a: f32) -> f32 {
    return x * (1.0 - a) + y * a;
}

@compute @workgroup_size(64)
fn cs_abtasten(@builtin(global_invocation_id) gid: vec3<u32>) {
    let i = gid.x;
    if (i >= uni.anzahl) {
        return;
    }
    let n = uni.kanten;
    let skalen = f32(n) / uni.laenge;
    let p = orte[i];
    let u = (p.x - uni.sx) * skalen;
    let w = (p.y - uni.sz) * skalen;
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
    hoehen[i] = mischen(mischen(h00, h10, fx), mischen(h01, h11, fx), fz);
}
