//! Lumen-artige Software-Raytracing-Grundlage (M6, Box 2): Distance-Field-
//! Szene mit Sphere-Tracing als CPU-Referenz — der Kern, gegen den der
//! WGSL-Spiegel `sdf.wgsl` Tap für Tap geprüft wird (dieselbe Doktrin wie
//! bei den Radiance Cascades, Schatten und FSR1).
//!
//! Die Szene ist eine Liste starrer Distance-Field-Primitive (Kugel,
//! achsparalleler Quader, Kapsel, Halbraum-Ebene); der Szenenabstand ist
//! das Minimum über alle Primitive — Distanzfunktionen beliebig
//! transformierter Meshes folgen mit dem Bake-Schritt. Der Suchkern ist
//! klassisches Sphere-Tracing: eine Kugel um den aktuellen Punkt mit
//! Radius |d| ist garantiert luftleer, also darf die Strahlspur um genau
//! d fortschreiten; die Konvergenz ist quadratisch. Der GI-Lauf sammelt
//! pro Oberflächenpunkt eine feste Zahl gleichmäßig verteilter
//! Hemisphärenrichtungen: Treffer liefern die Emission des getroffenen
//! Primitivs, Fehlschläge das Ambient, Selbsttreffer Schwarz.
//!
//! Alle Rechnung läuft in `f32` und folgt einer festgelegten
//! Auswertungsreihenfolge (Punktprodukt geklammert, Normalisierung als
//! Division), damit der GPU-Spiegel Bit für Bit dieselbe Spur laufen
//! kann — dieselbe Regel wie in [`crate::gi`].

/// Ein Punkt im Raum — durchgehend `f32`.
pub type V3 = [f32; 3];

/// Die Primitive-Arten des Kerns; die Nummern sind Speichervertrag mit
/// `sdf.wgsl` (0 Kugel, 1 Quader, 2 Kapsel, 3 Ebene).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SdfKind {
    /// Mittelpunkt `pos`, Radius `radius`.
    Sphere,
    /// Mittelpunkt `pos`, halbe Ausdehnung `ext` (achsparallel).
    Box,
    /// Endpunkte `pos` und `ext`, Radius `radius`.
    Capsule,
    /// Oberflächenpunkt `pos`, nach außen weisende Einheitsnormale `ext`
    /// (der Halbraum hinter der Ebene ist fest).
    Plane,
}

impl SdfKind {
    /// Speicherwert nach `sdf.wgsl`.
    pub fn bits(self) -> f32 {
        match self {
            SdfKind::Sphere => 0.0,
            SdfKind::Box => 1.0,
            SdfKind::Capsule => 2.0,
            SdfKind::Plane => 3.0,
        }
    }
}

/// Ein primitives Distance Field mit Hüllkugel und Eigenemission.
///
/// Die Hüllkugel (`bound_c`, `bound_r`) umschließt das Solid immer; sie
/// dient nur der Frühausleitung im Min-Lauf und verändert das Ergebnis
/// nie. Die Ebene ist unbeschränkt und trägt dafür `BOUND_OPEN` als
/// Hüllradius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfPrim {
    pub kind: SdfKind,
    pub pos: V3,
    pub ext: V3,
    pub radius: f32,
    pub bound_c: V3,
    pub bound_r: f32,
    pub emis: V3,
}

/// Hüllradius einer unbeschränkten Ebene — groß genug, dass die
/// Frühausleitung sie nie überspringt, klein genug für exakte `f32`-
/// Subtraktion. Kernvertrag mit `sdf.wgsl`.
pub const BOUND_OPEN: f32 = 2.0e30;

/// Startwert des Minimums im Min-Lauf (kein `f32::INFINITY`, damit die
/// GPU-Seite denselben endlichen Wert führt). Kernvertrag mit `sdf.wgsl`.
pub const DIST_START: f32 = 1.0e30;

/// Schrittweite des Zentrumsdifferenzen-Gradienten für Flächennormalen.
/// Kernvertrag mit `sdf.wgsl`.
pub const NORMAL_H: f32 = 1.0e-3;

