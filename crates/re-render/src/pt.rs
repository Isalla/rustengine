//! M7 Box 1 — progressiver Path-Tracer (CPU-Referenzkern).
//!
//! Der Kern folgt der Paritäts-Doktrin: er ist die Referenz, der
//! WGSL-Spiegel `pt.wgsl` (`re_wgpu::PtGpu`) marschiert Zug für Zug
//! nach. Damit das herstellerneutral gelingt (die Lehre aus BUG-002),
//! gilt auch hier:
//!
//! * **Keine Transzendenten im Zufallspfad.** Der Zufall ist eine
//!   `u32`-Kette (lowbias32-Hash, nur `xor/shr/mul` — auf jeder
//!   Plattform bitgenau) und die Gleichverteilung skaliert mit dem
//!   Zweierpotenz-Faktor 2⁻²⁴ (exakt). Die Cosinus-Richtung kommt aus
//!   Malley-Projektion mit Verwerfungs-Scheibe: nur `+ - * / sqrt`,
//!   kein `sin`/`cos` — `sqrt` ist in WGSL korrekt gerundet.
//!   Anmerkung: der Spiegel kappt die Verwerfungsschleife wie dieser
//!   Kern auf 64 Versuche — eine ungebundene `loop` brach auf
//!   Mesa/Naga als Funktionskörper fehlerhaft zusammen (BUG-007).
//! * **Kamera als Datum.** Die Basisvektoren und der Pixelmaßstab
//!   werden hier ausgerechnet und dem Spiegel vorgesetzt; der Shader
//!   normalisiert nur noch.
//! * **Derselbe Rechenpfad.** Die Suchschleife ist Schritt für Schritt
//!   [`crate::sdf::trace`] nachgebaut, die running mean teilt durch
//!   `f32(pass)` — beidseitig als Division, nicht als Reziprok-Mult.
//!
//! Szenenmodell: ein [`crate::sdf::SdfScene`]-Feld plus Albedo je
//! Primitiv (Parallel-Tabelle — der SDF-Kern bleibt unverändert).
//! Getestet wird gegen den Spiegel in `re-wgpu/tests/pt.rs`; dieser
//! Kern trägt die Unit-Tore für Determinismus, Hemisphäre und
//! Konvergenz.

use crate::sdf::{SdfRay, SdfScene, TraceCfg, V3};

/// Oberflächenabstand nach einem Streuschritt — größer als `eps_hit`
/// der Suche, kleiner als jede Szenenkrümmung. Kernvertrag mit
/// `pt.wgsl`.
pub const PT_OFF: f32 = 2.0e-3;

/// lowbias32 (Chris Wellon): bijektiver `u32`-Hash aus `xor/shr/mul`
/// — ganzzahlig, also auf CPU und GPU bitidentisch. Kernvertrag.
pub fn hash32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^= x >> 16;
    x
}

/// Gleichverteilung auf [0,1): die oberen 24 Bit als Vielfaches von
/// 2⁻²⁴ — `u32`→`f32`-Wandlung und Zweierpotenz-Mult sind exakt.
pub fn unif(x: u32) -> f32 {
    (x >> 8) as f32 * (1.0 / 16777216.0)
}

/// Ein Zug aus dem Strom: Hash vorziehen, dann abschöpfen.
fn next(s: &mut u32) -> f32 {
    *s = hash32(*s);
    unif(*s)
}

