//! Das Windfeld: ein Euler-Gitter mit fester Schrittfolge (M17, Kasten 1).
//!
//! Determinismus-Vertrag wie bei `re-physics`: ausschließlich IEEE-
//! Addition, -Multiplikation, -Subtraktion, -Division und `sqrt` im
//! Takt; kein FMA, kein transzendentes `sin`/`exp`; fester
//! Zeitschritt; Schleifen in Zeilenmajor-Reihenfolge über feste
//! Indizes — zwei frische Felder mit gleichem Start und gleicher
//! Schrittfolge liefern bitgenaue Spuren (Tor: [`Field::velocity_bytes`]).
//!
//! Ablauf eines [`Field::step`] — die Reihenfolge ist Teil der Doktrin,
//! jede Änderung ist ein Reset aller Stempel:
//!
//! 1. **Anheften**: Feststoffzellen auf Ruhe, Randzellen auf Grundwind.
//! 2. **Kraft**: sanfte Relaxation zum Grundwind, dann je Zelle zwei
//!    Zufallsstöße aus dem Brunnen (Turbulenz; Reihenfolge Zelle für
//!    Zelle, erst X, dann Z).
//! 3. **Wirbelstärke-Einschnürung**: Krümmung ω aus zentralen
//!    Differenzen, Drallkraft ε·(N×ω) mit harter Schwelle gegen Null.
//! 4. **Projektion**: Jacobi-Schritte gegen die Divergenz; Feststoffe
//!    setzen Randneumann durch Nachbarmittelung (nur Flü-Nachbarn zählen).
//! 5. **Advektion**: semi-Lagrangisch mit bilinearer Abtastung am
//!    zurückverfolgten Punkt, klemmend aufs Gitter.
//! 6. erneut **Anheften** — das Feld verlässt `step` rand- und
//!    feststoffrein.
//!
//! Die Zufallsstöße sind als Naht ausgeklinkt: [`Field::next_noise`]
//! zieht die Matte eines Takts, [`Field::step_with_noise`] verzehrt
//! sie — bitgenau dieselbe Folge wie `step` (Tor: forcing_naht_bitgenau).
//! Daran zapft der GPU-Spiegel (`re-wgpu`, field.wgsl) denselben
//! Brunnen, ohne dass die WGSL-Seite u64-Rechnen müsste.
//!
//! Das Gitter liegt in der XZ-Ebene (Höhe als Indexachse erst mit den
//! Clipmap-Kästen); Vegetation, Partikel, Wasserwirbel und Audioproben
//! lesen dasselbe Feld über [`Field::sample`].

use crate::rng::Rng;

/// Bauvorschrift des Feldes — alle Werte sind beim Bauen endgültig.
#[derive(Clone, Copy, Debug)]
pub struct FieldCfg {
    /// Zellen in X-Richtung (Wind fällt in +X), mindestens 3.
    pub w: usize,
    /// Zellen in Z-Richtung, mindestens 3.
    pub h: usize,
    /// Kantenlänge einer Zelle in Metern, > 0.
    pub cell: f32,
    /// Fester Zeitschritt in Sekunden, > 0.
    pub dt: f32,
    /// Grundwind (m/s in XZ) — Ruhewert der Relaxation und Randwert.
    pub wind: [f32; 2],
    /// Stärke der Zufallsstöße in Zellen-Einheiten (0 schaltet Turbulenz).
    pub turbulence: f32,
    /// ε der Wirbelstärke-Einschnürung (0 schaltet Drallkraft).
    pub vorticity: f32,
    /// Jacobi-Schritte der Projektion pro Takt.
    pub iters: u32,
    /// Weltlage der Gitterecke (XZ in Metern) — für Clipmap-Ebenen
    /// und Weltpositionen; [`Field::sample`] rechnet gegen sie.
    pub origin: [f32; 2],
    /// Brunnenstartwert — gleicher Same, gleiche Spur.
    pub seed: u64,
}

/// Relaxationsrate zum Grundwind pro Takt — fest geschrieben, damit
/// die Dämpfung nie von einer Konfigurationsänderung mitgeworfen wird.
/// Öffentlich: der GPU-Spiegel (`re-wgpu`, field.wgsl) muss denselben
/// Wert fahren wie der Kern.
pub const RELAX: f32 = 0.01;

/// Schwelle der Drall-Normalisierung: unter ihr bleibt die Kraft null.
/// Öffentlich — dieselbe Verabredung mit dem GPU-Spiegel.
pub const DRALL_EPS: f32 = 1e-12;

#[derive(Clone, Debug)]
pub struct Field {
    w: usize,
    h: usize,
    cell: f32,
    dt: f32,
    wind: [f32; 2],
    turbulence: f32,
    vorticity: f32,
    iters: u32,
    origin: [f32; 2],
    rng: Rng,
    /// Geschwindigkeit je Zelle, Zeilenmajor (Index `y * w + x`).
    vel: Vec<[f32; 2]>,
    /// Strömungsdruck — Jacobi-Variable der Projektion.
    pressure: Vec<f32>,
    /// 1 = Feststoff: Ruhe, keine Advektion, Neumann-Rand.
    solid: Vec<u8>,
    /// Wirbelstärke ω des letzten Drallschritts.
    omega: Vec<f32>,
    /// Advektionsquelle (Tiefkopie von `vel` vor dem Umschreiben).
    src: Vec<[f32; 2]>,
    /// Jacobi-Arbeitspuffer.
    p_next: Vec<f32>,
    /// Divergenz-Arbeitspuffer.
    div: Vec<f32>,
}

