//! M7 Box 2 — Ray-Reconstruction (CPU-Referenzkern).
//!
//! Der Kern folgt der Paritäts-Doktrin: er ist die Referenz, der
//! WGSL-Spiegel `rr.wgsl` (`re_wgpu::RrGpu`) marschiert Zug für Zug
//! nach. Wie im Path-Tracer gilt (die Lehre aus BUG-002 und BUG-007):
//!
//! * **Keine Transzendenten.** Alle Gewichte sind rationale
//!   Funktionen (`s²/(s² + d²)`) — nur `+ - * /` und eine `sqrt` für
//!   die Konfidenzskala; `sqrt` ist auf beiden Seiten korrekt
//!   gerundet. Keine `loop` ohne Kappe, nur gebundene `for`-Stufen.
//! * **Deterministische Reihenfolge.** Nachbarschaftstast und
//!   Summenreihenfolge stehen fest (dy außen, dx innen); beide
//!   Seiten lesen dieselbe Eingabe der Stufe (Doppel-Puffer).
//! * **Führungsdaten aus dem Pfad, nicht aus dem Rauschen.** Die
//!   Filtergewichte kommen aus dem Ersttreffer des Kamerastrahls —
//!   [`guides`] rechnet ihn mit demselben Jitter-Strom wie
//!   [`crate::pt::PtAccum::pass`], also sitzt die Führung exakt auf
//!   dem Bild, das sie entrauschen soll. Der Path-Tracer-Kern bleibt
//!   dafür unverändert.
//!
//! Verfahren: À-Trous-Wavelet-Kette (Haar, verdichtete 3×3-Kerne mit
//! Schrittweite 1, 2, 4, 8, 16). Jede Stufe bildet die geglättete
//! Näherung `h` (kantenvermeidender Mittelwert aus Ort, Normale,
//! Ebenabstand und Albedo) und den Detailkoeffizienten
//! `w = f − h`; ist `|w|` unter der Rauschschwelle `tau`, gilt das
//! Detail als Rauschen und `h` übernimmt, sonst bleibt es stehen.
//! Die Schwelle skaliert mit `1/sqrt(pass)` — ein längst
//! konvergierter Fortschritt bleibt fast unverändert, ein junger wird
//! kräftig geglättet. Das ist der offene Ersatz für DLSS-RR: keine
//! ML-Komponente, sondern ein Rekonstruktor, dessen jeder Schritt dem
//! Spiegel Zug für Zug folgt.

use crate::pt::{seed_pass, PtCam, PtScene};
use crate::sdf::{SdfRay, TraceCfg, V3};

/// Ein Führungsdatensatz je Pixel: Ersttreffer des Kamerastrahls.
/// Für Himmel: `hit = false`, `dist = tmax`, `nrm = -rd`, `alb = 0`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RrGuide {
    pub pos: V3,
    pub nrm: V3,
    pub alb: V3,
    pub dist: f32,
    pub hit: bool,
}

/// Filter-Konditionen — Signaturen im Quadrat, damit das Gewicht
/// rational bleibt (kein `exp`). Kernvertrag mit `rr.wgsl`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RrCfg {
    /// À-Trous-Stufen (Schrittweiten 1, 2, 4, …, 2^(levels−1))
    pub levels: u32,
    /// Normale-Signatur²: `1 − cos` zwischen Führungen
    pub sn2: f32,
    /// Ebenabstands-Signatur²: lotrechter Abstand des Nachbarn von
    /// der Tangentalebene der Mitte, normiert auf die Tiefe — eine
    /// zusammenhängende Fläche hat überall 0, eine Okklusionskante
    /// sprungartige Werte
    pub sp2: f32,
    /// Albedo-Signatur²: relative Farb-Differenz
    pub sa2: f32,
    /// Schwellwurf: `tau = tau0 · s · (|lum| + floor)` mit `s =
    /// 1/sqrt(pass)`
    pub tau0: f32,
    /// Helligkeits-Untergrenze der Schwelle (dunkle Pixel brauchen
    /// eine eigene Rauschfloor-Skala)
    pub floor: f32,
}

impl Default for RrCfg {
    fn default() -> Self {
        Self {
            levels: 5,
            sn2: 0.05,
            sp2: 0.02,
            sa2: 0.008,
            tau0: 1.4,
            floor: 0.15,
        }
    }
}

/// Helligkeit — dieselbe Klammerung auf beiden Seiten.
pub fn luma(rgb: [f32; 3]) -> f32 {
    (rgb[0] * 0.299 + rgb[1] * 0.587) + rgb[2] * 0.114
}

