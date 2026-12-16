//! Radiance Cascades — weiche 2D-GI als Rechen-Kern (M6, Box 1).
//!
//! Nach Li & Eisemann 2023 (arXiv:2304.10014): mehrere Kaskaden-Level
//! tauschen grobe Raster mit wenigen Richtungen gegen feine Raster mit
//! vielen — zusammen bandbegrenzt aufgelöst wie eine Wavelette. Der
//! Kern ist die CPU-Referenz, gegen die das WGSL-Compute-Pendant Zug
//! um Zug gespiegelt wird (dieselbe Doktrin wie bei Schatten, FSR1 und
//! dem Getrieben-Pfad): identische Konventionen, identische
//! Abtastreihenfolge, damit das GPU-Gate Zug für Zug prüfen kann.
//!
//! Seit M17 Kasten 2 rechnet der Kern in **Fenster-Koordinaten**:
//! [`RcCascades::fenster`] und [`RcCascades::weite`] legen das
//! Weltrechteck um die Kamera fest, [`fenster_fuer`] rastert den Anker
//! flimmerfrei, [`RcCascades::set_fenster`] schiebt die Kaskaden
//! zellgenau mit — das Licht wandert mit, nur die freigelegte Kante
//! wird neu erlesen. Das Standardfenster `[0,0]`·`1.0` ist das alte
//! Vollbild — jede Probe fällt dann bitgenau auf die M6-Koordinaten
//! zurück.
//!
//! Konventionen (mit dem Shader geteilt — Änderung nur beidseitig!):
//! * Level 0 ist die FEINSTE Kaskade (ein Strahlschritt so lang wie
//!   `start_texels` Texel); jedes weitere Level verdoppelt die
//!   Schrittweite. Der letzte Level (ein Gitterpunkt) endet in
//!   Emission + Ambient statt im Himmel — konstant und deterministisch.
//! * Richtung `z` von `n` zeigt auf `θ = 2π·z/n` mit Vektor
//!   `(cos θ, sin θ)` in Normalisiert-Koordinaten: bei 8 Winkeln ist
//!   Index 0 = rechts, 2 = oben (+y), 4 = links, 6 = unten. Die
//!   Vektoren liefert ausschließlich [`direction`] — der GPU-Spiegel
//!   bezieht sie als Tabelle und rechnet nie eigenes cos/sin
//!   (Vendor-Approximationen kippen die Quantisierung, BUG-002).
//! * Der Gitterpunkt `(x, y)` liegt bei `((x+0.5)/g, (y+0.5)/g)`,
//!   Abtastung des groben Levels am Flugziel per [`qidx`] (Rand-Nudge
//!   statt rohem `floor`, Klemmung). Winkelzuordnung `bf = z·n₁/n`
//!   mit linearer Mischung
//!   der zwei Nachbarwinkel des groben Levels — bei Doppelzählung
//!   (der Paper-Fall) trifft der feine Winkel den gleichwinkligen
//!   groben exakt (bf = 2z, Mischungsgewicht 0); bei gleicher Zahl
//!   auf allen Leveln ebenso (bf = z). Mischung springt erst bei
//!   nichtverdoppelnden Verhältnissen an.
//! * Extinktion erster Ordnung über einen Schritt: `T = 1 − α·sl`
//!   (geklemmt), aber sobald der Schritt ≥ 1 Texel misst UND die
//!   midpoint-Deckung ≥ 0.5 ist, gilt `T = 0` — ein überflogenes
//!   undurchsichtiges Texel tilgt die Transmittanz, sonst würde eine
//!   grobe Kaskade durch eine texeldicke Wand hindurchsehen.
//! * Speicher-Layout je Level: `levels[l][((y·g + x)·n + z)]` mit
//!   `g = grid_dim(l)` — der Shader spiegelt dasselbe Zeilenmajor-Bild.

use serde::{Deserialize, Serialize};

/// Umrechnung für 8-Bit-Kanäle.
const U8_MAX: f32 = 255.0;

/// Das Szenenbild: ein RGBA-Bild, dessen Kanäle der Kern liest —
/// rgb = Emission (0..255 → linear 0..1), a = Deckung (0..255 → α).
/// Der GPU-Spiegel lädt dieselben Bytes als Textur; Ursprung ist
/// unten links (y nach oben), damit Kern und Textur dieselbe Achse
/// haben.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RcScene {
    pub width: usize,
    pub height: usize,
    /// RGBA je Pixel, Zeile für Zeile von unten nach oben.
    pub rgba: Vec<[u8; 4]>,
}