/// Zwei gleiche Gleitkomma-Literals mit fester Deutung: 2π (Winkel der
/// Hemisphärenrichtung) und die Anonymitätsgrenze des Gradienten.
pub const TAU: f32 = std::f32::consts::TAU;
const NORMAL_EPS: f32 = 1.0e-8;

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: V3, s: f32) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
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
fn len(v: V3) -> f32 {
    dot(v, v).sqrt()
}
/// Normalisierung als Division (nicht als Reziprokes-Multiplikation) und
/// Nullschutz — exakt dieselbe Formel wie `norm3` in `sdf.wgsl`.
fn norm(v: V3) -> V3 {
    let l = len(v);
    if l == 0.0 {
        [0.0; 3]
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

impl SdfPrim {
    /// Kugel um `c` mit Radius `r`.
    pub fn sphere(c: V3, r: f32, emis: V3) -> Self {
        Self {
            kind: SdfKind::Sphere,
            pos: c,
            ext: [0.0; 3],
            radius: r,
            bound_c: c,
            bound_r: r,
            emis,
        }
    }
    /// Achsparalleler Quader: Mittelpunkt `c`, halbe Ausdehnung `h`.
    pub fn axis_box(c: V3, h: V3, emis: V3) -> Self {
        Self {
            kind: SdfKind::Box,
            pos: c,
            ext: h,
            radius: 0.0,
            bound_c: c,
            bound_r: len(h),
            emis,
        }
    }
    /// Kapsel von `a` nach `b` mit Radius `r`.
    pub fn capsule(a: V3, b: V3, r: f32, emis: V3) -> Self {
        let mid = scale(add(a, b), 0.5);
        Self {
            kind: SdfKind::Capsule,
            pos: a,
            ext: b,
            radius: r,
            bound_c: mid,
            bound_r: len(sub(b, a)) * 0.5 + r,
            emis,
        }
    }
    /// Halbraum-Ebene durch `p` mit nach außen weisender Einheitsnormaler
    /// `n` (Festlegung: Punkte auf der Gegenseite haben negativen Abstand).
    pub fn plane(p: V3, n: V3, emis: V3) -> Self {
        Self {
            kind: SdfKind::Plane,
            pos: p,
            ext: n,
            radius: 0.0,
            bound_c: [0.0; 3],
            bound_r: BOUND_OPEN,
            emis,
        }
    }

    /// Signierter Abstand zum Solid dieses Primitivs — dieselbe
    /// Auswertungsreihenfolge wie `prim_dist` in `sdf.wgsl`.
    pub fn dist(&self, p: V3) -> f32 {
        match self.kind {
            SdfKind::Sphere => len(sub(p, self.pos)) - self.radius,
            SdfKind::Box => {
                let q = sub(p, self.pos);
                let a = [
                    (q[0]).abs() - self.ext[0],
                    (q[1]).abs() - self.ext[1],
                    (q[2]).abs() - self.ext[2],
                ];
                let mx = a[0].max(a[1].max(a[2])).min(0.0);
                len([a[0].max(0.0), a[1].max(0.0), a[2].max(0.0)]) + mx
            }
            SdfKind::Capsule => {
                let pa = sub(p, self.pos);
                let ba = sub(self.ext, self.pos);
                let h = (dot(pa, ba) / dot(ba, ba)).clamp(0.0, 1.0);
                len(sub(pa, scale(ba, h))) - self.radius
            }
            SdfKind::Plane => dot(sub(p, self.pos), self.ext),
        }
    }
}

/// Die Szene: Primitive in Weltkoordinaten, Abstand ist ihr Minimum.
#[derive(Clone, Debug, Default)]
pub struct SdfScene {
    pub prims: Vec<SdfPrim>,
}

/// Treffer einer Strahlsuche: Laufweite, Primitiv-Index (0-basiert),
/// Oberflächenpunkt, Außen-Normale und Eigenemission.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub t: f32,
    pub prim: u32,
    pub pos: V3,
    pub n: V3,
    pub emis: V3,
}

/// Such-Parameter — identisch auf beiden Seiten des Spiegels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraceCfg {
    /// Treberschwelle: Abstand unter `eps_hit` gilt als Oberflächenkontakt.
    pub eps_hit: f32,
    /// kleinster erlaubter Fortschritt pro Schritt (verhindert Stehenbleiben)
    pub eps_step: f32,
    /// größte Laufweite des Strahls
    pub tmax: f32,
    /// harte Schrittgrenze — damit der Lauf immer endet
    pub max_steps: u32,
}