/// Führungsfeld je Pixel für Pass `pass_no`: Primärstrahl mit
/// Jitter aus demselben Strom wie `PtAccum::pass`, dann ein
/// Ersttreffer über das SDF-Feld. Kein Zufall nach dem Jitter — die
/// Führung ist deterministisch.
pub fn guides(sc: &PtScene, cam: &PtCam, w: u32, h: u32, pass_no: u32) -> Vec<RrGuide> {
    let tcfg = TraceCfg {
        eps_hit: sc.cfg.eps_hit,
        eps_step: sc.cfg.eps_step,
        tmax: sc.cfg.tmax,
        max_steps: sc.cfg.max_steps,
    };
    let mut out = Vec::with_capacity((w * h) as usize);
    for i in 0..(w * h) {
        let mut s = seed_pass(sc.cfg.seed, pass_no, i);
        // Primärstrahl aus demselben Strom wie `PtAccum::pass` — die
        // beiden Jitter-Züge sitzen an derselben Stelle der Folge.
        let (ro, rd) = sc.primary(cam, w, h, i % w, i / w, &mut s);
        match crate::sdf::trace(sc.sdf, &SdfRay { ro, rd, tmin: 0.0 }, &tcfg) {
            Some(hv) => out.push(RrGuide {
                pos: hv.pos,
                nrm: hv.n,
                alb: sc.albedo[hv.prim as usize],
                dist: hv.t,
                hit: true,
            }),
            None => out.push(RrGuide {
                pos: [
                    cam.pos[0] + rd[0] * sc.cfg.tmax,
                    cam.pos[1] + rd[1] * sc.cfg.tmax,
                    cam.pos[2] + rd[2] * sc.cfg.tmax,
                ],
                nrm: [-rd[0], -rd[1], -rd[2]],
                alb: [0.0; 3],
                dist: sc.cfg.tmax,
                hit: false,
            }),
        }
    }
    out
}

/// Rekonstruktion: `levels` À-Trous-Stufen über dem rauschigen Bild.
/// `noisy` ist interleaved RGB (3 × w·h), `g` das Führungsfeld
/// derselben Größe; zurück läuft dasselbe Format. Die Stufe liest
/// immer das Stufeneingangsbild (Doppel-Puffer) — Zug für Zug
/// dieselbe Reihenfolge wie der Spiegel.
pub fn reconstruct(
    noisy: &[f32],
    g: &[RrGuide],
    w: u32,
    h: u32,
    pass_no: u32,
    cfg: &RrCfg,
) -> Vec<f32> {
    let s = 1.0 / (pass_no as f32).sqrt();
    let mut f = noisy.to_vec();
    let mut out = vec![0.0f32; f.len()];
    // Separable 3×3-Glocke [1,2,1]/4 — feste Literalgewichte.
    let wk = [0.25f32, 0.5, 0.25];
    for k in 0..cfg.levels {
        let d = 1u32 << k;
        for y in 0..h {
            for x in 0..w {
                let p = ((y * w + x) as usize) * 3;
                let gc = g[(y * w + x) as usize];
                let lc = luma([f[p], f[p + 1], f[p + 2]]);
                let (mut sw, mut cr, mut cg, mut cb) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
                for dy in -1..=1i32 {
                    for dx in -1..=1i32 {
                        let xx = (x as i32 + dx * d as i32).clamp(0, w as i32 - 1) as u32;
                        let yy = (y as i32 + dy * d as i32).clamp(0, h as i32 - 1) as u32;
                        let q = ((yy * w + xx) as usize) * 3;
                        let gq = g[(yy * w + xx) as usize];
                        let sp = wk[(dx + 1) as usize] * wk[(dy + 1) as usize];
                        let dn = (1.0 - dot(gc.nrm, gq.nrm)).max(0.0);
                        let wn = cfg.sn2 / (cfg.sn2 + dn * dn);
                        // Lotrechter Abstand des Nachbarn von der
                        // Tangentalebene der Mitte, tiefen-normiert —
                        // auf einer zusammenhängenden Fläche überall 0
                        // (kein Horizont-Problem), an Kanten groß.
                        let pd = dot(
                            gc.nrm,
                            [
                                gq.pos[0] - gc.pos[0],
                                gq.pos[1] - gc.pos[1],
                                gq.pos[2] - gc.pos[2],
                            ],
                        )
                        .abs()
                            / (gc.dist + gq.dist + 1e-3);
                        let wp = cfg.sp2 / (cfg.sp2 + pd * pd);
                        let ra = ((gc.alb[0] - gq.alb[0]).abs()
                            + (gc.alb[1] - gq.alb[1]).abs()
                            + (gc.alb[2] - gq.alb[2]).abs())
                            / (gc.alb[0]
                                + gq.alb[0]
                                + gc.alb[1]
                                + gq.alb[1]
                                + gc.alb[2]
                                + gq.alb[2]
                                + 1e-3);
                        let wa = cfg.sa2 / (cfg.sa2 + ra * ra);
                        let wgt = sp * wn * wp * wa;
                        sw += wgt;
                        cr += f[q] * wgt;
                        cg += f[q + 1] * wgt;
                        cb += f[q + 2] * wgt;
                    }
                }
                let hr = cr / sw;
                let hg = cg / sw;
                let hb = cb / sw;
                let wr = f[p] - hr;
                let wg = f[p + 1] - hg;
                let wb = f[p + 2] - hb;
                let m = wr.abs().max(wg.abs()).max(wb.abs());
                let tau = cfg.tau0 * s * (lc.abs() + cfg.floor);
                if m > tau {
                    out[p] = hr + wr;
                    out[p + 1] = hg + wg;
                    out[p + 2] = hb + wb;
                } else {
                    out[p] = hr;
                    out[p + 1] = hg;
                    out[p + 2] = hb;
                }
            }
        }
        std::mem::swap(&mut f, &mut out);
    }
    f
}

