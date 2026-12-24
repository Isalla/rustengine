//! M7 Box 3 — Bake-Modus (CPU-Referenzkern).
//!
//! Gebacken wird die **einfallende Bestrahlungsstärke** (Irradianz) auf
//! ebenen Feldern: Je Texel wirft der Kern cosine-gewichtete Primär-
//! strahlen in die Halbkugel (derselbe trigonometriefreie Malley-Wurf
//! wie im Path-Tracer) und zeichnet die direkte Beleuchtung auf —
//! Emission des Ersttreffers, sonst Himmelsstrahlung. Der
//! Cosine-Schätzer ist unverzerrt: Beitrag `L` bei Dichte `cos/π`,
//! also `π · Mittel(L)`. Sekundäres Streulicht gehört in eine spätere
//! Erweiterung (dann mit dem vollen Pfad-Loop); Box 3 liefert den
//! Lightmap-Baustein ersten Grades — deterministisch und
//! spiegelbar.
//!
//! Paritäts-Doktrin wie überall: Der WGSL-Spiegel `bake.wgsl`
//! (`re_wgpu::BakeGpu`) marschiert Zug für Zug nach. Der Strom heißt
//! hier `seed_pass(seed, texel, mustera)` — dieselbe Mischung wie im
//! Tracer, nur mit Texel- und Musterstelle vertauscht; beide Seiten
//! summieren in derselben Reihenfolge (Zeile für Zeile, Muster
//! aufsteigend) und dividieren erst am Ende durch die Musterzahl.
//! Das π ist auf beiden Seiten derselbe f32-Wert (`PI` als exakte
//! Dezimalextension im Shader — kein Transzendenter-Aufruf).

use crate::pt::{cos_dir, seed_pass, PtScene, PT_OFF};
use crate::sdf::{trace, SdfRay, TraceCfg, V3};

/// π als f32 — identischer Bitwert wie das `PI`-Literal in `bake.wgsl`.
const PI_F32: f32 = core::f32::consts::PI;

/// Ein ebenes Bake-Feld: Ursprung plus zwei Kantenvektoren; `n` ist
/// die Flächenormale (steht auf `u` und `v`, muss nicht normiert sein,
/// wird aber für die Halbkugel benutzt). Die Parametrisierung läuft
/// über (0,1)² — Texelmittelpunkte bei `(i+0.5)/res`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BakePatch {
    pub origin: V3,
    pub u: V3,
    pub v: V3,
    pub n: V3,
}