impl RcScene {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            rgba: vec![[0; 4]; width * height],
        }
    }

    pub fn set(&mut self, x: usize, y: usize, px: [u8; 4]) {
        self.rgba[y * self.width + x] = px;
    }

    /// Flächiges Rechteck setzen (untere linke Ecke inklusive).
    pub fn fill_rect(&mut self, x0: usize, y0: usize, w: usize, h: usize, px: [u8; 4]) {
        for y in y0..(y0 + h).min(self.height) {
            for x in x0..(x0 + w).min(self.width) {
                self.rgba[y * self.width + x] = px;
            }
        }
    }

    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        self.rgba[y * self.width + x]
    }

    /// Abdeckung am Texel unter Normalisiert-Koordinaten (0..1);
    /// außerhalb 0 (die Welt endet an der Bildkante, kein Himmel).
    pub fn sample_opacity(&self, u: f32, v: f32) -> f32 {
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return 0.0;
        }
        let x = qidx(u * self.width as f32).min(self.width - 1);
        let y = qidx(v * self.height as f32).min(self.height - 1);
        self.at(x, y)[3] as f32 / U8_MAX
    }

    /// Emission (rgb) am Texel unter Normalisiert-Koordinaten,
    /// klemmend; außerhalb 0.
    pub fn sample_emission(&self, u: f32, v: f32) -> [f32; 3] {
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            return [0.0; 3];
        }
        let x = qidx(u * self.width as f32).min(self.width - 1);
        let y = qidx(v * self.height as f32).min(self.height - 1);
        let p = self.at(x, y);
        [
            p[0] as f32 / U8_MAX,
            p[1] as f32 / U8_MAX,
            p[2] as f32 / U8_MAX,
        ]
    }
}

/// Kaskaden-Parameter — Daten, kein Code.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RcConfig {
    /// Strahlschritt von Level 0 in Texeln (Potenz, mindestens 1).
    pub start_texels: usize,
    /// Richtungen je Level, Level 0 (fein) zuerst; die Länge begrenzt
    /// die Levelzahl. Der Paper-Betrieb verdoppelt je Level (8, 16,
    /// 32 …); gleiche Zahlen sind für Gates erlaubt.
    pub angles: Vec<usize>,
    /// Ambient jenseits des letzten Levels (statt Himmel).
    pub ambient: [f32; 3],
}

impl Default for RcConfig {
    /// Paper-Default in Gate-Größe: 4 Texel Start, acht Richtungen mit
    /// Verdopplung, dunkle Welt.
    fn default() -> Self {
        Self {
            start_texels: 4,
            angles: vec![8, 16, 32, 64, 128, 256, 512],
            ambient: [0.0; 3],
        }
    }
}

/// Kantenlänge des Level-0-Schritts in Texeln.
pub fn step_texels(cfg: &RcConfig, l: usize) -> usize {
    cfg.start_texels.max(1) * (1usize << l.min(30))
}

/// Pixelgröße des Levels L in Normalisiert-Koordinaten.
pub fn pixel_size(cfg: &RcConfig, l: usize, max_dim: usize) -> f32 {
    step_texels(cfg, l) as f32 / max_dim.max(1) as f32
}

/// Gitterkantenlänge des Levels L: der Bereich 0..1 wird mit
/// Schrittweite `pixel_size` abgetastet, aufgerundet, bei 1 geklemmt.
pub fn grid_dim(cfg: &RcConfig, max_dim: usize, l: usize) -> usize {
    let step = step_texels(cfg, l).max(1);
    let g = max_dim.div_ceil(step);
    g.max(1).min(max_dim.max(1))
}

/// Strahlvektor `(cos, sin)` der Richtung `z` bei `n` Richtungen —
/// einzige Quelle für den CPU-Kern und den GPU-Spiegel: der Treiber
/// spielt die Werte als Tabelle ein, damit der Shader keine eigenen
/// Transzendenten berechnet. Vendor-eigene `cos`/`sin` (BUG-002)
/// runden um einige ulp anders als Rust — genug, damit eine
/// Index-Quantisierung an einer exakten Ganzzahlgrenze auf die
/// Nachbarzelle springt.
pub fn direction(n: usize, z: usize) -> (f32, f32) {
    let t = std::f32::consts::TAU * z as f32 / n as f32;
    (t.cos(), t.sin())
}

/// Index-Quantisierung mit Rand-Nudge — Paritätsvertrag mit `rc.wgsl`
/// (dort dieselbe Formel). Halbiert man Strahlkoordinaten in
/// Gitter/Texel-Indizes, entscheidet bei exakten Ganzzahlgrenzen
/// sonst ein einzelnes ulp über die Nachbarzelle: GPUs dürfen
/// `mul + add` zu FMAs verschmelzen, und Vendor-Rundung weicht
/// ab (BUG-002). Der Nudge hebt den Wert um 2^-18 seiner
/// Betragsobergrenze — Zweierpotenz, also exakt darstellbar, weder
/// FMA-Kontraktion noch Additions-Rundung können ihn kippen — und
/// grenzt Randfälle eindeutig nach oben ein. Konventionsbruch ist
/// kleiner als 0,004 % einer Zelle; negative Werte saturieren wie
/// bisher auf 0.
pub fn qidx(v: f32) -> usize {
    let nudged = v + v.abs().max(1.0) * (1.0 / 262_144.0); // 2^-18
    nudged.max(0.0) as usize
}

/// Anzahl Kaskaden-Level: so viele, bis der Schritt die längere
/// Bildkante erreicht (letzter Level = ein Punkt); begrenzt durch
/// `cfg.angles.len()`, mindestens 1.
pub fn level_count(cfg: &RcConfig, max_dim: usize) -> usize {
    let md = max_dim.max(1);
    let mut l = 0usize;
    while step_texels(cfg, l) < md && l + 1 < cfg.angles.len() {
        l += 1;
    }
    l + 1
}