fn dot(a: V3, b: V3) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}

/// Mittlerer quadratischer Abstand zweier Bilder.
pub fn rmse(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = 0.0;
    for (x, y) in a.iter().zip(b.iter()) {
        let d = x - y;
        sum += d * d;
    }
    (sum / a.len() as f32).sqrt()
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pt::PtCfg;
    use crate::sdf::{SdfPrim, SdfScene};

    fn flach() -> (SdfScene, Vec<V3>) {
        // Eine Ebene im Abstand 4, normalsicher gefüllt — Führung
        // ohne Kanten, damit das Feld exakt ist.
        let sdf = SdfScene::from_prims(vec![SdfPrim::plane(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0; 3],
        )]);
        (sdf, vec![[0.6, 0.6, 0.6]])
    }

    #[test]
    fn feld_sitzt_auf_dem_pass_strom() {
        // guides(pass n) zieht denselben Jitter wie PtAccum::pass im
        // n-ten Durchgang: dieselbe primary(), derselbe Strom-Anfang,
        // also muss der Ersttreffer bitgleich sein.
        use crate::pt::seed_pass;
        use crate::sdf::{trace, SdfRay};
        let (sdf, albedo) = flach();
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            ior: &[],
            cfg: PtCfg::default(),
        };
        let cam = PtCam::look_at([0.0, 0.0, 2.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], 8.0, 1.2);
        let g = guides(&sc, &cam, 4, 4, 3);
        let mut s = seed_pass(sc.cfg.seed, 3, 0);
        let (ro, rd) = sc.primary(&cam, 4, 4, 0, 0, &mut s);
        let hv = trace(
            &sdf,
            &SdfRay { ro, rd, tmin: 0.0 },
            &TraceCfg {
                eps_hit: sc.cfg.eps_hit,
                eps_step: sc.cfg.eps_step,
                tmax: sc.cfg.tmax,
                max_steps: sc.cfg.max_steps,
            },
        )
        .expect("Ebene trifft");
        for k in 0..3 {
            assert_eq!(g[0].pos[k].to_bits(), hv.pos[k].to_bits(), "Achse {k}");
        }
        // Himmel hätte hit=false — hier trifft jeder Strahl die Ebene
        assert!(g.iter().all(|gv| gv.hit));
    }

    #[test]
    fn gleichformiges_feld_bleibt_gleichformig() {
        let c = [0.4, 0.55, 0.2];
        let (w, h) = (6, 6);
        let mut img = vec![0.0f32; (w * h) as usize * 3];
        let mut g = Vec::new();
        for i in 0..(w * h) as usize {
            img[i * 3] = c[0];
            img[i * 3 + 1] = c[1];
            img[i * 3 + 2] = c[2];
            g.push(RrGuide {
                pos: [0.0, 0.0, 0.0],
                nrm: [0.0, 0.0, 1.0],
                alb: [0.5, 0.5, 0.5],
                dist: 3.0,
                hit: true,
            });
        }
        let out = reconstruct(&img, &g, w, h, 4, &RrCfg::default());
        for i in 0..(w * h) as usize {
            for k in 0..3 {
                assert!(
                    (out[i * 3 + k] - c[k]).abs() < 1e-5,
                    "Pixel {i} Kanal {k}: {} statt {}",
                    out[i * 3 + k],
                    c[k]
                );
            }
        }
    }

    #[test]
    fn entraeuscht_synthetisches_rauschen_und_haelt_kanten() {
        // Zwei Flächen (verschiedene Albedo/Normale) mit determini-
        // stem Pseudo-Rauschen: RMSE gegen die Sauberkeit muss
        // fallen, die Kantenseite muss stehen bleiben. Die Amplitude
        // skaliert — wie im Path-Tracer — mit der Konfidenz
        // 1/sqrt(n) des geprüften Passes.
        let (w, h) = (16, 16);
        let pass_no = 8u32;
        let amp = 1.3 / (pass_no as f32).sqrt();
        let mut clean = vec![0.0f32; (w * h) as usize * 3];
        let mut g = Vec::new();
        let mut noisy = vec![0.0f32; (w * h) as usize * 3];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let left = x < w / 2;
                let c = if left {
                    [0.8, 0.3, 0.2]
                } else {
                    [0.2, 0.4, 0.8]
                };
                let n = if left {
                    [0.0, 0.0, 1.0]
                } else {
                    [1.0, 0.0, 0.0]
                };
                let alb = if left {
                    [0.8, 0.3, 0.2]
                } else {
                    [0.2, 0.4, 0.8]
                };
                clean[i * 3] = c[0];
                clean[i * 3 + 1] = c[1];
                clean[i * 3 + 2] = c[2];
                g.push(RrGuide {
                    pos: [x as f32, y as f32, 0.0],
                    nrm: n,
                    alb,
                    dist: 4.0,
                    hit: true,
                });
                // deterministisches Rauschen aus dem lowbias32-Strom
                let mut s = crate::pt::hash32(i as u32 ^ 0x5EED);
                for k in 0..3 {
                    s = crate::pt::hash32(s);
                    let u = crate::pt::unif(s);
                    noisy[i * 3 + k] = c[k] * (1.0 + amp * (2.0 * u - 1.0));
                }
            }
        }
        let before = rmse(&noisy, &clean);
        let out = reconstruct(&noisy, &g, w, h, pass_no, &RrCfg::default());
        let after = rmse(&out, &clean);
        assert!(after < before * 0.7, "kaum geglättet: {before} -> {after}");
        // Kante: links dunkelrot, rechts dunkelblau — direkt an der
        // Teilung darf kein Mischfarb-Wert aus der Nachbarseite stehen
        for y in 2..h - 2 {
            let l = ((y * w + (w / 2 - 1)) as usize) * 3;
            let r = ((y * w + (w / 2)) as usize) * 3;
            assert!(out[l] > out[l + 2], "Kante links verläuft: {y}");
            assert!(out[r + 2] > out[r], "Kante rechts verläuft: {y}");
        }
    }

    #[test]
    fn hallen_reconstruction_verringert_rmse_gegen_den_langlauf() {
        // Echtes Streulicht-Bild: ein kurzer Lauf (8 Pässe) muss nach
        // der Rekonstruktion näher am Langlauf (256 Pässe) liegen als
        // vorher — das Tor zählt gegen die Referenz, nicht gegen sich
        // selbst.
        use crate::pt::{PtAccum, PtCfg};
        let black = [0.0; 3];
        let sdf = SdfScene::from_prims(vec![
            SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], black),
            SdfPrim::sphere([0.0, 6.0, 0.0], 2.0, [6.0, 4.5, 3.0]),
            SdfPrim::sphere([1.4, 0.8, 0.0], 0.8, black),
            SdfPrim::sphere([-1.6, 0.6, -0.8], 0.6, black),
        ]);
        let albedo = vec![[0.6, 0.6, 0.62], black, [0.8, 0.25, 0.15], [0.2, 0.4, 0.8]];
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            ior: &[],
            cfg: PtCfg {
                max_depth: 3,
                tmax: 40.0,
                max_steps: 64,
                ..Default::default()
            },
        };
        let cam = PtCam::look_at([0.0, 1.6, 4.0], [0.0, 1.0, 0.0], [0.0, 1.0, 0.0], 16.0, 1.4);
        let (w, h) = (16, 16);
        let mut reference = PtAccum::new(w, h);
        for _ in 0..256 {
            reference.pass(&sc, &cam);
        }
        let mut short = PtAccum::new(w, h);
        for _ in 0..8 {
            short.pass(&sc, &cam);
        }
        let g = guides(&sc, &cam, w, h, 8);
        let out = reconstruct(&short.rgb, &g, w, h, 8, &RrCfg::default());
        let before = rmse(&short.rgb, &reference.rgb);
        let after = rmse(&out, &reference.rgb);
        assert!(
            after < before * 0.85,
            "Halle ohne Gewinn: {before} -> {after}"
        );
    }
}