impl Default for TraceCfg {
    fn default() -> Self {
        Self {
            eps_hit: 1.0e-4,
            eps_step: 1.0e-5,
            tmax: 100.0,
            max_steps: 128,
        }
    }
}

/// Ein Suchstrahl: Ursprung, Richtung und Startlaufweite.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfRay {
    pub ro: V3,
    pub rd: V3,
    pub tmin: f32,
}

impl SdfScene {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn from_prims(prims: Vec<SdfPrim>) -> Self {
        Self { prims }
    }
    pub fn add(&mut self, p: SdfPrim) -> u32 {
        self.prims.push(p);
        (self.prims.len() - 1) as u32
    }

    /// Minimum der Abstandsfolge über alle Primitive plus dessen Index.
    /// Der Index zählt 1-basiert (`0` = kein Primitiv) — direkt der
    /// Speichervertrag mit `sdf.wgsl`. Die Hüllkugel leitet nur ab,
    /// dessen wahrer Abstand den bisherigen Bestwert nicht schlagen kann;
    /// das Ergebnis bleibt das reine Minimum.
    pub fn dist(&self, p: V3) -> (f32, u32) {
        let mut best = DIST_START;
        let mut idx = 0u32;
        for (i, pr) in self.prims.iter().enumerate() {
            let dc = len(sub(p, pr.bound_c));
            if dc - pr.bound_r > best {
                continue;
            }
            let d = pr.dist(p);
            if d < best {
                best = d;
                idx = i as u32 + 1;
            }
        }
        (best, idx)
    }

    /// Flächennormale per Zentrumsdifferenz des Szenenabstands,
    /// normiert — dieselbe Formel wie `sdf_normal` in `sdf.wgsl`.
    pub fn normal(&self, p: V3) -> V3 {
        let h = [NORMAL_H, 0.0, 0.0];
        let v = [[0.0, NORMAL_H, 0.0], [0.0, 0.0, NORMAL_H]];
        let gx = self.dist(add(p, h)).0 - self.dist(sub(p, h)).0;
        let gy = self.dist(add(p, v[0])).0 - self.dist(sub(p, v[0])).0;
        let gz = self.dist(add(p, v[1])).0 - self.dist(sub(p, v[1])).0;
        let g = [gx, gy, gz];
        let l = len(g);
        if l < NORMAL_EPS {
            [0.0, 1.0, 0.0]
        } else {
            [g[0] / l, g[1] / l, g[2] / l]
        }
    }
}

/// Sphere-Tracing: fortgeschritten wird um `max(d, eps_step)`, bis
/// `eps_hit` unterschritten oder `tmax`/`max_steps` erreicht ist. Auf den
/// Treffer wird die Laufweite um den Restabstand korrigiert (`t - d`),
/// damit die Trefferposition auf der Oberfläche liegt. Ende identisch zu
/// `cs_sdf_trace` in `sdf.wgsl`.
///
/// Sonderfall Dielektrikum (M25, Zugvertrag mit dem spaeteren Spiegel):
/// startet der Strahl INSALB eines Korpers (Feldwert unter `-eps_hit`,
/// z.B. eben in Glas gebrochen), darf er den Korper erst verlassen —
/// tief im Innern wird kein Treffer gemeldet, und der Schritt springt
/// auf die Wand (`-d` statt Kriechen bei `eps_step`). Startet der Strahl
/// ausserhalb (jeder bisherige Rufpfad), ist die Rechnung BITGENAU die
/// alte: ausserhalb ist `d >= 0`, `innen` ist falsch, die Paritaet zu
/// `sdf.wgsl` bleibt Tap fuer Tap.
pub fn trace(scene: &SdfScene, ray: &SdfRay, cfg: &TraceCfg) -> Option<Hit> {
    let mut t = ray.tmin;
    let start = add(ray.ro, scale(ray.rd, ray.tmin));
    let innen = scene.dist(start).0 < -cfg.eps_hit;
    for _ in 0..cfg.max_steps {
        let p = add(ray.ro, scale(ray.rd, t));
        let (d, idx) = scene.dist(p);
        if d < cfg.eps_hit && !(innen && d < -cfg.eps_hit) {
            let t2 = t - d;
            let pos = add(ray.ro, scale(ray.rd, t2));
            return Some(Hit {
                t: t2,
                prim: idx.saturating_sub(1),
                pos,
                n: scene.normal(pos),
                emis: scene.prims[idx.saturating_sub(1) as usize].emis,
            });
        }
        t += if innen && d < 0.0 { -d } else { d }.max(cfg.eps_step);
        if t > cfg.tmax {
            break;
        }
    }
    None
}

