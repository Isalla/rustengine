//! Raster-Kern der Teilchen-Auslage (Box B): additiver Splat als CPU-Wahrheit.
//!
//! Paritäts-Doktrin wie bei der UI (M4 P1): Dieser Module-Kern ist die
//! Referenz, der WGSL-Pass `re-wgpu/src/fx.rs` spiegelt ihn Zug für Zug.
//! Die Konventionen sind zwischen beiden Seiten vertraglich fixiert und
//! durch das Tor `crates/re-wgpu/tests/fx.rs` pixelweise verifiziert:
//!
//! * **Projektion.** `view_proj` steht spaltenmajor (Spalte 0 zuerst,
//!   wie `glam::Mat4::to_cols_array`); ein Punkt `(x, y, z)` landet bei
//!   `px = (cx/cw·0.5 + 0.5)·W`, `py = (0.5 − cy/cw·0.5)·H` —
//!   Bildschirm-Pixel mit Ursprung oben links, y nach unten.
//! * **Größe.** Ein Teilchen ist ein Quadrat der Kantenlänge `size`
//!   Meter; sein Bildschirmradius ist `size·size_scale/cw` Pixel mit
//!   `size_scale = f_y·H/4` (`f_y` = y-y-Komponente der Projektion).
//!   Das ist die perspektivische Näherung kleiner Scheiben — bewusst
//!   keine Eckpunkt-Projektion, damit CPU und GPU dieselbe Division
//!   in derselben Reihenfolge rechnen.
//! * **Rechteck.** Die überstrichenen Pixel sind exakt
//!   `[floor(px−r), ceil(px+r)) × [floor(py−r), ceil(py+r))` —
//!   die GPU klemmt dieselben Ecken an den Rand (Top-Left-Regel),
//!   darum ist die Abdeckung identisch.
//! * **Fall-off.** Mit `d = ‖(x+0.5−px, y+0.5−py)‖/r` trägt das
//!   Teilchen bei `a = ((1 − d²)²)·color.a` (additiv, nur für d < 1).
//!   Nur IEEE-Grundoperationen und `sqrt` — Hot-Pfad-Regel der Kiste.
//! * **Blenden.** Rein additiv (eins, eins): Die Reihenfolge der
//!   Teilchen ist für das Ergebnis gleichgültig, es gibt keinen
//!   Sortier- oder Gleichstand-Fall zwischen CPU und GPU.

use crate::sim::FxInstance;

/// Projektions-Untergrund: ViewProj-Matrix (16 f32, spaltenmajor) und der
/// Größenskalierer `f_y·H/4` für die Zielhöhe in Pixeln.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FxCam {
    pub view_proj: [f32; 16],
    pub size_scale: f32,
}

impl FxCam {
    /// Projektion auf den Bildschirm; `None` hinter der Near-Ebene.
    fn project(&self, p: &[f32; 3], w_px: f32, h_px: f32, size: f32) -> Option<(f32, f32, f32)> {
        let m = &self.view_proj;
        let cx = m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12];
        let cy = m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13];
        let cw = m[3] * p[0] + m[7] * p[1] + m[11] * p[2] + m[15];
        if cw <= 1e-4 || size <= 0.0 {
            return None;
        }
        let px = (cx / cw * 0.5 + 0.5) * w_px;
        let py = (0.5 - cy / cw * 0.5) * h_px;
        let r = size * self.size_scale / cw;
        if r <= 0.0 {
            return None;
        }
        Some((px, py, r))
    }
}

