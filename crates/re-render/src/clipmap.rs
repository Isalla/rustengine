//! Globaler SDF-Clipmap + Oberflächen-Puffer (M6, Box 3).
//!
//! Die Lumen-Straße hat zwei Bausteine schon: das Maschenfeld
//! [`crate::meshdf`] (baken) und den Hardware-Zweig (`re-native`).
//! Was fehlt, ist die WELT-Abstraktion: ein hierarchisches Distanzfeld
//! um den Betrachter, das fernen Detail zu groben Voxeln zusammenfasst,
//! und ein Puffer, der die eingefärbte Oberfläche (Radiance-Cache)
//! vorhält, damit Konsumenten nicht jedes Mal neu sammeln müssen.
//!
//! Kernvertrag (mit `re-wgpu/clipmap.wgsl` gespiegelt — Änderung nur
//! beidseitig!):
//! * Kaskade: `levels` Level, Kantlänge `res` (Potenz 2) je Level,
//!   Voxelkante `voxel0 · 2^l` (Potenz — Division/Produkt bleiben
//!   exakt). Fußabdruck = Würfel um `anchor` mit Kante `res · v_l`.
//! * `anchor` ist auf ein Vielfaches von `voxel0` quantisiert
//!   ([`quantize_anchor`]); Texturel-Adressierung ist TOROIDAL
//!   ([`Clipmap::texel_of`]) — verankert man um ein ganzzahliges
//!   Voxel weiter, wandert der Inhalt ringweise mit, ohne Kopie.
//! * Komposition: je Texturel-Mittelpunkt die konservative
//!   Mindest-Distanz ALLER Quellen (`MeshDF::distance`, verschoben um
//!   `at`); bei Gleichstand gewinnt die kleinere Quellennummer
//!   (strikt-kleiner-Vergleich in Reihenfolge). Die Quellen-Distanzen
//!   sind bitgenau hardwareunabhängig (Mesh-DF-Tor), `min`/Vergleich
//!   sind exakt — das kompostierte Feld ist BIT für BIT gleich.
//! * Index-Quantisierung läuft über [`crate::gi::qidx`] (Rand-Nudge,
//!   FMA-fest) — dieselbe Lehre wie BUG-002.
//! * Oberflächen-Puffer: Sonden = Level-0-Texturel mit Feldwert ≤
//!   `voxel0` (hautnah), Zeilenmajor, gekappt auf `probe_cap`. Ihre
//!   Richtungsvektoren kommen aus [`crate::sdf::hemi_dir`] und wandern
//!   als DATUM mit (Sonde → GPU); der Shader sammelt nur noch.
//!   Marsch: Kugelverfolgung im Level-0-Feld, Schritt `max(d, v0/2)`,
//!   Treffer bei `d ≤ v0/2`, Ausstieg nach `GATHER_STEPS` oder über
//!   `gather_max` → Himmel; Ein- bounce: Treffer liefert
//!   Quellen-Emission. `gather_max` hält den Strahl tief im
//!   Fußabdruck (Randabsicherung siehe [`bake_cache`]) — das Feld
//!   jenseits ist Sache der gröberen Level und späterer Konsumenten.
//!
//! Alles `f32` mit festgelegter Reihenfolge; das Parity-Tor
//! (`re-wgpu/tests/clipmap.rs`) vergleicht das Feld bitgenau und die
//! gesammelten Radianzen Zug-für-Zug.

use serde::{Deserialize, Serialize};

use crate::gi::qidx;
use crate::meshdf::{MeshDF, MDF_START, V3};
use crate::sdf::hemi_dir;

/// Kein Treffer / keine Quelle — Kernvertrag mit `clipmap.wgsl`.
pub const NO_SRC: u32 = u32::MAX;

/// Kaskaden-Geometrie. Alle Maßnahmen sind Zweierpotenzen, damit
/// Voxelteilung und -skalierung auf beiden Seiten exakt bleiben.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClipCfg {
    /// Kaskadentiefe, 1..=8.
    pub levels: u32,
    /// Texturel-Kantlänge je Level (Potenz 2, 8..=256).
    pub res: u32,
    /// Voxelkante des feinsten Levels (Potenz 2, > 0).
    pub voxel0: f32,
}