/// Ein Oberflächenpunkt für den GI-Sammel-Lauf: Position (bereits vom
/// Aufrufer von der Oberfläche abgerückt), Normale und der Primitiv-Index,
/// als dessen eigene Fläche der Punkt gilt (`u32::MAX` = keinem).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GatherPoint {
    pub pos: V3,
    pub n: V3,
    pub self_prim: u32,
}

/// Sammel-Parameter: feste Richtungszahl, Suchkonditionen und Ambient für
/// Fehlschläge. `n_dirs` ist im Tor zweierpotenzig (Division exakt).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GatherCfg {
    pub trace: TraceCfg,
    pub n_dirs: u32,
    pub ambient: V3,
}

impl Default for GatherCfg {
    fn default() -> Self {
        Self {
            trace: TraceCfg::default(),
            n_dirs: 64,
            ambient: [0.0, 0.0, 0.0],
        }
    }
}

/// Radix-2-Radical-Inverse als `f32` in (0,1]: klassischer 32-Bit-Umsatz
/// per Maske-Schiebe-Paare plus Division durch 2^32 (Exponenten-
/// verschiebung, rundungsfrei) — bitidentisch in `sdf.wgsl`.
pub fn radical2(i: u32) -> f32 {
    let mut x = i.wrapping_add(1);
    x = x.rotate_left(16);
    x = ((x & 0x00ff_00ff) << 8) | ((x >> 8) & 0x00ff_00ff);
    x = ((x & 0x0f0f_0f0f) << 4) | ((x >> 4) & 0x0f0f_0f0f);
    x = ((x & 0x3333_3333) << 2) | ((x >> 2) & 0x3333_3333);
    x = ((x & 0x5555_5555) << 1) | ((x >> 1) & 0x5555_5555);
    x as f32 / 4294967296.0
}

/// Radix-3-Radical-Inverse als `f32` in (0,1]: ganzzahlige `%`/`/`-Semantik
/// und Division der Stufe durch 3 — bitidentisch in `sdf.wgsl`.
pub fn radical3(i: u32) -> f32 {
    let mut n = i.wrapping_add(1);
    let mut inv = 1.0 / 3.0;
    let mut r = 0.0;
    loop {
        r += (n % 3) as f32 * inv;
        n /= 3;
        if n == 0 {
            break;
        }
        inv /= 3.0;
    }
    r
}

/// Gleichmäßige Richtung auf der Aufwärts-Hemisphäre um `n` (Schicht
/// `cos θ = ξ1`, Azimut `2π·ξ2`) über eine feste Tangentialbasis —
/// dieselbe Konstruktion und Klammerung wie `hemi_dir` in `sdf.wgsl`.
pub fn hemi_dir(n: V3, i: u32) -> V3 {
    let up = if n[1].abs() >= 0.99 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let tv = norm(cross(up, n));
    let bv = cross(n, tv);
    let z = radical2(i);
    let phi = TAU * radical3(i);
    let s = (1.0 - z * z).max(0.0).sqrt();
    let d1 = add(scale(tv, s * phi.cos()), scale(bv, s * phi.sin()));
    norm(add(d1, scale(n, z)))
}