/// Fenster-Anker der Kamera: untere linke Ecke eines Fensters der
/// Kantenlänge `weite` um `cam`, gerastert auf die Schrittweite
/// `snap` (nach unten). Mikrobewegung unterhalb einer Schwelle hält
/// das Fenster **bitgleich** — der Stream um die Kamera schimmert
/// nicht, weil jede Fensterlage durch ihre Rasterzahl bestimmt ist.
/// `snap ≤ 0` wählt das exakte follow ohne Raster.
pub fn fenster_fuer(cam: [f32; 2], weite: f32, snap: f32) -> [f32; 2] {
    let ro = [cam[0] - weite * 0.5, cam[1] - weite * 0.5];
    if snap <= 0.0 || snap.is_nan() {
        return ro;
    }
    [(ro[0] / snap).floor() * snap, (ro[1] / snap).floor() * snap]
}

/// Die Kaskaden: je Level ein Quadratgitter `g_l × g_l` mit `n_l`
/// Richtungen. Aktualisiert wird vom grobsten Level abwärts (der
/// grobe Level speist den feinen) — ein Zug pro Iteration; die
/// Wiederholung ist die Konvergenz zum Fixpunkt.
///
/// Das Gitter rechnet in **Fenster-Koordinaten**: [`Self::fenster`]
/// (untere linke Ecke) und [`Self::weite`] (Kantenlänge in
/// Szenen-Norm) legen fest, welches Weltrechteck die Kaskaden
/// abdecken — M17 Kasten 2, der Stream um die Kamera. Die
/// Standardwerte (`[0,0]`, `1.0`) sind das alte Vollbild: die
/// Probe-Rechnung `fenster + k·weite` fällt dann bitgenau auf `k`
/// zurück, alle M6-Tore bleiben unangetastet.
#[derive(Clone, Debug)]
pub struct RcCascades {
    pub cfg: RcConfig,
    pub width: usize,
    pub height: usize,
    /// Längere Bildkante — sie bestimmt Gitter und Schrittweiten.
    pub max_dim: usize,
    /// Untere linke Ecke des Weltfensters in Szenen-Norm.
    pub fenster: [f32; 2],
    /// Kantenlänge des Weltfensters in Szenen-Norm, > 0.
    pub weite: f32,
    /// `levels[l][((y·g_l + x)·n_l + z)]` — Strahlvektor je Gitterpunkt
    /// und Richtung.
    pub levels: Vec<Vec<[f32; 3]>>,
}

impl RcCascades {
    pub fn new(cfg: RcConfig, width: usize, height: usize) -> Self {
        Self::anchored(cfg, width, height, [0.0, 0.0], 1.0)
    }

    /// Kaskaden mit Weltfenster: das Gitter deckt das Rechteck
    /// `fenster .. fenster + weite` der Szenen-Karte ab. Für
    /// Stabilität beim Kamera-Lauf sorgt [`fenster_fuer`] (Raster-Snap).
    pub fn anchored(
        cfg: RcConfig,
        width: usize,
        height: usize,
        fenster: [f32; 2],
        weite: f32,
    ) -> Self {
        assert!(weite > 0.0, "Fensterweite muss positiv sein");
        let max_dim = width.max(height).max(1);
        let n = level_count(&cfg, max_dim);
        let levels = (0..n)
            .map(|l| {
                let g = grid_dim(&cfg, max_dim, l);
                vec![[0.0; 3]; g * g * cfg.angles[l].max(1)]
            })
            .collect();
        Self {
            cfg,
            width,
            height,
            max_dim,
            fenster,
            weite,
            levels,
        }
    }

    /// Fenster neu verankern (Kamera-Lauf): unterscheidet sich die
    /// neue Lage nicht von der alten, ist der Aufruf folgenlos — so
    /// hält [`fenster_fuer`]s Raster den Stream flimmerfrei. Bei
    /// gleicher Weite **schiebt** jedes Level sein Feld um die
    /// ganzzahligen Zellen, die seine eigene Gitterauflösung aus der
    /// Ankerdifferenz liest (`round(Δf·g/weite)`) — das konvergierte
    /// Licht wandert mit, nur die freigelegte Kante startet schwarz
    /// und wird ab dem nächsten Zug neu erlesen. Eine geänderte Weite
    /// hat kein Schiebe-Maß: harte Resynchronisation, alle Kaskaden
    /// leer. Grobe Level runden die Schiebezahl für sich; die
    /// halb-zeelligen Versätze fangen Trapez und Winkel-Mischung.
    pub fn set_fenster(&mut self, fenster: [f32; 2], weite: f32) {
        assert!(weite > 0.0, "Fensterweite muss positiv sein");
        if weite != self.weite {
            // Zoom: Zellgrößen ändern sich — kein erhaltender Schiebeweg.
            self.fenster = fenster;
            self.weite = weite;
            for lv in &mut self.levels {
                for v in lv.iter_mut() {
                    *v = [0.0; 3];
                }
            }
            return;
        }
        if fenster == self.fenster {
            return;
        }
        for l in 0..self.level_count() {
            let g = grid_dim(&self.cfg, self.max_dim, l) as i64;
            let n = self.cfg.angles[l].max(1);
            let dx = ((fenster[0] - self.fenster[0]) * g as f32 / weite).round() as i64;
            let dy = ((fenster[1] - self.fenster[1]) * g as f32 / weite).round() as i64;
            if dx == 0 && dy == 0 {
                continue; // Mikrobewegung unter einer Zelle — Feld bleibt
            }
            let alt = std::mem::replace(
                &mut self.levels[l],
                vec![[0.0; 3]; (g * g * n as i64) as usize],
            );
            let neu = &mut self.levels[l];
            for y in 0..g {
                let qy = y + dy;
                if qy < 0 || qy >= g {
                    continue;
                }
                for x in 0..g {
                    let qx = x + dx;
                    if qx < 0 || qx >= g {
                        continue;
                    }
                    let q = ((qy * g + qx) * n as i64) as usize;
                    let p = ((y * g + x) * n as i64) as usize;
                    neu[p..p + n].copy_from_slice(&alt[q..q + n]);
                }
            }
        }
        self.fenster = fenster;
    }

