//! M7 Box 3 — Offline-Modus (CPU-Referenzkern).
//!
//! Der Offline-Modus ist die Standbild-Schiene: ein Fortschritt des
//! progressiven Path-Tracers wird bis zu einer Passzahl gefahren,
//! optional mit der Ray-Reconstruction (Box 2) entrauscht und dann
//! über die bekannte HDR-Pipeline (M5) belichtet, tonemapped und
//! sRGB-kodiert. Der GPU-Pfad `re_wgpu::OfflineGpu` fährt dieselbe
//! Folge — Tracer-Spiegel, Rekonstruktor-Spiegel, dann derselbe
//! Encoder dieses Moduls — und liefert dasselbe lineare Bild; das
//! Encoding läuft bewusst beidseitig auf dem Host, damit die
//! Standbild-Ausgabe nicht von der Tone-Kurven-Spiegelung abhängt.
//!
//! Paritäts-Doktrin: keine eigene Numerik außer der Reihenfolge —
//! [`still_linear`] reiht nur [`crate::pt::PtAccum`]-Pässe und
//! [`crate::rr::reconstruct`] aneinander, Zug für Zug dieselbe Folge
//! wie der Zusammensetzungs-Treiber.

use crate::hdr::HdrPipeline;
use crate::pt::{PtAccum, PtCam, PtScene};
use crate::rr::{guides, reconstruct, RrCfg};

/// Ein Offline-Fortschritt: `passes` Pässe über der Szene, optional
/// mit Rekonstruktion (Führung am letzten Pass — deterministisch).
pub fn still_linear(
    sc: &PtScene,
    cam: &PtCam,
    w: u32,
    h: u32,
    passes: u32,
    denoise: Option<&RrCfg>,
) -> Vec<f32> {
    let mut acc = PtAccum::new(w, h);
    for _ in 0..passes {
        acc.pass(sc, cam);
    }
    match denoise {
        Some(cfg) => reconstruct(&acc.rgb, &guides(sc, cam, w, h, passes), w, h, passes, cfg),
        None => acc.rgb,
    }
}

/// Linear → RGBA8 über die HDR-Pipeline (Belichtung + Kurve + sRGB).
/// Derselbe Aufruf dient dem CPU- und dem GPU-Pfad — die Encoding-
/// Seite der Standbilder ist geteiltes Datum, kein zweiter Spiegel.
pub fn encode(rgb: &[f32], ev100: f32) -> Vec<u8> {
    let pipe = HdrPipeline::with_ev100(ev100);
    let mut out = Vec::with_capacity(rgb.len() / 3 * 4);
    for i in 0..rgb.len() / 3 {
        let [r, g, b] = pipe.process_u8([rgb[i * 3], rgb[i * 3 + 1], rgb[i * 3 + 2]]);
        out.extend_from_slice(&[r, g, b, 255]);
    }
    out
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pt::PtCfg;
    use crate::sdf::{SdfPrim, SdfScene};

    fn halle() -> (SdfScene, Vec<[f32; 3]>) {
        let black = [0.0; 3];
        let sdf = SdfScene::from_prims(vec![
            SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], black),
            SdfPrim::sphere([0.0, 6.0, 0.0], 2.0, [6.0, 4.5, 3.0]),
            SdfPrim::sphere([1.4, 0.8, 0.0], 0.8, black),
            SdfPrim::sphere([-1.6, 0.6, -0.8], 0.6, black),
        ]);
        let albedo = vec![[0.6, 0.6, 0.62], black, [0.8, 0.25, 0.15], [0.2, 0.4, 0.8]];
        (sdf, albedo)
    }

    #[test]
    fn stilllauf_wiederholt_sich_bitgenau() {
        let (sdf, albedo) = halle();
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            ior: &[],
            cfg: PtCfg {
                max_depth: 2,
                tmax: 40.0,
                max_steps: 64,
                ..Default::default()
            },
        };
        let cam = PtCam::look_at([0.0, 1.6, 4.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], 8.0, 1.4);
        let a = still_linear(&sc, &cam, 8, 8, 4, None);
        let b = still_linear(&sc, &cam, 8, 8, 4, None);
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b.iter()) {
            assert_eq!(x.to_bits(), y.to_bits());
        }
    }

    #[test]
    fn entraeuschung_veraendert_und_erhaelt() {
        let (sdf, albedo) = halle();
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            ior: &[],
            cfg: PtCfg {
                max_depth: 2,
                tmax: 40.0,
                max_steps: 64,
                ..Default::default()
            },
        };
        let cam = PtCam::look_at([0.0, 1.6, 4.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], 8.0, 1.4);
        let raw = still_linear(&sc, &cam, 8, 8, 4, None);
        let cfg = RrCfg::default();
        let soft = still_linear(&sc, &cam, 8, 8, 4, Some(&cfg));
        assert_eq!(raw.len(), soft.len());
        let bewegt = raw
            .iter()
            .zip(soft.iter())
            .filter(|(a, b)| (**a - **b).abs() > 5e-3)
            .count();
        assert!(bewegt > 0, "Rekonstruktion ohne jede Wirkung");
    }

    #[test]
    fn encoding_liefert_deckende_rgba8() {
        // Zwei Pixel: tiefes Schwarz und ein überbelichtetes Rot.
        let rgb = [0.0, 0.5, 1.0, 4.0, 0.25, 0.75];
        let rgba = encode(&rgb, 1.0);
        assert_eq!(rgba.len(), 8);
        assert_eq!(rgba[3], 255);
        assert_eq!(rgba[7], 255);
        // Die Kurve muss am Rand der Skala stehen: Schwarz bleibt
        // (fast) schwarz, kräftiges Rot wird (fast) weiß.
        assert!(rgba[0] <= 2, "Schwarz nicht schwarz: {}", rgba[0]);
        assert!(rgba[4] > 200, "Hell wurde nicht hell: {}", rgba[4]);
    }
}