impl ClipCfg {
    /// Kernvertrag — der Treiber und das Tor bauen nur mit diesen
    /// Maßen; Verstöße sind Backfehler, keine Laufzeitdramatik.
    pub fn check(&self) {
        assert!((1..=8).contains(&self.levels), "clipmap: Levelzahl");
        assert!(
            self.res.is_power_of_two() && (8..=256).contains(&self.res),
            "clipmap: res muss Potenz 2 in 8..=256 sein"
        );
        assert!(
            self.voxel0 > 0.0 && self.voxel0.log2().fract() == 0.0,
            "clipmap: voxel0 muss Zweierpotenz sein"
        );
    }
}

impl Default for ClipCfg {
    /// Gate-Default: drei Level à 32 Voxel, feinstes Voxel 1 Einheit.
    fn default() -> Self {
        Self {
            levels: 3,
            res: 32,
            voxel0: 1.0,
        }
    }
}

/// Eine gebackene Masche als Weltquelle: Verschiebung + Emission.
/// Rotation ist für diese Box bewusst noch nicht vorgesehen — die
/// Sources leben in ihrer Back-Raumlage, verschoben um `at`.
#[derive(Clone, Copy, Debug)]
pub struct ClipSource<'a> {
    pub df: &'a MeshDF,
    pub at: V3,
    pub emis: V3,
}

/// Weltposition auf ein Vielfaches von `voxel0` quantisieren.
/// Division und Multiplikation mit Zweierpotenzen sind exakt;
/// `floor` ist exakt — dieselben Bits auf jeder Seite, die den
/// Anker aus derselben Kamera computes.
pub fn quantize_anchor(cam: V3, voxel0: f32) -> V3 {
    [0, 1, 2].map(|k| (cam[k] / voxel0).floor() * voxel0)
}

/// Das kompostierte Feld. `dist[l]` und `ids[l]` teilen das
/// Zeilenmajor-Layout `((z·res + y)·res + x)`.
#[derive(Clone, Debug)]
pub struct Clipmap {
    pub cfg: ClipCfg,
    pub anchor: V3,
    pub dist: Vec<Vec<f32>>,
    pub ids: Vec<Vec<u32>>,
}

impl Clipmap {
    /// Voxelkante von Level `l` — exakt (Zweierpotenz-Produkt).
    pub fn voxel(&self, l: u32) -> f32 {
        self.cfg.voxel0 * (1u32 << l.min(30)) as f32
    }

    /// Toroidales Texturel von `p` auf Level `l`: Rohkoordinaten
    /// `(p − anchor)/v + res/2`, Quantisierung per [`qidx`], Modulo
    /// `res`. Anker-Schritte ganzer Voxel verschieben nur das Rohr.
    pub fn texel_of(&self, p: V3, l: u32) -> [u32; 3] {
        let cfg = &self.cfg;
        let v = self.voxel(l);
        let half = cfg.res as f32 * 0.5;
        let res = cfg.res;
        [0, 1, 2].map(|k| qidx((p[k] - self.anchor[k]) / v + half) as u32 % res)
    }

    /// Deckt Level `l` die Weltposition? Randkonvention:
    /// Roh ∈ [−halbe Kante, halbe Kante) — der Rand selbst gehört
    /// schon zum Nachbar-Voxel des nächsten Umlaufs.
    pub fn covers(&self, p: V3, l: u32) -> bool {
        let v = self.voxel(l);
        let half = self.cfg.res as f32 * 0.5;
        (0..3).all(|k| {
            let raw = (p[k] - self.anchor[k]) / v;
            raw >= -half && raw < half
        })
    }

    /// Nächste (feinste) Level-Abfrage, die `p` deckt; außerhalb des
    /// gröbsten Fußabdrucks ohne Wissen: `(MDF_START, NO_SRC)`.
    pub fn sample(&self, p: V3) -> (f32, u32) {
        for l in 0..self.cfg.levels {
            if self.covers(p, l) {
                let t = self.texel_of(p, l);
                let i = (t[2] as usize * self.cfg.res as usize + t[1] as usize)
                    * self.cfg.res as usize
                    + t[0] as usize;
                return (self.dist[l as usize][i], self.ids[l as usize][i]);
            }
        }
        (MDF_START, NO_SRC)
    }