    pub fn level_count(&self) -> usize {
        self.levels.len()
    }

    /// Strahlvektor am Gitterpunkt `(gx, gy)` und Richtung `angle` des
    /// Levels `l` — Indizes werden geklemmt wie im Shader.
    pub fn sample(&self, l: usize, gx: usize, gy: usize, angle: usize) -> [f32; 3] {
        let g = grid_dim(&self.cfg, self.max_dim, l);
        let n = self.cfg.angles[l].max(1);
        let x = gx.min(g - 1);
        let y = gy.min(g - 1);
        let z = angle.min(n - 1);
        self.levels[l][(y * g + x) * n + z]
    }

    /// Ein Zug: alle Level vom grobsten abwärts (grob speist fein).
    pub fn update(&mut self, scene: &RcScene) {
        for l in (0..self.level_count()).rev() {
            self.update_level(scene, l);
        }
    }

    /// Die Kaskaden zu Ende rechen: `iterations` Züge; der Fixpunkt
    /// ist die Antwort.
    pub fn run(&mut self, scene: &RcScene, iterations: usize) {
        for _ in 0..iterations {
            self.update(scene);
        }
    }

    fn update_level(&mut self, scene: &RcScene, l: usize) {
        let g = grid_dim(&self.cfg, self.max_dim, l);
        let n = self.cfg.angles[l].max(1);
        let s = pixel_size(&self.cfg, l, self.max_dim);
        let sl = step_texels(&self.cfg, l) as f32;
        // Weltfenster-Map: Fenster-Koordinate k → Szene k·weite +
        // fenster. Bei weite = 1, fenster = 0 fällt jede Probe bitgenau
        // auf k zurück (Multiplikation mit 1, Addition von 0) — die
        // M6-Tore bleiben unberührt. `slw` ist die Schrittlänge in
        // Szenen-Texeln: gezoomt (weite < 1) fliegt ein Kaskadenschritt
        // weniger Texel weit.
        let ox = self.fenster[0];
        let oy = self.fenster[1];
        let ws = self.weite;
        let slw = sl * ws;
        let last = l + 1 == self.level_count();
        let amb = self.cfg.ambient;
        let cap = 2.0 * self.max_dim as f32;
        // guard: Obergrenze gegen Ausreißer, keine Physik — der
        // längste Weg durchs Bild ist die Diagonale < 2·max_dim.
        for z in 0..n {
            let (dx, dy) = direction(n, z);
            for y in 0..g {
                let gy = (y as f32 + 0.5) * s;
                for x in 0..g {
                    let gx = (x as f32 + 0.5) * s;
                    let e0 = scene.sample_emission(ox + gx * ws, oy + gy * ws);
                    let new = if last {
                        // Ende der Kaskade: nur Emission + Ambient.
                        [e0[0] + amb[0], e0[1] + amb[1], e0[2] + amb[2]]
                    } else {
                        let mx = gx + 0.5 * s * dx;
                        let my = gy + 0.5 * s * dy;
                        let am = scene.sample_opacity(ox + mx * ws, oy + my * ws);
                        let em = scene.sample_emission(ox + mx * ws, oy + my * ws);
                        // Extinktion erster Ordnung; ein voller
                        // Texel-Schritt durch undurchsichtige Mitte
                        // tilgt die Transmittanz komplett.
                        let mut tau = 1.0 - am * slw;
                        if slw >= 1.0 && am >= 0.5 {
                            tau = 0.0;
                        }
                        let t0 = tau.max(0.0);
                        // Das Flugziel liegt im groberen Level:
                        // Gitterindex per floor(ziel·g₁), Winkel
                        // `bf = z·n₁/n`, Mischung der Nachbarn.
                        let g1 = grid_dim(&self.cfg, self.max_dim, l + 1);
                        let n1 = self.cfg.angles[l + 1].max(1);
                        let nx = gx + s * dx;
                        let ny = gy + s * dy;
                        let fx = qidx(nx * g1 as f32).min(g1 - 1);
                        let fy = qidx(ny * g1 as f32).min(g1 - 1);
                        // bf < n1 immer (z < n); die Klemmung ist
                        // nur Schutz gegen Rundung.
                        let bf =
                            ((z as f32 * n1 as f32 / n as f32).min(n1 as f32 - 0.001)).max(0.0);
                        let b0 = bf as usize % n1;
                        let f = bf - bf.floor();
                        let b1 = (b0 + 1) % n1;
                        let base = (fy * g1 + fx) * n1;
                        let lv = &self.levels[l + 1];
                        let v0 = lv[base + b0];
                        let v1 = lv[base + b1];
                        let mut out = [0.0f32; 3];
                        for k in 0..3 {
                            let coarse = v0[k] + (v1[k] - v0[k]) * f;
                            out[k] = 0.5 * sl * (e0[k] + em[k]) + t0 * coarse;
                            out[k] = out[k].clamp(0.0, cap);
                        }
                        out
                    };
                    self.levels[l][(y * g + x) * n + z] = new;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gate-Konfiguration: acht Richtungen auf allen Leveln (keine
    /// Verdopplung) — bei `bf = z·n₁/n` trifft jeder Winkel exakt
    /// seinen Gegenstück-Winkel im groben Level, und die Fixpunkte
    /// sind von Hand nachrechenbar.
    fn cfg(start: usize, n_levels: usize) -> RcConfig {
        RcConfig {
            start_texels: start,
            angles: vec![8; n_levels],
            ambient: [0.0; 3],
        }
    }

    #[test]
    fn leere_welt_bleibt_dunkel() {
        let scene = RcScene::new(64, 64);
        let mut rc = RcCascades::new(cfg(4, 8), 64, 64);
        rc.run(&scene, 10);
        for (l, lev) in rc.levels.iter().enumerate() {
            for v in lev {
                assert!(v.iter().all(|c| c.is_finite()), "Level {l} NaN");
                assert!(
                    v.iter().all(|c| *c == 0.0),
                    "Energie aus dem Nichts in Level {l}: {v:?}"
                );
            }
        }
    }

    #[test]
    fn offener_emitter_trifft_den_von_hand_rechenbaren_fixpunkt() {
        // Volles Bild emittert (200/255, 100/255, 50/255), Deckung 0
        // überall: kein Flug wird je gedämpft (T = 1). Der Fixpunkt
        // summiert die Trapezbeiträge je Level; der Endlevel (ein
        // Gitterpunkt) ist nur Emission:
        //   L₄ = e; L₃ = 32e + e; L₂ = 16e + L₃; L₁ = 8e + L₂;
        //   L₀ = 4e + L₁  ⇒  L₀ = (4 + 8 + 16 + 32 + 1)·e = 61·e
        // Nach genau einem Zug grob→fein konvergiert (der grobe Level
        // speist den feinen im selben Durchlauf) — der Test prüft
        // Iterations-Treue UND Einheiten.
        let mut scene = RcScene::new(64, 64);
        scene.fill_rect(0, 0, 64, 64, [200, 100, 50, 0]);
        let c = cfg(4, 8);
        assert_eq!(level_count(&c, 64), 5); // Schritte 4..32, Endlevel 64
        let mut rc = RcCascades::new(c, 64, 64);
        rc.run(&scene, 1);
        let one = rc.sample(0, 4, 4, 3);
        rc.run(&scene, 9);
        let ten = rc.sample(0, 4, 4, 3);
        let e = 200.0 / U8_MAX;
        let want = 61.0 * e;
        assert!(
            (one[0] - want).abs() < 1e-4 && (ten[0] - want).abs() < 1e-4,
            "Fixpunkt verfehlt: nach 1 Zug {one:?}, nach 10 {ten:?}, erwartet {want}"
        );
        assert!(ten[1] < ten[0] && ten[2] < ten[1], "Kanäle gekippt {ten:?}");
    }

    #[test]
    fn deckplatte_schattet_ab_und_der_schlitz_laesst_licht_durch() {
        // Himmel (Emission 1, Deckung 0) ab Texel y 34; darunter
        // Schwarze; dazwischen eine undurchsichtige Deckplatte y 32..33
        // mit Schlitz bei x 24..39. Der Schlitz ist zwei Level-1-Zellen
        // breit, damit der grobe Level (Zellmittelpunkte bei Texel 28
        // und 36) tatsächlich offen durchsieht.
        let mut scene = RcScene::new(64, 64);
        scene.fill_rect(0, 34, 64, 30, [255, 255, 255, 0]);
        scene.fill_rect(0, 32, 64, 2, [0, 0, 0, 255]);
        scene.fill_rect(24, 32, 16, 2, [0, 0, 0, 0]);
        let mut rc = RcCascades::new(cfg(4, 8), 64, 64);
        rc.run(&scene, 12);
        // Level-0-Gitter: g = 16, Punktmitte bei (i+0.5)/16 → Texel
        // i·4+2. Spalte x=2 → Texel 10, Spalte x=8 → Texel 34;
        // Reihe y=6 → Texel 26 (unter der Platte).
        let z_up = 2; // θ = 90° → +y
                      // Punkt links vom Schlitz (Gitter x=2 → Texel 10, Reihe y=6 →
                      // Texel 26): der Level-0-Schritt (4 Texel) sieht die Platte
                      // noch nicht (Mitte fällt auf Texel 28), aber der grobe Level
                      // blockt hart — von Texel 28 mit Schritt 8 liegt die Mitte exakt
                      // auf Texel 32, Spalte 12 = Platte → Deckung 1 → T = 0, und
                      // unterwegs ist nichts emittiert. Der Wert ist exakt 0.
        let dunkel = rc.sample(0, 2, 6, z_up);
        assert!(dunkel[0] < 1e-6, "Deckplatte schattet nicht: {dunkel:?}");
        // Punkt in der Schlitzspalte (Gitter x=8 → Texel 34; der grobe
        // Level liest die Zelle mit Mittelpunkt Texel 36, die im
        // Schlitz x 24..39 offen ist): Licht kommt durch — die Kaskade
        // sammelt den offenen Weg bis in den Himmel (Größenordnung
        // dreißig, nicht null).
        let hell = rc.sample(0, 8, 6, z_up);
        assert!(hell[0] > 1.0, "Schlitz lässt kein Licht: {hell:?}");
        // Der Kontrast durch die Platte muss deutlich sein (die
        // Gate-Konfiguration mittelt Richtungen, also Genüge statt
        // Schärfe — aber der Blocker muss dominieren).
        assert!(
            dunkel[0] * 10.0 < hell[0],
            "Plattenkontrast zu schwach: dunkel {dunkel:?}, hell {hell:?}"
        );
    }

    #[test]
    fn dichte_welt_klemmt_ohne_auszubrechen() {
        // Überall weiße Emission UND volle Deckung: jeder Schritt wird
        // auf T = 0 gedeckelt, die Werte bleiben in der Guard-Schranke.
        let mut scene = RcScene::new(32, 32);
        scene.fill_rect(0, 0, 32, 32, [255, 255, 255, 255]);
        let c = cfg(2, 6);
        let mut rc = RcCascades::new(c.clone(), 32, 32);
        rc.run(&scene, 60);
        let cap = 2.0 * 32.0;
        for lev in &rc.levels {
            for v in lev {
                assert!(
                    v.iter().all(|c| c.is_finite() && *c <= cap),
                    "über Guard-Schranke {cap}: {v:?}"
                );
            }
        }
    }

    #[test]
    fn raster_und_levelzahl_wie_im_shader() {
        let c = cfg(4, 8);
        // max_dim 64, start 4: Schritte 4,8,16,32,64 — bei 64 endet es,
        // also 5 Level; Gitter 16,8,4,2,1 (Endlevel ein Punkt).
        assert_eq!(level_count(&c, 64), 5);
        assert_eq!(grid_dim(&c, 64, 0), 16);
        assert_eq!(grid_dim(&c, 64, 2), 4);
        assert_eq!(grid_dim(&c, 64, 3), 2);
        assert_eq!(grid_dim(&c, 64, 4), 1); // Endlevel: ein Gitterpunkt
        assert_eq!(grid_dim(&c, 63, 3), 2); // aufrunden wie der Shader
                                            // Eine Kante ≤ Startmaß braucht genau einen Level.
        assert_eq!(level_count(&cfg(8, 4), 8), 1);
        // Nicht-Potenz-Kante: 60/32 → g = 2 (aufgerundet).
        assert_eq!(grid_dim(&c, 60, 3), 2);
    }

    #[test]
    fn winkelzuordnung_trifft_bei_dopplung_und_gleichzahl_exakt() {
        // Kern-Formel bf = z·n₁/n: Paper-Fall (n₁ = 2n) → bf = 2z,
        // der gleichwinklige grobe Strahl wird 1:1 gelesen.
        for z in 0..8usize {
            let bf = z as f32 * 16.0 / 8.0;
            assert_eq!(bf as usize % 16, 2 * z);
            assert_eq!(bf - bf.floor(), 0.0);
        }
        // Gate-Fall (n₁ = n) → bf = z, ebenso exakt — deshalb ist die
        // Verdeckung im Deckplatten-Test hart und der Fixpunkt im
        // Emitter-Test richtungsunabhängig exakt.
        for z in 0..8usize {
            let bf = z as f32 * 8.0 / 8.0;
            assert_eq!(bf as usize % 8, z);
            assert_eq!(bf - bf.floor(), 0.0);
        }
    }

    #[test]
    fn anker_rastert_mikrobewegung_bitgleich() {
        // Snap auf 1/16 (64er-Bild eine Level-0-Zelle): zwei Kameras
        // innerhalb derselben Schwelle teilen sich bitgenau dasselbe
        // Fenster — der Stream schimmert nicht. Über eine Schwelle
        // geschoben, wandert das Fenster exakt eine Schwelle weiter.
        let a = fenster_fuer([0.40, 0.70], 0.25, 1.0 / 16.0);
        let b = fenster_fuer([0.42, 0.71], 0.25, 1.0 / 16.0);
        assert_eq!(a, b);
        let c = fenster_fuer([0.45, 0.70], 0.25, 1.0 / 16.0);
        assert!((c[0] - a[0] - 1.0 / 16.0).abs() < 1e-6);
        assert_eq!(c[1], a[1]);
        // Snap 0 heißt exakt folgen.
        assert_eq!(
            fenster_fuer([0.41, 0.71], 0.25, 0.0),
            [0.41 - 0.125, 0.71 - 0.125]
        );
    }

    #[test]
    fn gleiche_welt_andere_kamera_bitgenau() {
        // Der Streaming-Satz: in einer Schwarzhintergrund-Welt sitzt
        // jede Kaskaden-Antwort bitgleich, wenn Szene und Fenster
        // gemeinsam um 16 Texel wandern — die Welt bewegt sich nicht
        // mit der Kamera. (Schwarz außen ist Doktrin: Proben jenseits
        // der Szenekante lesen 0; mit leuchtendem Himmel gälte die
        // Identität nur fern aller Kanten.)
        let mut a = RcScene::new(64, 64);
        a.fill_rect(20, 20, 12, 12, [255, 255, 255, 0]);
        let mut b = RcScene::new(64, 64);
        b.fill_rect(36, 36, 12, 12, [255, 255, 255, 0]);
        let mut voll = RcCascades::new(cfg(4, 8), 64, 64);
        voll.run(&a, 12);
        let mut ank = RcCascades::anchored(cfg(4, 8), 64, 64, [0.25, 0.25], 1.0);
        ank.run(&b, 12);
        assert_eq!(
            ank.levels, voll.levels,
            "Anker-Lauf != Vollbild derselben Welt"
        );
    }

    #[test]
    fn fenster_ist_blick_nicht_mauer() {
        // Das Fenster dichtet den Blick nicht ab: Die Kaskade quantisiert
        // Strahlen auf mitgerechnete Grobzellen bis zur Fensterkante —
        // aber die Tastrechnung selbst (Mitte und Endsonde eines jeden
        // Schritts) reicht eine halbe Zelle über die Kante in die Welt
        // hinaus. Ein Streifen knapp außerhalb des Fensters muss die
        // Randreihe deshalb nach oben erhellen, innen wie außen schwarz.
        let mut welt = RcScene::new(64, 64);
        welt.fill_rect(0, 32, 16, 2, [255, 255, 255, 0]); // links, knapp über Fenster 0.5
        let mut ank = RcCascades::anchored(cfg(4, 8), 64, 64, [0.0, 0.0], 0.5);
        ank.run(&welt, 12);
        // Randreihe 15 (Fenster-Koordinate ~1.0): Ende des halben
        // Mittelschritts liegt auf Texel 32 — links hell, rechts dunkel.
        let z_up = 2;
        assert!(
            ank.sample(0, 7, 15, z_up)[0] > 0.001,
            "Streifen jenseits der Fensterkante unsichtbar"
        );
        assert!(
            ank.sample(0, 14, 15, z_up)[0] < 1e-6,
            "Energie aus schwarzer Welt: {:?}",
            ank.sample(0, 14, 15, z_up)
        );
    }

    #[test]
    fn snap_haelt_den_stream_flimmerfrei() {
        // Zwei Kameras innerhalb einer Snap-Schwelle verankern
        // dasselbe Fenster — ihre Kaskadenfelder sind byteidentisch.
        // Die Kamera über der Schwelle sieht dieselbe Welt, aber
        // verschoben gerastert — ein anderes Feld.
        let mut welt = RcScene::new(64, 64);
        welt.fill_rect(20, 20, 12, 12, [255, 255, 255, 0]);
        let w1 = fenster_fuer([0.40, 0.42], 0.25, 1.0 / 16.0);
        let w2 = fenster_fuer([0.42, 0.43], 0.25, 1.0 / 16.0);
        assert_eq!(w1, w2, "Snap-Kammern verschieden");
        let w3 = fenster_fuer([0.47, 0.42], 0.25, 1.0 / 16.0);
        assert_ne!(w1, w3, "SchwellenSprung ohne Fensterwechsel");
        let mut rc1 = RcCascades::anchored(cfg(4, 8), 64, 64, w1, 0.25);
        rc1.run(&welt, 8);
        let mut rc2 = RcCascades::anchored(cfg(4, 8), 64, 64, w2, 0.25);
        rc2.run(&welt, 8);
        assert_eq!(rc1.levels, rc2.levels, "Snap ließe den Stream schimmern");
        assert!(
            rc1.levels
                .iter()
                .flatten()
                .any(|v| v.iter().any(|c| *c > 0.0)),
            "Fenster enthält den Emitter nicht — Test taugt nichts"
        );
        let mut rc3 = RcCascades::anchored(cfg(4, 8), 64, 64, w3, 0.25);
        rc3.run(&welt, 8);
        assert_ne!(
            rc1.levels, rc3.levels,
            "verschiedene Fenster, gleiches Feld?"
        );
    }

    #[test]
    fn schiebe_gilt_zellgenau_und_frischt_kanten_auf() {
        // Fenster-Sprung bei gleicher Weite: jedes Level schiebt sein
        // Feld um die Zellen, die seine Auflösung aus der
        // Ankerdifferenz liest, und nur die freigelegte Kante
        // startet schwarz.
        let mut welt = RcScene::new(64, 64);
        welt.fill_rect(20, 20, 12, 12, [255, 255, 255, 0]);
        let mut rc = RcCascades::anchored(cfg(4, 8), 64, 64, [0.0, 0.0], 0.5);
        rc.run(&welt, 5);
        let alt = rc.levels.clone();
        // 3/32 = drei Level-0-Zellen (weite/g0 = 1/32): die Level
        // [16,8,4,2,1] lesen daraus Schiebezahl [3,2,1,0,0].
        rc.set_fenster([0.09375, 0.0], 0.5);
        assert_eq!(rc.fenster, [0.09375, 0.0]);
        let (g0, n) = (16usize, 8usize);
        for y in 0..g0 {
            for x in 0..g0 {
                let p = (y * g0 + x) * n;
                if x + 3 < g0 {
                    assert_eq!(rc.levels[0][p..p + n], alt[0][p + 3 * n..p + 4 * n]);
                } else {
                    assert_eq!(rc.levels[0][p..p + n], [[0.0; 3]; 8], "Kante nicht frisch");
                }
            }
        }
        // Level 1 (g=8) schob zwei Zellen: Kolonne 6 ist die erste freie.
        let g1 = 8usize;
        for y in 0..g1 {
            assert_eq!(
                rc.levels[1][(y * g1) * n..(y * g1 + 1) * n],
                alt[1][(y * g1 + 2) * n..(y * g1 + 3) * n]
            );
            assert_eq!(
                rc.levels[1][(y * g1 + 6) * n..(y * g1 + 7) * n],
                [[0.0; 3]; 8]
            );
        }
        // Level 3 und 4 rundeten auf 0 — ihre Felder bleiben bitgleich.
        assert_eq!(rc.levels[3], alt[3], "mikroverschobenes Level angefasst");
        assert_eq!(rc.levels[4], alt[4]);
    }

    #[test]
    fn schiebe_unterhalb_einer_zelle_bewegt_nichts() {
        // Mikrobewegung unter einer Zelle aller Level: der Anker
        // wandert, das Feld bleibt bitgleich — kein Flimmern, kein
        // Resync.
        let mut welt = RcScene::new(64, 64);
        welt.fill_rect(20, 20, 12, 12, [255, 255, 255, 0]);
        let mut rc = RcCascades::anchored(cfg(4, 8), 64, 64, [0.0, 0.0], 0.5);
        rc.run(&welt, 5);
        let alt = rc.levels.clone();
        rc.set_fenster([1.0 / 1024.0, 0.0], 0.5);
        assert_eq!(rc.fenster, [1.0 / 1024.0, 0.0]);
        assert_eq!(
            rc.levels, alt,
            "Unter-Zell-Bewegung durfte das Feld nicht anfassen"
        );
    }

    #[test]
    fn zoom_resync_leert_die_kaskaden() {
        // Andere Weite, anderes Zellmaß — Schieben hätte kein Maß:
        // harte Resynchronisation, Licht muss vorher da gewesen sein.
        let mut welt = RcScene::new(64, 64);
        welt.fill_rect(20, 20, 12, 12, [255, 255, 255, 0]);
        let mut rc = RcCascades::anchored(cfg(4, 8), 64, 64, [0.25, 0.25], 0.5);
        rc.run(&welt, 6);
        assert!(
            rc.levels
                .iter()
                .flatten()
                .any(|v| v.iter().any(|c| *c > 0.0)),
            "vor dem Zoom lag kein Licht im Feld"
        );
        rc.set_fenster([0.25, 0.25], 0.25);
        assert_eq!(rc.weite, 0.25);
        assert!(
            rc.levels
                .iter()
                .flatten()
                .all(|v| v.iter().all(|c| *c == 0.0)),
            "Zoom ließ alte Kaskaden stehen"
        );
    }

    #[test]
    fn geschobenes_feld_holt_den_fixpunkt_wieder_ein() {
        // Dieselbe Welt, zweimal konvergiert: einmal frisch auf dem
        // Zielanker, einmal auf dem Anker davor und mit Schiebezug
        // rübergezogen. Beide müssen auf demselben Fixpunkt landen —
        // wer Zellzahlen falsch herum schiebt, läuft sichtbar davon.
        let mut welt = RcScene::new(64, 64);
        welt.fill_rect(0, 34, 64, 30, [255, 255, 255, 0]); // Himmel
        welt.fill_rect(10, 30, 30, 2, [0, 0, 0, 255]); // Deckplatte
        let w_alt = [0.05, 0.1];
        let w_neu = [0.05 + 0.09375, 0.1];
        let mut frisch = RcCascades::anchored(cfg(4, 8), 64, 64, w_neu, 0.5);
        frisch.run(&welt, 80);
        let mut rc = RcCascades::anchored(cfg(4, 8), 64, 64, w_alt, 0.5);
        rc.run(&welt, 40);
        rc.set_fenster(w_neu, 0.5);
        rc.run(&welt, 80);
        let mut hell = false;
        for (l, (a, b)) in frisch.levels.iter().zip(&rc.levels).enumerate() {
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                hell |= x[0] > 1.0;
                for k in 0..3 {
                    assert!(
                        (x[k] - y[k]).abs() <= 1e-3 + 1e-5 * x[k].abs().max(y[k].abs()),
                        "Level {l} Tap {i} Kanal {k}: frisch {x:?} geschoben {y:?}"
                    );
                }
            }
        }
        assert!(hell, "ohne Licht im Ziel wäre der Vergleich vakuös");
    }
}