/// Startwert des Pixelstroms — jede (Pass, Pixel)-Kombination startet
/// eine eigene, wiederholbare Folge. Kernvertrag mit `pt.wgsl`.
pub fn seed_pass(seed: u32, pass: u32, pix: u32) -> u32 {
    hash32(seed ^ pass.wrapping_mul(0x9E37_79B9) ^ pix.wrapping_mul(0x85EB_CA77))
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn mul3(a: V3, b: V3) -> V3 {
    [a[0] * b[0], a[1] * b[1], a[2] * b[2]]
}
fn dot(a: V3, b: V3) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
/// Normalisierung als Division — dieselbe Formel wie `norm3` im
/// Spiegel (und wie `sdf::norm`).
fn norm(v: V3) -> V3 {
    let l = dot(v, v).sqrt();
    if l == 0.0 {
        [0.0; 3]
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

/// Tangentialvektor zu `n`: die Achse mit der kleinsten
/// `n`-Betrag-Komponente wird crossed; Gleichstand schlägt in
/// Achsenreihenfolge x, y, z durch — exakte Vergleiche, auf beiden
/// Seiten dieselbe Entscheidung. Kernvertrag mit `pt.wgsl`.
fn basis_t(n: V3) -> V3 {
    let (ax, ay, az) = (n[0].abs(), n[1].abs(), n[2].abs());
    let e = if ax <= ay && ax <= az {
        [1.0, 0.0, 0.0]
    } else if ay <= az {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    norm(cross(e, n))
}

/// Cosinus-gewichtete Richtung um `n` (Malley): zwei Stromzüge geben
/// per Verwerfung einen Scheibenpunkt, die Höhe holt `sqrt(1 − r²)` —
/// die Dichte trägt den Cosinus-Faktor, das Lambda-Kürzelt den
/// Lambert-Wegweiser (π fällt ohnehin aus dem Durchgriff). Die
/// Verwerfung ist hart auf 64 Versuche gekappt (die Kette bricht
/// statistisch nie aus, aber die Kappe hält den Pfad deterministisch
/// — Kernvertrag mit `pt.wgsl`, siehe BUG-007).
pub fn cos_dir(n: V3, s: &mut u32) -> V3 {
    let (x, y) = {
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        for _ in 0..64 {
            x = 2.0 * next(s) - 1.0;
            y = 2.0 * next(s) - 1.0;
            if x * x + y * y <= 1.0 {
                break;
            }
        }
        (x, y)
    };
    let z = (1.0 - x * x - y * y).max(0.0).sqrt();
    let t = basis_t(n);
    let b = cross(n, t);
    add(add(scale(t, x), scale(b, y)), scale(n, z))
}

/// Kamera als Datum: Ursprung, orientierte Basis und Pixelmaßstab
/// (`pxscale` = Tangens der halben Blendöffnung je Pixelhöhe). Der
/// Spiegel rechnet nie eigenes — nur die Primärstrahl-Norm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PtCam {
    pub pos: V3,
    pub fwd: V3,
    pub right: V3,
    pub up: V3,
    pub pxscale: f32,
}

impl PtCam {
    /// Blick von `pos` nach `ziel`; `hint` grob oben, `hoehe` =
    /// Bildhöhe in Einheiten, `vfov` = Vertikalfeld in Radiant.
    pub fn look_at(pos: V3, ziel: V3, hint: V3, hoehe: f32, vfov: f32) -> Self {
        let fwd = norm(sub(ziel, pos));
        let mut right = norm(cross(fwd, hint));
        if right == [0.0; 3] {
            right = [1.0, 0.0, 0.0];
        }
        let up = cross(right, fwd);
        Self {
            pos,
            fwd,
            right,
            up,
            pxscale: (vfov * 0.5).tan() * 2.0 / hoehe,
        }
    }
}

/// Such- und Streuparameter — identisch auf beiden Seiten.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PtCfg {
    /// maximale Streutiefe (Anzahl diffuser Strecken)
    pub max_depth: u32,
    pub eps_hit: f32,
    pub eps_step: f32,
    pub tmax: f32,
    pub max_steps: u32,
    /// Himmelsstrahlung beim Ausstieg
    pub sky: V3,
    /// Stromwurzel über alle Pixel und Pässe
    pub seed: u32,
}

impl Default for PtCfg {
    fn default() -> Self {
        Self {
            max_depth: 4,
            eps_hit: 2.0e-4,
            eps_step: 1.0e-4,
            tmax: 60.0,
            max_steps: 128,
            sky: [0.2, 0.35, 0.6],
            seed: 7,
        }
    }
}

/// Tracer-Szene: SDF-Feld plus Albedo je Primitiv (Parallel-Tabelle,
/// Index wie `Hit::prim`).
pub struct PtScene<'a> {
    pub sdf: &'a SdfScene,
    pub albedo: &'a [V3],
    pub cfg: PtCfg,
}

impl<'a> PtScene<'a> {
    /// Strahl von `ro` in Richtung `rd`: ein Streupfad, summierte
    /// Strahlung. Scheinwerfer-Logik: Emission endet den Pfad,
    /// Diffusfläche multipliziert den Durchgriff und streut cosine-
    /// gewichtet, Ausstieg liefert Himmel. Nach `max_depth` diffusen
    /// Strecken endet der Pfad schweigend (kein Russian-Roulette —
    /// Determinismus vor Varianz).
    pub fn radiance(&self, ro: V3, rd: V3, s: &mut u32) -> V3 {
        let tcfg = TraceCfg {
            eps_hit: self.cfg.eps_hit,
            eps_step: self.cfg.eps_step,
            tmax: self.cfg.tmax,
            max_steps: self.cfg.max_steps,
        };
        let mut acc = [0.0; 3];
        let mut thr = [1.0; 3];
        let (mut o, mut d) = (ro, rd);
        for _ in 0..self.cfg.max_depth {
            match crate::sdf::trace(
                self.sdf,
                &SdfRay {
                    ro: o,
                    rd: d,
                    tmin: 0.0,
                },
                &tcfg,
            ) {
                Some(h) => {
                    if h.emis[0] > 0.0 || h.emis[1] > 0.0 || h.emis[2] > 0.0 {
                        acc = add(acc, mul3(thr, h.emis));
                        return acc;
                    }
                    thr = mul3(thr, self.albedo[h.prim as usize]);
                    o = add(h.pos, scale(h.n, PT_OFF));
                    d = cos_dir(h.n, s);
                }
                None => {
                    acc = add(acc, mul3(thr, self.cfg.sky));
                    return acc;
                }
            }
        }
        acc
    }

    /// Primärstrahl durch Pixel `(x, y)` mit Jitter aus dem Strom.
    pub fn primary(&self, cam: &PtCam, w: u32, h: u32, x: u32, y: u32, s: &mut u32) -> (V3, V3) {
        let fx = (x as f32 + next(s)) - (w as f32) * 0.5;
        let fy = (y as f32 + next(s)) - (h as f32) * 0.5;
        let rd = norm(add(add(cam.fwd, scale(cam.right, fx * cam.pxscale)), {
            scale(cam.up, fy * cam.pxscale)
        }));
        (cam.pos, rd)
    }
}

/// Progressiver Accumulator: laufendes Mittel je Kanal, Passnummer in
/// `n`. Die Mittelung teilt durch `f32(n)` (Division, kein Reziprok)
/// — Zug um Zug dieselbe Folge wie der Spiegel.
#[derive(Clone, Debug)]
pub struct PtAccum {
    pub w: u32,
    pub h: u32,
    pub n: u32,
    pub rgb: Vec<f32>,
}

impl PtAccum {
    pub fn new(w: u32, h: u32) -> Self {
        Self {
            w,
            h,
            n: 0,
            rgb: vec![0.0; (w * h) as usize * 3],
        }
    }

    /// Ein progressiver Durchgang: je Pixel ein frischer Strom, ein
    /// Pfad, ein Mittel-Schritt.
    pub fn pass(&mut self, sc: &PtScene, cam: &PtCam) {
        self.n += 1;
        let nf = self.n as f32;
        for i in 0..(self.w * self.h) as usize {
            let (x, y) = ((i as u32) % self.w, (i as u32) / self.w);
            let mut s = seed_pass(sc.cfg.seed, self.n, i as u32);
            let (ro, rd) = sc.primary(cam, self.w, self.h, x, y, &mut s);
            let rad = sc.radiance(ro, rd, &mut s);
            let b = i * 3;
            for (slot, r) in self.rgb[b..b + 3].iter_mut().zip(rad) {
                *slot += (r - *slot) / nf;
            }
        }
    }

    /// Mittlerer quadratischer Abstand gegen ein Referenzbild.
    pub fn rmse_vs(&self, other: &[f32]) -> f32 {
        let mut sum = 0.0;
        for (a, b) in self.rgb.iter().zip(other.iter()) {
            let d = a - b;
            sum += d * d;
        }
        (sum / self.rgb.len() as f32).sqrt()
    }
}

// ── Unit-Tore ──────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdf::SdfPrim;

    fn halle() -> (SdfScene, Vec<V3>) {
        // Bodenhalle mit Leuchtkuppel und zwei Diffus-Kugeln.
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
    fn strom_ist_deterministisch_und_normiert() {
        let mut s = seed_pass(42, 1, 0);
        let mut sum = 0.0f32;
        let mut min = 1.0f32;
        let mut max = 0.0f32;
        for _ in 0..4096 {
            let u = next(&mut s);
            assert!((0.0..1.0).contains(&u), "Wert {u} außerhalb [0,1)");
            sum += u;
            min = min.min(u);
            max = max.max(u);
        }
        // feste Saat → feste Folge; die Toleranzen prüft der Same selbst
        let mean = sum / 4096.0;
        assert!((mean - 0.5).abs() < 0.02, "Mittel {mean}");
        assert!(min < 0.02 && max > 0.98, "Spanne [{min},{max}]");
        // zweiter Anlauf mit derselben Wurzel: bitgleich
        let mut s2 = seed_pass(42, 1, 0);
        assert_eq!(next(&mut s2).to_bits(), {
            let mut s = seed_pass(42, 1, 0);
            next(&mut s).to_bits()
        });
    }

    #[test]
    fn cos_dir_trefft_hemisphaere_und_mittelt_zweidrittel_hoehe() {
        let n = [0.0, 1.0, 0.0];
        let mut s = seed_pass(9, 3, 11);
        let mut zy = 0.0;
        for _ in 0..4096 {
            let d = cos_dir(n, &mut s);
            assert!(dot(d, n) >= 0.0, "unter der Fläche");
            let l = dot(d, d).sqrt();
            assert!((l - 1.0).abs() < 1e-5, "nicht normiert: {l}");
            zy += d[1];
        }
        // Malley: über der Cosinus-Dichte ist die mittlere Höhe 2/3
        assert!((zy / 4096.0 - 2.0 / 3.0).abs() < 0.03, "Höhenmittel {zy}");
    }

    #[test]
    fn progressiv_konvergiert_gegen_den_langlauf() {
        let (sdf, albedo) = halle();
        let sc = PtScene {
            sdf: &sdf,
            albedo: &albedo,
            cfg: PtCfg {
                max_depth: 3,
                tmax: 40.0,
                max_steps: 64,
                ..Default::default()
            },
        };
        let cam = PtCam::look_at([0.0, 1.6, 4.0], [0.0, 1.2, 0.0], [0.0, 1.0, 0.0], 24.0, 1.4);
        let (w, h) = (12, 12);
        let mut ref_acc = PtAccum::new(w, h);
        for _ in 0..512 {
            ref_acc.pass(&sc, &cam);
        }
        let mut fast = PtAccum::new(w, h);
        let mut err_prev = f32::INFINITY;
        for probe in [8, 32, 128] {
            while fast.n < probe {
                fast.pass(&sc, &cam);
            }
            let err = fast.rmse_vs(&ref_acc.rgb);
            assert!(err < err_prev, "Konvergenz gestört: {err} nach {probe}");
            err_prev = err;
        }
        // kein schwarzes Bild: die Halle muss Licht einsammeln
        assert!(
            ref_acc
                .rgb
                .iter()
                .max_by(|a, b| a.total_cmp(b))
                .copied()
                .unwrap()
                > 0.5,
            "Bild ohne Licht"
        );
    }
}