impl Field {
    /// Leeres Feld: alles Strömung, Rand und Inneres auf Grundwind.
    pub fn new(cfg: FieldCfg) -> Self {
        assert!(
            cfg.w >= 3 && cfg.h >= 3,
            "Gitter zu klein: {}×{}",
            cfg.w,
            cfg.h
        );
        assert!(
            cfg.cell > 0.0 && cfg.dt > 0.0,
            "cell und dt müssen positiv sein"
        );
        let n = cfg.w * cfg.h;
        let mut f = Field {
            w: cfg.w,
            h: cfg.h,
            cell: cfg.cell,
            dt: cfg.dt,
            wind: cfg.wind,
            turbulence: cfg.turbulence,
            vorticity: cfg.vorticity,
            iters: cfg.iters,
            origin: cfg.origin,
            rng: Rng(cfg.seed),
            vel: vec![[cfg.wind[0], cfg.wind[1]]; n],
            pressure: vec![0.0; n],
            solid: vec![0; n],
            omega: vec![0.0; n],
            src: vec![[0.0; 2]; n],
            p_next: vec![0.0; n],
            div: vec![0.0; n],
        };
        f.pin();
        f
    }

    /// Rechteck (inklusive Ränder) zu Feststoff machen; die Zellen
    /// kommen zur Ruhe. Über den Gitterrand geklemmt.
    pub fn add_rect(&mut self, x0: usize, y0: usize, x1: usize, y1: usize) {
        let x0 = x0.min(self.w - 1);
        let x1 = x1.min(self.w - 1);
        let y0 = y0.min(self.h - 1);
        let y1 = y1.min(self.h - 1);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * self.w + x;
                self.solid[i] = 1;
                self.vel[i] = [0.0, 0.0];
                self.pressure[i] = 0.0;
            }
        }
        self.pin();
    }

    /// Gegenkopplungs-Tür (Kiste 3): einen Punktwirbel einschießen. Je
    /// Strömungszelle mit Abstand d zur Mitte (XZ, Weltmeter) wächst
    /// der Tangentialstoß mit `g = gamma / (d² + cell²)` — Kern glatt
    /// bei einer Zelle, keine Division durch null, kein Kappungsrand
    /// (der Impuls ist nirgends hart abgeschnitten, nur klein).
    /// `gamma > 0` dreht gegen den Uhrzeigersinn: rechts vom Kern nach
    /// +z, über dem Kern nach −x. Feststoffzellen bleiben in Ruhe,
    /// Randzellen heftet `pin` zurück an den Grundwind — ein Einschuss
    /// am Rand wirft die Randbedingung nicht um.
    pub fn add_wirbel(&mut self, cx: f32, cz: f32, gamma: f32) {
        assert!(
            cx.is_finite() && cz.is_finite() && gamma.is_finite(),
            "Wirbel-Einschuss verlangt endliche Eingaben"
        );
        if gamma == 0.0 {
            return; // Nichtstun: ein Null-Wirbel fasst nichts an — nicht einmal das Vorzeichen von Null
        }
        let e2 = self.cell * self.cell;
        for y in 0..self.h {
            for x in 0..self.w {
                let i = y * self.w + x;
                if self.solid[i] != 0 {
                    continue;
                }
                let px = self.origin[0] + (x as f32 + 0.5) * self.cell;
                let pz = self.origin[1] + (y as f32 + 0.5) * self.cell;
                let dx = px - cx;
                let dz = pz - cz;
                let g = gamma / (dx * dx + dz * dz + e2);
                self.vel[i][0] += -dz * g;
                self.vel[i][1] += dx * g;
            }
        }
        self.pin();
    }

    /// Gegenkopplungs-Tür (Kiste 3): gerichteten Schub einschießen. Je
    /// Strömungszelle zählt der Stoß `(sx, sz)` gewichtet mit
    /// `k = cell² / (d² + cell²)` — in der Mitte volle Kraft, quadratisch
    /// abfallend. Ein Nachlauf ist ein Schub gegen die Fahrtrichtung;
    /// die Windschatten-Tür liest ihn später mit `sample` wieder aus.
    pub fn add_schub(&mut self, cx: f32, cz: f32, sx: f32, sz: f32) {
        assert!(
            cx.is_finite() && cz.is_finite() && sx.is_finite() && sz.is_finite(),
            "Schub-Einschuss verlangt endliche Eingaben"
        );
        if sx == 0.0 && sz == 0.0 {
            return; // Nichtstun: ein Null-Schub fasst nichts an — auch nicht das Vorzeichen von Null
        }
        let e2 = self.cell * self.cell;
        for y in 0..self.h {
            for x in 0..self.w {
                let i = y * self.w + x;
                if self.solid[i] != 0 {
                    continue;
                }
                let px = self.origin[0] + (x as f32 + 0.5) * self.cell;
                let pz = self.origin[1] + (y as f32 + 0.5) * self.cell;
                let dx = px - cx;
                let dz = pz - cz;
                let k = e2 / (dx * dx + dz * dz + e2);
                self.vel[i][0] += sx * k;
                self.vel[i][1] += sz * k;
            }
        }
        self.pin();
    }

    /// Relief in die Maske pressen: Wo die Höhenfunktion über der
    /// Luftlinie steht, wird die Zelle zu Feststoff. Die Höhenfunktion
    /// bekommt Zellmittelpunkte in Weltmetern — sie darf nur lesen,
    /// und die Maske ist bijektiv durch Gitter und Funktion bestimmt.
    /// Anschließend heftet `pin` die Randzellen ohne Gipfel wieder
    /// auf Grundwind.
    pub fn mask_by_height<F>(&mut self, luftlinie: f32, mut erhebung: F)
    where
        F: FnMut(f32, f32) -> f32,
    {
        for y in 0..self.h {
            for x in 0..self.w {
                let cx = self.origin[0] + (x as f32 + 0.5) * self.cell;
                let cz = self.origin[1] + (y as f32 + 0.5) * self.cell;
                let i = y * self.w + x;
                if erhebung(cx, cz) > luftlinie {
                    self.solid[i] = 1;
                    self.vel[i] = [0.0, 0.0];
                    self.pressure[i] = 0.0;
                }
            }
        }
        self.pin();
    }

    /// Ein Zeitschritt in der festen Reihenfolge der Modul-Doku.
    pub fn step(&mut self) {
        let noise = self.next_noise();
        self.step_with_noise(&noise);
    }

    /// Den Brunnen einen Takt weit ziehen: je innerer Feststoff-freier
    /// Zelle zwei vorzeichenbehaftete Stöße in Kraft-Reihenfolge
    /// (zeilenmajor, erst X, dann Z). Rand- und Feststoffzellen
    /// stehen bei null — sie werden nie gestoßen. Bei turbulence = 0
    /// ruht der Brunnen, die Matte ist überall null.
    pub fn next_noise(&mut self) -> Vec<[f32; 2]> {
        let mut n = vec![[0.0f32; 2]; self.w * self.h];
        if self.turbulence > 0.0 {
            for y in 1..self.h - 1 {
                for x in 1..self.w - 1 {
                    let i = y * self.w + x;
                    if self.solid[i] != 0 {
                        continue;
                    }
                    n[i] = [self.rng.signed(), self.rng.signed()];
                }
            }
        }
        n
    }

    /// Ein Takt mit vorgezogenem Kraft-Rauschen — die Naht des
    /// GPU-Spiegels: Der Spiegel zieht dieselbe Brunnenfolge auf der
    /// CPU und lädt sie hoch. Schrittfolge und Operationsordnung sind
    /// mit [`Field::step`] identisch (Tor: forcing_naht_bitgenau); der
    /// Rufer trägt die Verantwortung, dass Frame und Maskenstand
    /// zusammenpassen.
    pub fn step_with_noise(&mut self, noise: &[[f32; 2]]) {
        assert_eq!(noise.len(), self.w * self.h, "Rausch-Frame falscher Größe");
        self.pin();
        self.forcing(noise);
        if self.vorticity > 0.0 {
            self.vorticity_force();
        }
        self.project();
        self.advect();
        self.pin();
    }

    /// Grundwind neu setzen — die Tür für die Wetterlage: Der
    /// Synoptik-Wind aus M14 tritt hier ein. Der Rand wird beim
    /// nächsten Takt umgeheftet, das Innere gleitet über die
    /// Relaxation sanft hinterher (kein Sprung ins Bild).
    pub fn set_wind(&mut self, wind: [f32; 2]) {
        self.wind = wind;
    }

    pub fn wind(&self) -> [f32; 2] {
        self.wind
    }

    /// Bilinear abgetastete Geschwindigkeit in Weltmetern (XZ),
    /// klemmend ans Gitter; Feststoffzellen stehen bei Ruhe.
    pub fn sample(&self, x: f32, z: f32) -> [f32; 2] {
        // Zellmittelpunkte: Zelle i hat Mitte origin + (i + 0.5)·cell.
        let gx = ((x - self.origin[0]) / self.cell - 0.5).clamp(0.0, (self.w - 1) as f32);
        let gz = ((z - self.origin[1]) / self.cell - 0.5).clamp(0.0, (self.h - 1) as f32);
        let ix = gx as usize;
        let iz = gz as usize;
        let ix1 = (ix + 1).min(self.w - 1);
        let iz1 = (iz + 1).min(self.h - 1);
        let fx = gx - ix as f32;
        let fz = gz - iz as f32;
        let a = self.vel[iz * self.w + ix];
        let b = self.vel[iz * self.w + ix1];
        let c = self.vel[iz1 * self.w + ix];
        let d = self.vel[iz1 * self.w + ix1];
        let ab = mix(a, b, fx);
        let cd = mix(c, d, fx);
        mix(ab, cd, fz)
    }

    /// Rohe Zellgeschwindigkeit ohne Interpolation.
    pub fn cell_vel(&self, x: usize, y: usize) -> [f32; 2] {
        self.vel[y * self.w + x]
    }

    /// Steht an der Weltlage Feststoff? Außerhalb des Spielfelds: nein.
    pub fn solid_at(&self, x: f32, z: f32) -> bool {
        let ix = ((x - self.origin[0]) / self.cell).floor();
        let iz = ((z - self.origin[1]) / self.cell).floor();
        if ix < 0.0 || iz < 0.0 || ix >= self.w as f32 || iz >= self.h as f32 {
            return false;
        }
        self.solid[iz as usize * self.w + ix as usize] != 0
    }

    pub fn dims(&self) -> (usize, usize) {
        (self.w, self.h)
    }

    /// Weltlage der Gitterecke und Kantenlänge — für Ebenen-Logik.
    pub fn frame(&self) -> ([f32; 2], f32) {
        (self.origin, self.cell)
    }

    pub fn is_solid(&self, x: usize, y: usize) -> bool {
        self.solid[y * self.w + x] != 0
    }

    /// Die Feststoffmaske als dichte Byte-Zeile (1 = Feststoff),
    /// Zeilenmajor — der Upload-Stoff für den GPU-Spiegel.
    pub fn solid_mask(&self) -> &[u8] {
        &self.solid
    }

    /// Summe der |Divergenz| über die inneren Zellen — Diagnose und
    /// Beweis, dass die Projektion arbeitet.
    pub fn divergence_norm(&self) -> f32 {
        let mut sum = 0.0f32;
        for y in 1..self.h - 1 {
            for x in 1..self.w - 1 {
                let i = y * self.w + x;
                if self.solid[i] != 0 {
                    continue;
                }
                let l = self.vel[i - 1];
                let r = self.vel[i + 1];
                let u = self.vel[i - self.w];
                let d = self.vel[i + self.w];
                let dxy = (r[0] - l[0] + (d[1] - u[1])) * 0.5;
                sum += dxy.abs();
            }
        }
        sum
    }

    /// Momentaufnahme der Geschwindigkeit als Little-Endian-Bytes —
    /// der Stoff, aus dem die Zwillingsläufe verglichen werden.
    pub fn velocity_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.vel.len() * 8);
        for v in &self.vel {
            out.extend_from_slice(&v[0].to_le_bytes());
            out.extend_from_slice(&v[1].to_le_bytes());
        }
        out
    }

    /// Rand auf Grundwind, Feststoff auf Ruhe — vor und nach jedem Takt.
    fn pin(&mut self) {
        for y in 0..self.h {
            for x in 0..self.w {
                let i = y * self.w + x;
                if self.solid[i] != 0 {
                    self.vel[i] = [0.0, 0.0];
                } else if x == 0 || y == 0 || x == self.w - 1 || y == self.h - 1 {
                    self.vel[i] = self.wind;
                }
            }
        }
    }

    /// Relaxation zum Grundwind plus je innerer Zelle die zwei Stöße
    /// aus der Rauschmatte (von [`Field::next_noise`] gezogen — die
    /// Zugreihenfolge des Brunnens wohnt dort, hier wird nur addiert).
    fn forcing(&mut self, noise: &[[f32; 2]]) {
        let turb = self.turbulence;
        for y in 1..self.h - 1 {
            for x in 1..self.w - 1 {
                let i = y * self.w + x;
                if self.solid[i] != 0 {
                    continue;
                }
                let v = &mut self.vel[i];
                v[0] += (self.wind[0] - v[0]) * RELAX;
                v[1] += (self.wind[1] - v[1]) * RELAX;
                if turb > 0.0 {
                    let n = noise[i];
                    v[0] += turb * n[0];
                    v[1] += turb * n[1];
                }
            }
        }
    }

    /// ω = ∂v/∂x − ∂u/∂z (zentrale Differenzen), dann Drallkraft
    /// ε·cell·(N×ω) mit N = ∇|ω|/|∇|ω||. Feststoffe lesen als Ruhe —
    /// an ihnen entsteht Wirbelstärke von selbst (Haftbedingung).
    fn vorticity_force(&mut self) {
        let (w, h) = (self.w, self.h);
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let l = self.vel[i - 1];
                let r = self.vel[i + 1];
                let u = self.vel[i - w];
                let d = self.vel[i + w];
                self.omega[i] = (r[1] - l[1] - (d[0] - u[0])) * 0.5;
            }
        }
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                if self.solid[i] != 0 {
                    continue;
                }
                let nx = (self.omega[i + 1].abs() - self.omega[i - 1].abs()) * 0.5;
                let nz = (self.omega[i + w].abs() - self.omega[i - w].abs()) * 0.5;
                let len = (nx * nx + nz * nz).sqrt();
                if len > DRALL_EPS {
                    let inv = 1.0 / len;
                    let ox = self.omega[i];
                    let v = &mut self.vel[i];
                    // N × (ω·ĥ) = (N_z·ω, −N_x·ω); Skalenfaktor ε·cell·dt.
                    let k = self.vorticity * self.cell * self.dt;
                    v[0] += k * (nz * inv) * ox;
                    v[1] -= k * (nx * inv) * ox;
                }
            }
        }
    }

    /// Divergenz frei machen: Jacobi für p, dann Gradient abziehen.
    /// Feststoff-Nachbarn fallen aus der Mitte (Neumann) und behalten
    /// Ruhe als Geschwindigkeit.
    fn project(&mut self) {
        let (w, h) = (self.w, self.h);
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                if self.solid[i] != 0 {
                    self.div[i] = 0.0;
                    self.pressure[i] = 0.0;
                    continue;
                }
                let l = self.vel[i - 1];
                let r = self.vel[i + 1];
                let u = self.vel[i - w];
                let d = self.vel[i + w];
                self.div[i] = (r[0] - l[0] + (d[1] - u[1])) * 0.5;
            }
        }
        for _ in 0..self.iters {
            for y in 1..h - 1 {
                for x in 1..w - 1 {
                    let i = y * w + x;
                    if self.solid[i] != 0 {
                        self.p_next[i] = 0.0;
                        continue;
                    }
                    let mut sum = 0.0f32;
                    let mut n = 0.0f32;
                    for j in [i - 1, i + 1, i - w, i + w] {
                        if self.solid[j] == 0 {
                            sum += self.pressure[j];
                            n += 1.0;
                        }
                    }
                    if n > 0.0 {
                        self.p_next[i] = (sum - self.div[i]) / n;
                    } else {
                        self.p_next[i] = 0.0;
                    }
                }
            }
            std::mem::swap(&mut self.pressure, &mut self.p_next);
        }
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                if self.solid[i] != 0 {
                    continue;
                }
                let v = &mut self.vel[i];
                // Nur Flü-Nachbarn tragen (sonst steht dort Druck 0 wie
                // an einer Spiegelwand — die Neumann-Hälfte des Randes).
                let pl = if self.solid[i - 1] == 0 {
                    self.pressure[i - 1]
                } else {
                    self.pressure[i]
                };
                let pr = if self.solid[i + 1] == 0 {
                    self.pressure[i + 1]
                } else {
                    self.pressure[i]
                };
                let pu = if self.solid[i - w] == 0 {
                    self.pressure[i - w]
                } else {
                    self.pressure[i]
                };
                let pd = if self.solid[i + w] == 0 {
                    self.pressure[i + w]
                } else {
                    self.pressure[i]
                };
                v[0] -= (pr - pl) * 0.5;
                v[1] -= (pd - pu) * 0.5;
            }
        }
    }

    /// Semi-Lagrangisch: zurückverfolgen, bilinear abtasten, eintragen.
    fn advect(&mut self) {
        self.src.copy_from_slice(&self.vel);
        for y in 1..self.h - 1 {
            for x in 1..self.w - 1 {
                let i = y * self.w + x;
                if self.solid[i] != 0 {
                    continue;
                }
                let v = self.src[i];
                let gx = ((x as f32) - self.dt * v[0] / self.cell).clamp(0.0, (self.w - 1) as f32);
                let gz = ((y as f32) - self.dt * v[1] / self.cell).clamp(0.0, (self.h - 1) as f32);
                self.vel[i] = self.sample_src(gx, gz);
            }
        }
    }

    /// Bilinear in der Advektionsquelle, in Gittereinheiten.
    fn sample_src(&self, gx: f32, gz: f32) -> [f32; 2] {
        let ix = gx as usize;
        let iz = gz as usize;
        let ix1 = (ix + 1).min(self.w - 1);
        let iz1 = (iz + 1).min(self.h - 1);
        let fx = gx - ix as f32;
        let fz = gz - iz as f32;
        let a = self.src[iz * self.w + ix];
        let b = self.src[iz * self.w + ix1];
        let c = self.src[iz1 * self.w + ix];
        let d = self.src[iz1 * self.w + ix1];
        mix(mix(a, b, fx), mix(c, d, fx), fz)
    }
}