    /// Das Weltfeld um den Anker bauen: je Level je Texturel-Mittelpunkt
    /// die Mindest-Distanz aller Quellen (Verschiebung `at`),
    /// Gleichstand entscheidet die kleinere Quellennummer.
    pub fn compose(anchor: V3, cfg: ClipCfg, sources: &[ClipSource]) -> Self {
        cfg.check();
        let res = cfg.res as usize;
        let half = cfg.res as f32 * 0.5;
        let n = res * res * res;
        let mut dist = Vec::with_capacity(cfg.levels as usize);
        let mut ids = Vec::with_capacity(cfg.levels as usize);
        for l in 0..cfg.levels {
            let v = cfg.voxel0 * (1u32 << l.min(30)) as f32;
            let mut dl = vec![MDF_START; n];
            let mut il = vec![NO_SRC; n];
            for z in 0..res {
                for y in 0..res {
                    for x in 0..res {
                        // Mittelpunkt — Produkt exakt (halbe Ganzzahl ×
                        // Zweierpotenz), eine Rundung nur bei der
                        // Addition zum Anker, bitgleich im Spiegel.
                        let p = [
                            anchor[0] + ((x as f32 + 0.5) - half) * v,
                            anchor[1] + ((y as f32 + 0.5) - half) * v,
                            anchor[2] + ((z as f32 + 0.5) - half) * v,
                        ];
                        let mut best = MDF_START;
                        let mut id = NO_SRC;
                        for (si, s) in sources.iter().enumerate() {
                            let q = [p[0] - s.at[0], p[1] - s.at[1], p[2] - s.at[2]];
                            let d = s.df.distance(q);
                            if d < best {
                                best = d;
                                id = si as u32;
                            }
                        }
                        let i = (z * res + y) * res + x;
                        dl[i] = best;
                        il[i] = id;
                    }
                }
            }
            dist.push(dl);
            ids.push(il);
        }
        Self {
            cfg,
            anchor,
            dist,
            ids,
        }
    }
}

/// Sondendichte und Marschgrenzen des Oberflächen-Puffers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CacheCfg {
    /// Hemisphere-Richtungen je Sonde (Potenz 2, 4..=32).
    pub k_dirs: usize,
    /// Höchstzahl Sonden (Auswahl endet beim Erreichen, Zeilenmajor).
    pub probe_cap: usize,
    /// Maximale Marschlänge in Welt-Einheiten.
    pub gather_max: f32,
}

impl Default for CacheCfg {
    fn default() -> Self {
        Self {
            k_dirs: 8,
            probe_cap: 4096,
            gather_max: 8.0,
        }
    }
}

/// Anzahl Marschschritte — Kernvertrag mit `clipmap.wgsl`.
pub const GATHER_STEPS: u32 = 64;

/// Eine Sonde: Ort, Normale (Referenz-Atmosphäre — Datenträger,
/// der Shader rechnet sie nie nach) und ihr Hemisphären-Strahlbundle.
#[derive(Clone, Debug, PartialEq)]
pub struct CacheProbe {
    pub pos: V3,
    pub n: V3,
    pub dirs: Vec<V3>,
    /// Gesammelte Radiance (Ein-Bounce + Himmel), das Sammelergebnis.
    pub rad: V3,
}