/// Ein-Bounce-diffuse GI: pro Punkt `n_dirs` Hemisphärenrichtungen suchen,
/// Trefferstrahlung mitteln. Treffer auf dem eigenen Primitiv zählen als
/// Schwarz (die Fläche wirft auf sich selbst zurück; ihr eigenes Licht
/// gehört nicht in die indirekte Einstrahlung); Fehlschläge tragen das
/// Ambient. Ablauf identisch zu `cs_sdf_gather` in `sdf.wgsl`.
pub fn gather(scene: &SdfScene, cfg: &GatherCfg, points: &[GatherPoint]) -> Vec<V3> {
    let nd = cfg.n_dirs.max(1) as f32;
    points
        .iter()
        .map(|pt| {
            let mut acc = [0.0f32; 3];
            for d in 0..cfg.n_dirs {
                let dir = hemi_dir(pt.n, d);
                let mut t = 0.0;
                let mut col = cfg.ambient;
                for _ in 0..cfg.trace.max_steps {
                    let q = add(pt.pos, scale(dir, t));
                    let (dd, idx) = scene.dist(q);
                    if dd < cfg.trace.eps_hit {
                        if idx != 0 && pt.self_prim != u32::MAX && idx == pt.self_prim + 1 {
                            col = [0.0; 3];
                        } else if idx != 0 {
                            col = scene.prims[(idx - 1) as usize].emis;
                        }
                        break;
                    }
                    t += dd.max(cfg.trace.eps_step);
                    if t > cfg.trace.tmax {
                        break;
                    }
                }
                acc = add(acc, col);
            }
            [acc[0] / nd, acc[1] / nd, acc[2] / nd]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLACK: V3 = [0.0; 3];
    const WHITE: V3 = [1.0; 3];

    #[test]
    fn kugel_abstand_exakt() {
        let s = SdfScene::from_prims(vec![SdfPrim::sphere([0.0; 3], 1.0, BLACK)]);
        assert_eq!(s.dist([0.0, 0.0, 2.0]).0, 1.0);
        assert_eq!(s.dist([0.0, 0.0, 0.0]).0, -1.0);
        let (d, idx) = s.dist([0.0, 0.0, 1.5]);
        assert!((d - 0.5).abs() < 1e-6);
        assert_eq!(idx, 1);
    }

    #[test]
    fn quader_abstand_exakt() {
        let s = SdfScene::from_prims(vec![SdfPrim::axis_box([0.0; 3], [1.0; 3], BLACK)]);
        // achsparallel außerhalb: exakt 1
        assert_eq!(s.dist([2.0, 0.0, 0.0]).0, 1.0);
        // Diagonalecke: euklidischer Abstand zur Ecke (1,1,1)
        let ecke = [2.0, 2.0, 2.0];
        let d = s.dist(ecke).0;
        assert!((d - 3.0f32.sqrt()).abs() < 1e-5);
        // mitten im Solid: negativer Innenabstand
        assert_eq!(s.dist([0.0; 3]).0, -1.0);
    }

    #[test]
    fn kapsel_abstand_exakt() {
        let s = SdfScene::from_prims(vec![SdfPrim::capsule(
            [0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0],
            0.5,
            BLACK,
        )]);
        // seitlich von der Achse: 2 - 0.5
        assert!((s.dist([2.0, 0.0, 0.0]).0 - 1.5).abs() < 1e-6);
        // über dem Endkern: Kugel um b
        assert!((s.dist([0.0, 3.0, 0.0]).0 - 1.5).abs() < 1e-6);
        // auf der Achse im Kern: innen
        assert!((s.dist([0.0, 0.0, 0.0]).0 + 0.5).abs() < 1e-6);
    }

    #[test]
    fn ebene_abstand_und_normalenrichtung() {
        let ground = SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], BLACK);
        let s = SdfScene::from_prims(vec![ground]);
        assert_eq!(s.dist([7.0, 2.5, -3.0]).0, 2.5);
        assert_eq!(s.dist([7.0, -2.5, -3.0]).0, -2.5);
        // die Gradientennormale der offenen Halbraumfläche zeigt nach außen
        let n = s.normal([7.0, 0.05, -3.0]);
        assert!((n[1] - 1.0).abs() < 1e-5 && n[0].abs() < 1e-5);
    }

    #[test]
    fn suche_treffer_analytische_kugel() {
        let s = SdfScene::from_prims(vec![SdfPrim::sphere([0.0; 3], 1.0, WHITE)]);
        let hit = trace(
            &s,
            &SdfRay {
                ro: [0.0, 0.0, -5.0],
                rd: [0.0, 0.0, 1.0],
                tmin: 0.0,
            },
            &TraceCfg::default(),
        )
        .expect("Kugel liegt auf dem Weg");
        assert!((hit.t - 4.0).abs() < 2e-3, "t = {}", hit.t);
        assert!((hit.pos[2] + 1.0).abs() < 2e-3);
        assert!((hit.n[2] + 1.0).abs() < 1e-2, "n = {:?}", hit.n);
        assert_eq!(hit.emis, WHITE);
        assert_eq!(hit.prim, 0);
    }

    #[test]
    fn suche_verfehlt_und_trifft_den_naeheren() {
        let s = SdfScene::from_prims(vec![
            SdfPrim::sphere([3.0, 0.0, 5.0], 1.0, BLACK),
            SdfPrim::sphere([-3.0, 0.0, 5.0], 1.0, BLACK),
        ]);
        // parallel daneben: kein Treffer vor tmax
        let miss = trace(
            &s,
            &SdfRay {
                ro: [0.0, 9.0, -5.0],
                rd: [0.0, 0.0, 1.0],
                tmin: 0.0,
            },
            &TraceCfg {
                tmax: 30.0,
                ..Default::default()
            },
        );
        assert!(miss.is_none());
        // zwischen beiden: der nähere Treffer zuerst
        let hit = trace(
            &s,
            &SdfRay {
                ro: [2.4, 0.0, -5.0],
                rd: [0.0, 0.0, 1.0],
                tmin: 0.0,
            },
            &TraceCfg::default(),
        )
        .expect("rechte Kugel trifft");
        assert_eq!(hit.prim, 0);
    }

    #[test]
    fn fruehausleitung_veraendert_das_minimum_nicht() {
        // gemischte Szene gegen einen Naivlauf ohne Hüllkugel-Abkürzung
        let s = SdfScene::from_prims(vec![
            SdfPrim::sphere([0.0, 0.0, 0.0], 1.5, BLACK),
            SdfPrim::axis_box([4.0, 1.0, -2.0], [1.0, 2.0, 1.0], BLACK),
            SdfPrim::capsule([-3.0, 0.0, 2.0], [-1.0, 3.0, 4.0], 0.4, BLACK),
            SdfPrim::plane([0.0, -2.0, 0.0], [0.0, 1.0, 0.0], BLACK),
            SdfPrim::sphere([6.0, 6.0, 6.0], 0.8, BLACK),
        ]);
        let probe = [
            [0.0, 0.0, 0.0],
            [3.5, 1.2, -2.5],
            [-2.2, 1.5, 3.1],
            [0.0, -3.5, 0.0],
            [7.0, 6.5, 5.0],
            [-9.0, 2.0, 8.0],
        ];
        for p in probe {
            let (d, idx) = s.dist(p);
            let mut naive = DIST_START;
            let mut nidx = 0u32;
            for (i, pr) in s.prims.iter().enumerate() {
                let dd = pr.dist(p);
                if dd < naive {
                    naive = dd;
                    nidx = i as u32 + 1;
                }
            }
            assert_eq!((d, idx), (naive, nidx), "Probe {p:?}");
        }
    }

    #[test]
    fn sammel_lauf_schatten_und_ambient() {
        // Decke strahlt, davor verdeckt eine Kugel; Bodenpunkte empfangen
        // indirektes Licht — unter der Kugel weniger als frei.
        let ground = SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], BLACK);
        let ceiling = SdfPrim::plane([0.0, 6.0, 0.0], [0.0, -1.0, 0.0], WHITE);
        let ball = SdfPrim::sphere([0.0, 2.2, 0.0], 1.6, BLACK);
        let s = SdfScene::from_prims(vec![ground, ceiling, ball]);
        let cfg = GatherCfg {
            trace: TraceCfg {
                tmax: 30.0,
                ..Default::default()
            },
            n_dirs: 64,
            ambient: BLACK,
        };
        let pts = [
            // (0, 0, 0) ist der Boden (Index 0); Ursprung abgerückt darüber
            GatherPoint {
                pos: [0.0, 0.02, 0.0],
                n: [0.0, 1.0, 0.0],
                self_prim: 0,
            },
            GatherPoint {
                pos: [12.0, 0.02, 0.0],
                n: [0.0, 1.0, 0.0],
                self_prim: 0,
            },
        ];
        let gi = gather(&s, &cfg, &pts);
        assert!(
            gi[0][0] < gi[1][0],
            "Schattierung fehlt: {:?} vs {:?}",
            gi[0],
            gi[1]
        );
        assert!(
            gi[1][0] > 0.0,
            "freie Stelle ohne Einstrahlung: {:?}",
            gi[1]
        );
        // zweiter Lauf = bitgleich (Determinismus ist Torvoraussetzung)
        assert_eq!(gi, gather(&s, &cfg, &pts));
    }

    #[test]
    fn sammel_lauf_leere_haelfte_ist_ambient() {
        // nur Boden unter den Punkten: alle Richtungen gehen ins Leere
        let ground = SdfPrim::plane([0.0; 3], [0.0, 1.0, 0.0], BLACK);
        let s = SdfScene::from_prims(vec![ground]);
        let cfg = GatherCfg {
            trace: TraceCfg {
                tmax: 5.0,
                ..Default::default()
            },
            n_dirs: 32,
            ambient: [0.2, 0.3, 0.4],
        };
        let pts = [GatherPoint {
            pos: [1.0, 0.02, -2.0],
            n: [0.0, 1.0, 0.0],
            self_prim: 0,
        }];
        let gi = gather(&s, &cfg, &pts);
        for (k, (got, want)) in gi[0].into_iter().zip(cfg.ambient).enumerate() {
            assert!((got - want).abs() < 1e-6, "Kanal {k}");
        }
    }

    #[test]
    fn selbsttreffer_bleibt_schwarz() {
        // Punkt auf der strahlenden Kugel: Rückwurf auf sich selbst zählt
        // nicht als Einstrahlung, nur die Gegenfläche strahlt an.
        let ball = SdfPrim::sphere([0.0; 3], 1.0, WHITE);
        let wall = SdfPrim::plane([0.0, 4.0, 0.0], [0.0, -1.0, 0.0], WHITE);
        let s = SdfScene::from_prims(vec![ball, wall]);
        let cfg = GatherCfg {
            trace: TraceCfg {
                tmax: 40.0,
                ..Default::default()
            },
            n_dirs: 64,
            ambient: BLACK,
        };
        let pts = [GatherPoint {
            pos: [0.0, 1.02, 0.0],
            n: [0.0, 1.0, 0.0],
            self_prim: 0,
        }];
        let gi = gather(&s, &cfg, &pts);
        // oben auf der Kugel sieht die Hemisphäre die Wand: hell, aber
        // deutlich unter voller Wandstrahlung (Eigenschatten unten)
        assert!(gi[0][0] > 0.05 && gi[0][0] < 0.95, "gi = {:?}", gi[0]);
    }

    #[test]
    fn richtungsraster_gleichverteilt_und_dicht() {
        // Hemisphärenrichtungen: alle zeigen nach oben (n·d > 0), der
        // Mittelwert einer vollen Kugel-Sonde liegt nahe am Halbraumwert
        let n = [0.3f32, -0.6, 0.74];
        let n = norm(n);
        for i in 0..96 {
            let d = hemi_dir(n, i);
            assert!(dot(d, n) > 0.0, "Richtung {i} unter der Fläche");
            assert!((len(d) - 1.0).abs() < 1e-5);
        }
        // ξ1-Raster: bitgenaue van-der-Corput-Werte (i+1, nicht i)
        assert_eq!(radical2(0), 0.5);
        assert_eq!(radical2(1), 0.25);
        assert!(radical2(3) > 0.0 && radical2(64) < 1.0);
        assert_eq!(radical3(0), 1.0 / 3.0);
    }
}