/// Bestrahlungsstärke je Texel backen: `res × res` Feld, `samples`
/// cosine-gewichtete Muster je Texel, Stromwurzel `seed`. Ergebnis
/// ist interleaved RGB (3 × res²) in linearer Skala — direkt als
/// Lightmap verwendbar oder nach Tonemapping als Vorschau-PNG.
pub fn bake(sc: &PtScene, patch: &BakePatch, res: u32, samples: u32, seed: u32) -> Vec<[f32; 3]> {
    let tcfg = TraceCfg {
        eps_hit: sc.cfg.eps_hit,
        eps_step: sc.cfg.eps_step,
        tmax: sc.cfg.tmax,
        max_steps: sc.cfg.max_steps,
    };
    // Ein Divisionsskalierer für alle Texel — dieselbe Rundung wie im
    // Spiegel (`PI / f32(samples)`).
    let k = PI_F32 / samples as f32;
    let mut out = Vec::with_capacity((res * res) as usize);
    for iy in 0..res {
        for ix in 0..res {
            let i = iy * res + ix;
            let fu = (ix as f32 + 0.5) / res as f32;
            let fv = (iy as f32 + 0.5) / res as f32;
            // Aufstandsort: Flächenmitte des Texels, von der Oberfläche
            // abgerückt wie der Streuschritt im Tracer. Die Klammerung
            // folgt Zug für Zug der Vektorarithmetik des Spiegels.
            let pos = [
                ((patch.origin[0] + patch.u[0] * fu) + patch.v[0] * fv) + patch.n[0] * PT_OFF,
                ((patch.origin[1] + patch.u[1] * fu) + patch.v[1] * fv) + patch.n[1] * PT_OFF,
                ((patch.origin[2] + patch.u[2] * fu) + patch.v[2] * fv) + patch.n[2] * PT_OFF,
            ];
            let mut sum = [0.0f32; 3];
            for s in 0..samples {
                let mut st = seed_pass(seed, i, s);
                let rd = cos_dir(patch.n, &mut st);
                let v = match trace(
                    sc.sdf,
                    &SdfRay {
                        ro: pos,
                        rd,
                        tmin: 0.0,
                    },
                    &tcfg,
                ) {
                    Some(h) => sc.sdf.prims[h.prim as usize].emis,
                    None => sc.cfg.sky,
                };
                sum[0] += v[0];
                sum[1] += v[1];
                sum[2] += v[2];
            }
            out.push([sum[0] * k, sum[1] * k, sum[2] * k]);
        }
    }
    out
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pt::PtCfg;
    use crate::sdf::{SdfPrim, SdfScene};

    /// Bodenfeld in z-Höhe 0, Normale +z, Kanten x/y.
    fn boden(half: f32) -> BakePatch {
        BakePatch {
            origin: [-half, -half, 0.0],
            u: [2.0 * half, 0.0, 0.0],
            v: [0.0, 2.0 * half, 0.0],
            n: [0.0, 0.0, 1.0],
        }
    }

    #[test]
    fn backlauf_wiederholt_sich_bitgenau() {
        let sdf = SdfScene::from_prims(vec![SdfPrim::plane(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [0.0; 3],
        )]);
        let albedo = vec![[0.5; 3]];
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            ior: &[],
            cfg: PtCfg {
                sky: [0.3, 0.4, 0.5],
                ..Default::default()
            },
        };
        let a = bake(&sc, &boden(2.0), 8, 32, 7);
        let b = bake(&sc, &boden(2.0), 8, 32, 7);
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b.iter()) {
            for k in 0..3 {
                assert_eq!(x[k].to_bits(), y[k].to_bits());
            }
        }
    }

    #[test]
    fn leerer_himmel_ergibt_pi_mal_sky() {
        // Ohne Primitives trifft kein Strahl — jeder Musterwert ist
        // exakt der Himmel, der Schätzer muss auf π·sky stehen
        // (Rundung der Summe/division allein bestimmt die Lücke).
        let sdf = SdfScene::from_prims(vec![]);
        let albedo = vec![];
        let sky = [0.5, 0.3, 0.2];
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            ior: &[],
            cfg: PtCfg {
                sky,
                ..Default::default()
            },
        };
        let out = bake(&sc, &boden(2.0), 4, 512, 11);
        for px in &out {
            for k in 0..3 {
                let s = core::f32::consts::PI * sky[k];
                assert!(
                    (px[k] - s).abs() <= 1e-4 * s + 1e-5,
                    "Schätzer verzieht den Himmel: {} statt {s}",
                    px[k]
                );
            }
        }
    }

    #[test]
    fn okklusion_dimpft_die_verdeckte_texel() {
        // Heller Himmel, kein Emittent: ein schwarzer Okkluder
        // direkt über einem Texel muss dessen Wert deutlich unter
        // den eines freien Texels auf derselben Zeile drücken.
        // (Anmerkung: Das Bake-Feld ist virtuell — es schwebt über
        // der Geometrie, ein Flächen-Primitiv an seiner Stelle wäre
        // ein Soforttreffer.)
        let black = [0.0; 3];
        let sdf = SdfScene::from_prims(vec![SdfPrim::sphere([-1.0, 0.0, 1.3], 1.2, black)]);
        let albedo = vec![black];
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            ior: &[],
            cfg: PtCfg {
                sky: [0.9, 0.9, 0.9],
                ..Default::default()
            },
        };
        let out = bake(&sc, &boden(2.0), 8, 48, 5);
        // Welt-x=-1 liegt bei Texel 2 (fu = 0.3125 → x = -0.75,
        // noch gut unter der Kugelmitte), frei ist Texel 7 (x = 1.75).
        let below = out[4 * 8 + 2];
        let open = out[4 * 8 + 7];
        let lb: f32 = below.iter().sum();
        let lo: f32 = open.iter().sum();
        assert!(lo > lb * 2.0, "Okkluder ohne Wirkung: {lb} vs {lo}");
    }

    #[test]
    fn emittent_ueber_der_mitte_hebt_die_mitte() {
        // Schwarzer Himmel: der Leuchtkörper strahlt — mittig unter
        // ihm muss es hell sein, an der Ecke deutlich schwächer.
        // Kein Boden-Primitiv: das Feld schwebt virtuell über ihr.
        let black = [0.0; 3];
        let sdf =
            SdfScene::from_prims(vec![SdfPrim::sphere([0.0, 0.0, 2.0], 0.6, [5.0, 4.0, 3.0])]);
        let albedo = vec![black];
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            ior: &[],
            cfg: PtCfg {
                sky: black,
                ..Default::default()
            },
        };
        let out = bake(&sc, &boden(2.0), 8, 128, 3);
        let c = out[4 * 8 + 4]; // mittig unter dem Leuchtkörper
        let cs: f32 = c.iter().sum();
        assert!(cs > 1.0, "Mitte sieht kein Licht: {c:?}");
        let e = out[0]; // Ecke — sieht die Kugel nur flach am Rand
        let es: f32 = e.iter().sum();
        assert!(cs > es * 1.5, "Mitte/Ecke unverhältnismäßig: {cs} vs {es}");
    }
}