/// Sonden aus dem Level-0-Feld lesen: Texturel mit `d ≤ voxel0`
/// (hautan der Fläche), Zeilenmajor, Kappe `probe_cap`. Normale per
/// zentraler Differenz der Level-0-Tastwerte; entartete Gradienten
/// werden `(0,1,0)`. Die Sondenmitte bleibt mit Randabschlag
/// `gather_max + voxel0` innerhalb des Fußabdrucks, damit der Marsch
/// das Level-0-Feld nie verlässt (dokumentierte Kernkonvention).
pub fn cache_probes(cm: &Clipmap, cfg: &CacheCfg) -> Vec<CacheProbe> {
    let res = cm.cfg.res as usize;
    let v0 = cm.cfg.voxel0;
    let margin = cm.cfg.res as f32 * 0.5 * v0 - cfg.gather_max - v0;
    assert!(
        margin >= 0.0,
        "clipmap: gather_max fraeßt den Level-0-Fussabdruck auf"
    );
    let mut out = Vec::new();
    'outer: for z in 0..res {
        for y in 0..res {
            for x in 0..res {
                let i = (z * res + y) * res + x;
                let d = cm.dist[0][i];
                if d > v0 || cm.ids[0][i] == NO_SRC {
                    continue;
                }
                let f = |q: usize| q as f32 + 0.5 - res as f32 * 0.5;
                let pos = [
                    cm.anchor[0] + f(x) * v0,
                    cm.anchor[1] + f(y) * v0,
                    cm.anchor[2] + f(z) * v0,
                ];
                if (0..3).any(|k| (pos[k] - cm.anchor[k]).abs() > margin) {
                    continue;
                }
                // Zentrale Differenz der Level-0-Tastwerte (wrap-identisch
                // zum Spiegel: Nachbar-Texturel, keinsample()).
                let g = [0, 1, 2].map(|k| {
                    let a = nb([x, y, z], k, res, 1);
                    let b = nb([x, y, z], k, res, -1);
                    cm.dist[0][a] - cm.dist[0][b]
                });
                let len = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
                let n = if len > 1e-9 {
                    [g[0] / len, g[1] / len, g[2] / len]
                } else {
                    [0.0, 1.0, 0.0]
                };
                let dirs = (0..cfg.k_dirs as u32)
                    .map(|i| hemi_dir(n, i))
                    .collect::<Vec<_>>();
                out.push(CacheProbe {
                    pos,
                    n,
                    dirs,
                    rad: [0.0; 3],
                });
                if out.len() >= cfg.probe_cap {
                    break 'outer;
                }
            }
        }
    }
    out
}

/// Nachbar-Texturel-Index (wrap) entlang Achse `k` um `d` — dieselbe
/// Ringarithmetik wie der Spiegel-Kernel.
fn nb(t: [usize; 3], k: usize, res: usize, d: isize) -> usize {
    let mut q = t;
    q[k] = ((t[k] as isize + d).rem_euclid(res as isize)) as usize;
    (q[2] * res + q[1]) * res + q[0]
}

/// Sammelzug: schiebt die Sonden durchs Level-0-Feld (Kugelverfolgung,
/// Schritt `max(d, v0/2)`, Treffer bei `d ≤ v0/2`, sonst Himmel nach
/// `max_steps` oder über `gather_max`). Rein aus Komposition +
/// Sonden-Bundle — deterministisch, bitgleich zum Spiegel, wenn das
/// Feld bitgleich ist.
pub fn bake_cache(
    cm: &Clipmap,
    sources: &[ClipSource],
    cfg: &CacheCfg,
    sky: V3,
    probes: &mut [CacheProbe],
) {
    let v0 = cm.cfg.voxel0;
    let thr = v0 * 0.5; // exakt
    let eps = thr;
    let res = cm.cfg.res;
    let half = res as f32 * 0.5;
    let inv_k = 1.0 / cfg.k_dirs as f32; // exakt bei Potenz 2
    for pr in probes {
        let o = [
            pr.pos[0] + pr.n[0] * eps,
            pr.pos[1] + pr.n[1] * eps,
            pr.pos[2] + pr.n[2] * eps,
        ];
        let mut acc = [0.0f32; 3];
        for dir in &pr.dirs {
            let mut t = eps;
            let mut got: Option<u32> = None;
            for _ in 0..GATHER_STEPS {
                let p = [o[0] + dir[0] * t, o[1] + dir[1] * t, o[2] + dir[2] * t];
                let (d, id) = sample_l0(cm, p, res, half);
                if d <= thr {
                    got = Some(id);
                    break;
                }
                t += d.max(thr);
                if t > cfg.gather_max {
                    break;
                }
            }
            match got {
                // NO_SRC kann hier nicht auftreten: d ≤ thr < MDF_START
                // setzt einen Treffer voraus — Schutzbleib für Hohlraum-
                // Kuriositäten (d klein, id leer) ohne Einfluss.
                Some(id) if id != NO_SRC => {
                    let e = sources[id as usize].emis;
                    for k in 0..3 {
                        acc[k] += e[k];
                    }
                }
                _ => {
                    for k in 0..3 {
                        acc[k] += sky[k];
                    }
                }
            }
        }
        pr.rad = [acc[0] * inv_k, acc[1] * inv_k, acc[2] * inv_k];
    }
}