/// Lineare Mischung zweier Zellvektoren — feste Operationsfolge,
/// kein `mul_add` (FMA-Verbot der Doktrin).
#[inline]
fn mix(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    let s = 1.0 - t;
    [a[0] * s + b[0] * t, a[1] * s + b[1] * t]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(seed: u64) -> FieldCfg {
        FieldCfg {
            w: 128,
            h: 64,
            cell: 0.5,
            dt: 1.0 / 30.0,
            wind: [2.0, 0.0],
            turbulence: 0.15,
            vorticity: 2.0,
            iters: 24,
            origin: [0.0, 0.0],
            seed,
        }
    }

    /// Die Kraft-Naht bitgenau: ein normaler Takt und ein Takt, dem
    /// man die Rauschmatte zuerst aus dem Brunnen zieht und dann
    /// reicht, sind nicht zu unterscheiden — 240 Takte lang, mit
    /// Block im Feld. Ohne diesen Beweis dürfte der GPU-Spiegel den
    /// Brunnen nicht außerhalb des Kerns nachziehen.
    #[test]
    fn forcing_naht_bitgenau() {
        let mut a = Field::new(cfg(29));
        let mut b = Field::new(cfg(29));
        a.add_rect(60, 16, 64, 48);
        b.add_rect(60, 16, 64, 48);
        for _ in 0..240 {
            a.step();
            let n = b.next_noise();
            b.step_with_noise(&n);
        }
        assert_eq!(a.velocity_bytes(), b.velocity_bytes());
    }

    /// Die Rauschmatte sitzt: Rand- und Feststoffzellen bleiben null,
    /// das Innere trägt die vorzeichenbehafteten Brunnenwerte — und
    /// eine turbulence-Feld mit 0 zieht gar nichts (Brunnen ruht).
    #[test]
    fn rauschmatte_sitzt() {
        let mut f = Field::new(cfg(31));
        f.add_rect(20, 10, 26, 30);
        let n = f.next_noise();
        let (w, h) = f.dims();
        let mut gestoßen = 0usize;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                let rand = x == 0 || y == 0 || x == w - 1 || y == h - 1;
                if rand || f.is_solid(x, y) {
                    assert_eq!(n[i], [0.0, 0.0], "Stoß an Rand/Feststoff ({x},{y})");
                } else {
                    assert!(n[i][0].abs() <= 1.0 && n[i][1].abs() <= 1.0);
                    gestoßen += 1;
                }
            }
        }
        assert!(gestoßen > 0, "das Innere wurde nie gestoßen");
        // Brunnenruhe: Bei turbulence = 0 zieht next_noise nichts.
        let mut c = cfg(31);
        c.turbulence = 0.0;
        let mut f2 = Field::new(c);
        let n2 = f2.next_noise();
        assert!(n2.iter().all(|v| *v == [0.0, 0.0]));
        // Und der Brunnenstand bewegt sich nicht: ein Schritt-Paar
        // aus einem ruhenden Feld bleibt willkürfrei.
        f2.step_with_noise(&n2);
        assert!(f2.velocity_bytes().chunks(8).all(|c| {
            let x = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            (x - 2.0).abs() < 1e-6
        }));
    }

    /// Determinismus-Tor: zwei frische Felder, gleicher Same, gleiche
    /// Taktzahl — die Spur muss auf die Nachkommastelle gleich sein.
    #[test]
    fn zwillinge_liefern_bitgenaue_spur() {
        let mut a = Field::new(cfg(7));
        let mut b = Field::new(cfg(7));
        a.add_rect(60, 16, 64, 48);
        b.add_rect(60, 16, 64, 48);
        for _ in 0..240 {
            a.step();
            b.step();
        }
        assert_eq!(a.velocity_bytes(), b.velocity_bytes());
        // Nicht ausgehöhlt: die Spur muss sich vom Anfangszustand
        // gelöst haben (der Zufallsbrunnen hat wirklich gestoßen).
        assert_ne!(a.velocity_bytes(), Field::new(cfg(7)).velocity_bytes());
        // Und der Same trägt: anderer Brunnen, andere Spur.
        let mut c = Field::new(cfg(8));
        c.add_rect(60, 16, 64, 48);
        for _ in 0..240 {
            c.step();
        }
        assert_ne!(a.velocity_bytes(), c.velocity_bytes());
    }

    /// Der Wind weicht dem Block aus: Haftruhe im Feststoff,
    /// Umströmung an seinen Kanten, Nachlaufdefizit dahinter.
    #[test]
    fn strömung_weicht_dem_hindernis_aus() {
        let mut f = Field::new(cfg(11));
        f.add_rect(64, 16, 68, 48);
        for _ in 0..600 {
            f.step();
        }
        // Ruhe im Block.
        for y in 20..44 {
            assert_eq!(f.cell_vel(66, y), [0.0, 0.0]);
        }
        // Abgelenkt an den Kanten: direkt vor der Ober- und Unterkante
        // muss senkrechte Geschwindigkeit stehen.
        let mut lenkt_ab = 0;
        for x in 56..64 {
            if f.cell_vel(x, 14)[1].abs() > 0.02 {
                lenkt_ab += 1;
            }
            if f.cell_vel(x, 50)[1].abs() > 0.02 {
                lenkt_ab += 1;
            }
        }
        assert!(lenkt_ab >= 4, "zu wenig Ablenkung: {lenkt_ab}");
        // Nachlauf: mittlere Strömgeschwindigkeit hinter dem Block
        // bleibt unter dem Anströmwert.
        let wake = mittleres_u(&f, 76..96, 28..36);
        let up = mittleres_u(&f, 8..28, 28..36);
        assert!(wake < up, "kein Nachlaufdefizit: wake {wake} vs {up}");
    }

    /// Die Drallkraft hält Wirbel lebendig: mit ε > 0 misst das Feld
    /// nach derselben Taktzahl mehr Wirbelstärke im Nachlauf als ohne.
    #[test]
    fn drallkraft_erhält_wirbel() {
        let mut mit = Field::new(cfg(5));
        let mut ohne_cfg = cfg(5);
        ohne_cfg.vorticity = 0.0;
        let mut ohne = Field::new(ohne_cfg);
        mit.add_rect(60, 24, 64, 40);
        ohne.add_rect(60, 24, 64, 40);
        for _ in 0..480 {
            mit.step();
            ohne.step();
        }
        let mit_omega = omega_summe(&mit, 80..126, 4..60);
        let ohne_omega = omega_summe(&ohne, 80..126, 4..60);
        assert!(
            mit_omega > ohne_omega,
            "Drallkraft wirkt nicht: mit {mit_omega} vs ohne {ohne_omega}"
        );
    }

    /// Die Projektion tut, wofür sie da ist: nach den Jacobi-Schritten
    /// ist die Summe der |Divergenz| deutlich kleiner als zuvor.
    /// Im Takt verdient die Projektion ihr Brot: nach derselben
    /// Zahl an Takten hält das Feld mit 24 Jacobi-Schritten nahe der
    /// Inkompressibilität — ohne Projektion türmen dieselben
    /// Zufallsstöße ein Vielfaches an Divergenz auf.
    #[test]
    fn projektion_hält_das_feld_nahe_inkompressibel() {
        let mut mit = Field::new(cfg(3));
        let mut c = cfg(3);
        c.iters = 0;
        let mut ohne = Field::new(c);
        mit.add_rect(40, 20, 44, 44);
        ohne.add_rect(40, 20, 44, 44);
        for _ in 0..300 {
            mit.step();
            ohne.step();
        }
        let d_mit = mit.divergence_norm();
        let d_ohne = ohne.divergence_norm();
        assert!(d_mit > 0.0, "Testboden ohne Divergenz");
        // Faktor 2,5 ist ehrlich gemessen (~3): die höchsten,
        // schachbrettartigen Moden der Zufallsstöße kann ein
        // kolokaliertes Schema per Konstruktion nicht tilgen.
        assert!(
            d_mit * 2.5 < d_ohne,
            "Projektion zu schwach: mit {d_mit} vs ohne {d_ohne}"
        );
    }

    /// Der Löser selbst: auf glatter Eingabe (Sinus allein beim Bauen
    /// — die Doktrin verbietet ihn nur im Takt) tilgen 300
    /// Projektions-Takte — dieselbe verkettete Folge wie im Schritt —
    /// die Divergenz auf unter ein Zehntel. Das kolokalierte Schema
    /// kennt schachbrettartige Obertöne, denen es nicht beikommt; der
    /// GPU-Spiegel (Box C) wird sie mit gestaffeltem Gitter ausweisen,
    /// hier ist die glatte Grenze das Tor.
    #[test]
    fn jacobi_tilgt_glatte_divergenz() {
        let mut c = cfg(3);
        c.w = 48;
        c.h = 24;
        c.iters = 1;
        c.turbulence = 0.0;
        let mut f = Field::new(c);
        // Ein glattes Sinusfeld über das ganze Feld — Rand und
        // Innenwerte springen nicht, sonst misst man hier Kantenmoden
        // statt dem Löser. Sinus nur beim Bauen (Doktrin).
        for y in 0..c.h {
            for x in 0..c.w {
                let i = y * c.w + x;
                let a = std::f32::consts::TAU * x as f32 / c.w as f32;
                let b = std::f32::consts::TAU * y as f32 / c.h as f32;
                f.vel[i] = [0.3 * a.sin() * b.cos(), 0.2 * a.cos() * b.sin()];
            }
        }
        let vor = f.divergence_norm();
        for _ in 0..300 {
            f.project();
        }
        let nach = f.divergence_norm();
        assert!(vor > 0.0, "Testboden ohne Divergenz");
        assert!(
            nach < vor * 0.1,
            "Jacobi zu schwach: vor {vor}, nach {nach}"
        );
    }

    /// Die Lese-Tür: gleichförmiges Feld gibt seinen Wert zurück,
    /// außerhalb wird geklemmt, der Feststoff liest sich als Ruhe.
    #[test]
    fn sample_klemmt_und_liest_ruhe() {
        let mut f = Field::new(cfg(9));
        f.add_rect(30, 10, 34, 54);
        // Randferner Punkt im Grundwind: Wert ≈ wind.
        let v = f.sample(100.0 * f.cell, 32.5 * f.cell);
        assert!(
            (v[0] - 2.0).abs() < 1e-3 && v[1].abs() < 1e-3,
            "Grundwind verrutscht: {v:?}"
        );
        // Klemmung: weit außerhalb bleibt der Randwert stehen.
        let a = f.sample(-500.0, 32.5 * f.cell);
        let b = f.sample(-1e6, 32.5 * f.cell);
        assert_eq!(a, b);
        // Feststoff: Rohwert Ruhe.
        assert_eq!(f.cell_vel(32, 20), [0.0, 0.0]);
    }

    /// Sonde (ignored): Konvergenzverlauf der Projektion auf dem
    /// glatten Feld — bei Bedarf mit `cargo test -p re-fields -- --ignored`
    /// anzeigen lassen.
    #[test]
    #[ignore]
    fn sonde_jacobi_konvergenz() {
        let mut c = cfg(3);
        c.w = 48;
        c.h = 24;
        c.iters = 1;
        c.turbulence = 0.0;
        let mut f = Field::new(c);
        for y in 0..c.h {
            for x in 0..c.w {
                let i = y * c.w + x;
                let a = std::f32::consts::TAU * x as f32 / c.w as f32;
                let b = std::f32::consts::TAU * y as f32 / c.h as f32;
                f.vel[i] = [0.3 * a.sin() * b.cos(), 0.2 * a.cos() * b.sin()];
            }
        }
        println!("Anfang: {}", f.divergence_norm());
        for k in 1..=300 {
            f.project();
            if k % 25 == 0 {
                println!("nach {k:3}: {}", f.divergence_norm());
            }
        }
    }

    /// Der Riegel verstopft den Wind, der Pass schluckt ihn: Maske
    /// bijektiv aus Höhenfunktion, Düse durchs Loch schneller als der
    /// Grundwind, dahinter Windschatten — und alles stempelfest.
    #[test]
    fn wind_fließt_durch_den_pass() {
        let relief = |x: f32, z: f32| -> f32 {
            // Riegel über das ganze Feld von X 27,5 bis 36 m;
            // der Pass liegt bei Z 26 bis 31 m.
            let riegel = (27.5..=36.0).contains(&x);
            let pass = (26.0..31.0).contains(&z);
            if riegel && !pass {
                1.0
            } else {
                0.0
            }
        };
        let mut a = Field::new(cfg(19));
        a.mask_by_height(0.5, relief);
        // Zellenauszählung: 17 Spalten × 54 Reihen (64 minus 10 Pass).
        let fest = (0..64)
            .map(|y| (0..128).filter(|x| a.is_solid(*x, y)).count())
            .sum::<usize>();
        assert_eq!(fest, 17 * 54);
        for _ in 0..900 {
            a.step();
        }
        // Düse: mitten im Pass muss es schneller rauschen als der Grundwind.
        let jet = mittleres_u(&a, 56..72, 54..61);
        assert!(jet > 2.4, "keine Düse im Pass: {jet}");
        // Windschatten: hinter dem Riegel, aber NICHT hinter dem Pass
        // (da steht die Abgasfahne) — in Mauerhöhe bleibt es flau.
        // Der Rundum-Rand schiebt auch von oben und unten herein,
        // darum schattig hier unter 0,85× Zufluss, nicht bei null.
        let schatten = mittleres_u(&a, 84..104, 24..44);
        let zufluss = mittleres_u(&a, 20..40, 24..44);
        assert!(
            schatten < zufluss * 0.85,
            "kein Schatten: {schatten} vs {zufluss}"
        );
        // Stempelfest: zweiter Aufbau, gleiche Höhe, gleiche Takte.
        let mut b = Field::new(cfg(19));
        b.mask_by_height(0.5, relief);
        for _ in 0..900 {
            b.step();
        }
        assert_eq!(a.velocity_bytes(), b.velocity_bytes());
    }

    fn mittleres_u(f: &Field, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>) -> f32 {
        let mut sum = 0.0f32;
        let mut n = 0.0f32;
        for y in ys {
            for x in xs.clone() {
                if !f.is_solid(x, y) {
                    sum += f.cell_vel(x, y)[0];
                    n += 1.0;
                }
            }
        }
        sum / n
    }

    fn omega_summe(f: &Field, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>) -> f32 {
        let mut sum = 0.0f32;
        for y in ys {
            for x in xs.clone() {
                let i = y * f.dims().0 + x;
                if f.solid[i] == 0 {
                    sum += f.omega[i].abs();
                }
            }
        }
        sum
    }

    /// Die Einschuss-Türen in Ruhe: eine Null-Injektion (gamma 0,
    /// Schub 0) muss die Geschwindigkeitsmatrix bitgenau unverändert
    /// lassen — wer Nichts einschießt, darf Nichts anfassen.
    #[test]
    fn einschuss_null_tastet_nichts_an() {
        let mut a = Field::new(cfg(41));
        let b = Field::new(cfg(41));
        a.add_wirbel(20.0, 10.0, 0.0);
        a.add_schub(21.0, 9.5, 0.0, 0.0);
        assert_eq!(a.velocity_bytes(), b.velocity_bytes());
    }

    /// Drehsinn und Abfall des Wirbels: gamma > 0 dreht, wie es die
    /// Tür dokumentiert — rechts vom Kern nach +z, links nach −z, über
    /// dem Kern nach −x — und der Stoß fällt mit dem Abstand glatt ab
    /// (kernnahe Zelle am stärksten, kein Kappungsrand).
    #[test]
    fn wirbel_dreht_wie_beschrieben() {
        let still = FieldCfg {
            wind: [0.0, 0.0],
            turbulence: 0.0,
            vorticity: 0.0,
            ..cfg(43)
        };
        let mut f = Field::new(still);
        let (cx, cz) = (32.0, 16.0);
        f.add_wirbel(cx, cz, 4.0);
        let rechts = f.sample(cx + 4.0, cz);
        let links = f.sample(cx - 4.0, cz);
        let oben = f.sample(cx, cz + 4.0);
        assert!(rechts[1] > 0.5, "rechts dreht nicht nach +z: {rechts:?}");
        assert!(links[1] < -0.5, "links dreht nicht nach -z: {links:?}");
        assert!(
            oben[0] < -0.5,
            "ueber dem Kern dreht es nicht nach -x: {oben:?}"
        );
        let weit = f.sample(cx + 20.0, cz);
        assert!(
            weit[1] > 0.0 && weit[1] < rechts[1],
            "der Wirbel fiele nicht ab: {weit:?} vs {rechts:?}"
        );
    }

    /// Der Schub sitzt: volle Kraft am Kern, in Fahrtrichtung,
    /// quadratischer Abfall ohne Richtungswechsel — und Feststoff
    /// rührt sich bei beiden Türen nicht, während Randzellen an den
    /// Grundwind geheftet bleiben (pin nach dem Einschuss).
    #[test]
    fn schub_sitzt_feststoff_ruht_rand_heftet() {
        let still = FieldCfg {
            wind: [0.0, 0.0],
            turbulence: 0.0,
            vorticity: 0.0,
            ..cfg(45)
        };
        let mut f = Field::new(still);
        // Kern genau auf einen Zellmittelpunkt (32.25,16.25), damit die
        // volle Kraft am Kern anliegt — an einer Ecke wäre das Maximum
        // durch den Halbzellen-Versatz auf ~2.0 gedeckelt.
        f.add_schub(32.25, 16.25, 3.0, 0.0);
        let kern = f.sample(32.25, 16.25);
        assert!(
            kern[0] > 2.5 && kern[0] <= 3.0,
            "der Kern schiebt schwach: {kern:?}"
        );
        let fern = f.sample(36.25, 16.25);
        assert!(
            fern[0] > 0.0 && fern[0] < kern[0],
            "der Schub fiele nicht ab: {fern:?}"
        );
        assert_eq!(fern[1], 0.0, "der Schub weichte seitlich aus");
        // Feststoff-Festtag: Block mitten in den Einschuss.
        let mut g = Field::new(still);
        g.add_rect(40, 20, 60, 40);
        g.add_wirbel(25.0, 12.0, 6.0);
        g.add_schub(25.0, 12.0, 3.0, -2.0);
        for y in 20..=40 {
            for x in 40..=60 {
                assert_eq!(
                    g.cell_vel(x, y),
                    [0.0, 0.0],
                    "Feststoff ({x},{y}) wurde gestoßen"
                );
            }
        }
        // Randheftung: links und unten bleibt Grundwind (hier Null).
        let (w, h) = g.dims();
        for y in 0..h {
            assert_eq!(
                g.cell_vel(0, y),
                [0.0, 0.0],
                " linker Rand gerissen bei {y}"
            );
            assert_eq!(
                g.cell_vel(w - 1, y),
                [0.0, 0.0],
                "rechter Rand gerissen bei {y}"
            );
        }
    }
}