/// Splatzt die Charge additiv in `dst` (RGBA, 4·w·h f32, linear,
/// Startwerte unverändert). `dst` darf Werte über eins hinaus sammeln —
/// die Blende ist additiv, das Encoder-Team klemmt später.
pub fn splat(dst: &mut [f32], w: u32, h: u32, cam: &FxCam, charge: &[FxInstance]) {
    debug_assert_eq!(dst.len(), (w as usize) * (h as usize) * 4, "Zielgröße");
    let (wf, hf) = (w as f32, h as f32);
    for p in charge {
        let Some((px, py, r)) = cam.project(&p.pos, wf, hf, p.size) else {
            continue;
        };
        let x0 = (px - r).floor().max(0.0) as u32;
        let x1 = (px + r).ceil().min(wf) as u32;
        let y0 = (py - r).floor().max(0.0) as u32;
        let y1 = (py + r).ceil().min(hf) as u32;
        let (cr, cg, cb, ca) = (p.color[0], p.color[1], p.color[2], p.color[3]);
        for y in y0..y1 {
            let dy = y as f32 + 0.5 - py;
            let zeile = ((y * w) as usize) * 4;
            for x in x0..x1 {
                let dx = x as f32 + 0.5 - px;
                let d = (dx * dx + dy * dy).sqrt() / r;
                if d >= 1.0 {
                    continue;
                }
                let s = 1.0 - d * d;
                let a = s * s * ca;
                let i = zeile + (x as usize) * 4;
                dst[i] += cr * a;
                dst[i + 1] += cg * a;
                dst[i + 2] += cb * a;
                dst[i + 3] += a;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Kamera auf der +Z-Achse, Blick zum Ursprung: VP = P·T(0,0,−d).
    /// f=1 (90° Öffnung), quadratischer Bildausschnitt der Kantenlänge `h`.
    fn cam_front(d: f32, h: u32) -> FxCam {
        let near = 0.1f32;
        let far = 4000.0f32;
        let pz = (far + near) / (near - far);
        let pz2 = 2.0 * far * near / (near - far);
        // Spaltenmajor: VP = P · View(Translation).
        FxCam {
            view_proj: [
                1.0,
                0.0,
                0.0,
                0.0,
                0.0,
                1.0,
                0.0,
                0.0,
                0.0,
                0.0,
                pz,
                -1.0,
                0.0,
                0.0,
                pz2 - d * pz,
                d,
            ],
            size_scale: 1.0 * h as f32 * 0.25,
        }
    }

    fn teilchen(pos: [f32; 3], size: f32, color: [f32; 4]) -> FxInstance {
        FxInstance { pos, size, color }
    }

    fn puffer(w: u32, h: u32) -> Vec<f32> {
        vec![0.0; (w as usize) * (h as usize) * 4]
    }

    #[test]
    fn splat_analytik_am_mittelpunkt() {
        let (w, h) = (64u32, 64u32);
        let cam = cam_front(4.0, h);
        // Ursprung, size 1 m: r = 1·(1·64/4)/4 = 4 px, Zentrum (32, 32).
        let mut dst = puffer(w, h);
        splat(
            &mut dst,
            w,
            h,
            &cam,
            &[teilchen([0.0, 0.0, 0.0], 1.0, [1.0, 0.5, 0.0, 0.8])],
        );
        // Pixel (32,32): Probe 0.5 px seitlich → d = √0.5/4.
        let d = ((0.5f32 * 0.5 + 0.5 * 0.5).sqrt()) / 4.0;
        let s = 1.0 - d * d;
        let a = s * s * 0.8;
        let i = (32 * w as usize + 32) * 4;
        assert!((dst[i] - a).abs() < 1e-6, "Rot");
        assert!((dst[i + 1] - 0.5 * a).abs() < 1e-6, "Grün skaliert");
        assert_eq!(dst[i + 2], 0.0, "Blau trägt nichts bei");
        assert!((dst[i + 3] - a).abs() < 1e-6, "Alpha summiert mit");
        // Außerhalb des Radius (4 px + Rand) muss alles null bleiben.
        assert_eq!(dst[(32 * w as usize + 40) * 4], 0.0, "jenseits d ≥ 1");
        assert_eq!(dst[(27 * w as usize + 32) * 4], 0.0, "Zeile 27: d ≥ 1");
        // Und innerhalb: mindestens die Mittelsäule leuchtet.
        assert!(dst[(32 * w as usize + 33) * 4] > 0.0);
    }

    #[test]
    fn splat_ist_additiv_und_reihenfolge_gleichgueltig() {
        let (w, h) = (32u32, 32u32);
        let cam = cam_front(4.0, h);
        let a = teilchen([-0.2, 0.0, 0.0], 0.8, [1.0, 0.0, 0.0, 0.5]);
        let b = teilchen([0.2, 0.0, 0.0], 0.8, [0.0, 0.0, 1.0, 0.5]);
        let mut eine = puffer(w, h);
        splat(&mut eine, w, h, &cam, &[a, b]);
        let mut andere = puffer(w, h);
        splat(&mut andere, w, h, &cam, &[b]);
        splat(&mut andere, w, h, &cam, &[a]);
        // Additiv geblendet: beide Folgen weichen nur um Rundungsulp ab.
        let dmax = eine
            .iter()
            .zip(&andere)
            .fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
        assert!(dmax < 1e-6, "Addition muss vertauschbar sein ({dmax})");
    }

    #[test]
    fn splat_hinter_der_kamera_und_verhungert_ist_stumm() {
        let (w, h) = (16u32, 16u32);
        let cam = cam_front(4.0, h);
        let mut dst = puffer(w, h);
        let stumme = [
            teilchen([0.0, 0.0, 5.0], 1.0, [1.0, 1.0, 1.0, 1.0]), // hinter dem Auge
            teilchen([0.0, 0.0, 4.0], 1.0, [1.0, 1.0, 1.0, 1.0]), // exakt im Auge (cw = 0)
            teilchen([0.0, 0.0, 0.0], 0.0, [1.0, 1.0, 1.0, 1.0]), // Größe null
            teilchen([0.0, 0.0, 0.0], -1.0, [1.0, 1.0, 1.0, 1.0]), // Größe negativ
        ];
        splat(&mut dst, w, h, &cam, &stumme);
        assert!(dst.iter().all(|v| *v == 0.0), "nichts darf treffen");
    }

    #[test]
    fn splat_am_rand_klemmt_ohne_panik() {
        let (w, h) = (32u32, 32u32);
        let cam = cam_front(4.0, h);
        // Deutlich außerhalb des Bildes: mittlere Kante groß, Zentrum weg.
        let weit = [
            teilchen([4.0, 0.0, 0.0], 2.0, [1.0, 0.0, 0.0, 1.0]), // rechts hinaus
            teilchen([-4.0, 3.0, 0.0], 2.0, [0.0, 1.0, 0.0, 1.0]), // links oben
            teilchen([0.0, -3.9, 0.0], 3.0, [0.0, 0.0, 1.0, 1.0]), // unten
        ];
        let mut dst = puffer(w, h);
        splat(&mut dst, w, h, &cam, &weit);
        assert!(dst.iter().all(|v| *v >= 0.0), "nur Addition");
        assert!(
            dst.iter().any(|v| *v > 0.0),
            "Rand-Teilchen treffen sichtbar"
        );
    }

    #[test]
    fn winziges_teilchen_trifft_genau_ein_pixel() {
        let (w, h) = (16u32, 16u32);
        let cam = cam_front(4.0, h);
        // Mittelpunkt exakt auf Pixelmitte (8.5, 8.5), r = 0.5 px:
        // Das geklemmte Rechteck ist 8..9 × 8..9 — ein einziges Pixel,
        // und dessen Probe liegt auf d = 0 (Fall-off 1, Beitrag = 1).
        let mut dst = puffer(w, h);
        splat(
            &mut dst,
            w,
            h,
            &cam,
            &[teilchen([0.25, -0.25, 0.0], 0.5, [1.0, 1.0, 1.0, 1.0])],
        );
        let leuchtend = dst.chunks_exact(4).filter(|p| p[0] > 0.0).count();
        assert_eq!(leuchtend, 1, "exakt ein Pixel wie nach Kantenregel der GPU");
        assert!((dst[(8 * 16 + 8) * 4] - 1.0).abs() < 1e-6);
    }
}