/// Level-0-Nachschlag mit toroidalem Wrap — der Marsch bleibt per
/// Randabschlag im Fußabdruck; außerhalb wäre der Wrap definiert,
/// aber bedeutungslos (dokumentierte Kernkonvention).
fn sample_l0(cm: &Clipmap, p: V3, res: u32, half: f32) -> (f32, u32) {
    let v = cm.cfg.voxel0;
    let t = [0, 1, 2].map(|k| qidx((p[k] - cm.anchor[k]) / v + half) as u32 % res);
    let i = (t[2] as usize * res as usize + t[1] as usize) * res as usize + t[0] as usize;
    (cm.dist[0][i], cm.ids[0][i])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meshdf::{BakeCfg, Tri};

    /// Würfel-Dreieckssuppe (12 Dreiecke) um `c`, Kantenlänge 2·h.
    fn box_soup(c: V3, h: f32, emis: V3) -> Vec<Tri> {
        let mut t = Vec::new();
        let sgn = |i: usize| {
            if i & 1 == 0 {
                -h
            } else {
                h
            }
        };
        // 6 Flächen, je 2 Dreiecke: Achsen 0=x,1=y,2=z.
        for axis in 0..3 {
            for s in 0..2 {
                let mut a = c;
                a[axis] = c[axis] + sgn(s);
                let (u, w) = ((axis + 1) % 3, (axis + 2) % 3);
                let quad = |su: usize, sw: usize| {
                    let mut p = a;
                    p[u] += sgn(su);
                    p[w] += sgn(sw);
                    p
                };
                let p00 = quad(0, 0);
                let p10 = quad(1, 0);
                let p11 = quad(1, 1);
                let p01 = quad(0, 1);
                t.push(Tri::new(p00, p10, p11, emis));
                t.push(Tri::new(p00, p11, p01, emis));
            }
        }
        t
    }

    fn bake(tris: &[Tri]) -> MeshDF {
        MeshDF::bake(tris, BakeCfg::default())
    }

    #[test]
    fn feld_min_und_gleichstand_ordnung() {
        // Zwei Würfel beidseits des Ankers: jeder Abtastpunkt gehört
        // zum nächstgelegenen Texturel-Mittelpunkt (qidx-Nudge), und
        // dort entscheidet die kleinere Distanz, bei Gleichstand die
        // kleinere Quellennummer.
        let df = bake(&box_soup([0.0, 0.0, 0.0], 1.0, [1.0, 0.0, 0.0]));
        let cfg = ClipCfg::default();
        let anchor = quantize_anchor([8.0, 0.0, 0.0], cfg.voxel0);
        let src = [
            ClipSource {
                df: &df,
                at: [-4.0, 0.0, 0.0],
                emis: [1.0, 0.0, 0.0],
            },
            ClipSource {
                df: &df,
                at: [4.0, 0.0, 0.0],
                emis: [0.0, 1.0, 0.0],
            },
        ];
        let cm = Clipmap::compose(anchor, cfg, &src);
        // Abgetastet wird der nächste Texturel-Mittelpunkt (kein
        // Zwischenwert): Der Punkt x=0 liegt zwischen den
        // Mittelpunkten −0.5 und +0.5, das qidx-Nudge schiebt auf
        // +0.5 — dort ist die Wand bei +3 näher (2.5) als die bei
        // −3 (3.5), also gewinnt Quelle 1.
        let (d, id) = cm.sample([0.0, 0.0, 0.0]);
        assert!((d - 2.5).abs() < 1e-3, "Distanz zu +3-Wand: {d}");
        assert_eq!(id, 1, "nächere Quelle muss gewinnen");
        // Gespiegelt bei x=−1: Mittelpunkt −0.5, Wand −3 näher.
        let (dm, idm) = cm.sample([-1.0, 0.0, 0.0]);
        assert!((dm - 2.5).abs() < 1e-3, "Distanz zur −3-Wand: {dm}");
        assert_eq!(idm, 0);
        // Gleichstand: zwei deckungsgleiche Quellen — strikt-kleiner
        // Vergleich in Reihenfolge hält dauerhaft Quelle 0.
        let both = [
            ClipSource {
                df: &df,
                at: [0.0, 0.0, 0.0],
                emis: [1.0, 0.0, 0.0],
            },
            ClipSource {
                df: &df,
                at: [0.0, 0.0, 0.0],
                emis: [0.0, 1.0, 0.0],
            },
        ];
        let cm2 = Clipmap::compose(anchor, cfg, &both);
        let (_, id2) = cm2.sample([0.0, 0.0, 0.0]);
        assert_eq!(id2, 0, "Gleichstand muss die kleinere Quelle sein");
    }

    #[test]
    fn ankerwrap_ist_streamstabil() {
        // Anker ein Voxel weiter → dieselbe Weltposition trifft das
        // ringverschobene Texturel, der Abtastwert bleibt.
        let df = bake(&box_soup([0.0, 0.0, 0.0], 2.0, [0.5, 0.5, 0.5]));
        let cfg = ClipCfg::default();
        let src = [ClipSource {
            df: &df,
            at: [0.0, 0.0, 0.0],
            emis: [1.0, 1.0, 1.0],
        }];
        let a0 = quantize_anchor([0.0, 0.0, 0.0], cfg.voxel0);
        let cm0 = Clipmap::compose(a0, cfg, &src);
        let p = [3.3, -1.2, 0.7];
        let t0 = cm0.texel_of(p, 0);
        // Welt ankern +1 Voxel, Inhalt neu komponieren.
        let a1 = [a0[0] + cfg.voxel0, a0[1], a0[2]];
        let cm1 = Clipmap::compose(a1, cfg, &src);
        let t1 = cm1.texel_of(p, 0);
        assert_eq!(t1[0], (t0[0] + cfg.res - 1) % cfg.res);
        assert_eq!(t1[1], t0[1]);
        assert_eq!(
            cm0.sample(p).0.to_bits(),
            cm1.sample(p).0.to_bits(),
            "Wrap darf die Abtastung nicht ändern"
        );
    }

    #[test]
    fn levelwahl_waehlt_feinste_deckende_stufe() {
        let df = bake(&box_soup([0.0, 0.0, 0.0], 1.0, [0.0, 0.0, 0.0]));
        let cfg = ClipCfg::default();
        let src = [ClipSource {
            df: &df,
            at: [0.0, 0.0, 0.0],
            emis: [0.0, 0.0, 0.0],
        }];
        let cm = Clipmap::compose(quantize_anchor([0.0, 0.0, 0.0], cfg.voxel0), cfg, &src);
        assert!(cm.covers([10.0, 0.0, 0.0], 0));
        assert!(!cm.covers([17.0, 0.0, 0.0], 0));
        assert!(cm.covers([17.0, 0.0, 0.0], 1));
        assert!(cm.covers([40.0, 0.0, 0.0], 2));
        assert!(!cm.covers([70.0, 0.0, 0.0], 2));
        assert_eq!(cm.sample([70.0, 0.0, 0.0]), (MDF_START, NO_SRC));
    }

    #[test]
    fn cache_sonden_treffen_flaeche_und_sammeln_radiance() {
        // Ein Würfel, Emission 1: Sonden sitzen auf den Würfelflächen;
        // nach außen fliegen Richtungen sehen Himmel, nach innen
        // treffen sie sofort (Gegenwand). Beides mischt zu Radiance
        // zwischen 0 und 1.
        let df = bake(&box_soup([0.0, 0.0, 0.0], 2.0, [1.0, 1.0, 1.0]));
        let cfg = ClipCfg::default();
        let src = [ClipSource {
            df: &df,
            at: [0.0, 0.0, 0.0],
            emis: [1.0, 1.0, 1.0],
        }];
        let cm = Clipmap::compose(quantize_anchor([0.0, 0.0, 0.0], cfg.voxel0), cfg, &src);
        let ccfg = CacheCfg::default();
        let mut probes = cache_probes(&cm, &ccfg);
        assert!(!probes.is_empty(), "Würfel muss Sonden liefern");
        assert!(probes.len() <= ccfg.probe_cap);
        bake_cache(&cm, &src, &ccfg, [0.25, 0.25, 0.25], &mut probes);
        let any_lit = probes
            .iter()
            .any(|p| p.rad[0] > 0.0 && p.rad[0] <= 1.0 && p.rad[0].is_finite());
        assert!(any_lit, "Radiance muss in (0,1] fallen");
        // Determinismus: zweiter Lauf, bitgleich.
        let mut again = cache_probes(&cm, &ccfg);
        bake_cache(&cm, &src, &ccfg, [0.25, 0.25, 0.25], &mut again);
        for (a, b) in probes.iter().zip(&again) {
            assert_eq!(a.rad, b.rad, "Sonde nicht deterministisch");
        }
    }
}
