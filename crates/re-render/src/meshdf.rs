//! Mesh-DF-Backen (M6, Box 2, zweiter Backstein): aus einer Dreiecks-
//! suppe wird ein konservatives Distanzfeld — der Kern, gegen den
//! `meshdf.wgsl` Tap für Tap geprüft wird und gegen den später der
//! Hardware-RT-Zweig seine Treffer parityt (dieselbe Doktrin wie beim
//! analytischen SDF in [`crate::sdf`]).
//!
//! Die Struktur ist ein binärer KD-Baum über Zellwürfeln: jede Zelle
//! trägt die Dreiecke, deren Hüllbox sie schneidet (ein Dreieck darf in
//! beiden Kindern stehen); jeder Knoten führt drei Beweise mit sich —
//! die Hüllbox ALLER Dreiecke unter ihm (`sub_mn`/`sub_mx`, die aus
//! Platzgründen über die Zellgrenzen hinausragen dürfen), den
//! Mittelpunkt `c` seiner Zelle und `center_d`: die kleinste exakte
//! Dreiecksentfernung von `c` zu irgendeinem Dreieck unter ihm. Aus
//! beides folgt per Dreiecksungleichung eine konservative Untergrenze
//! für jeden Punkt `p`:
//!
//! ```text
//!   LB(p) = max( Abstand(p, sub_hüllbox), center_d − |p − c| )
//! ```
//!
//! Ist `LB(p) ≥ best`, kann kein Dreieck unter dem Knoten mehr
//! gewinnen — die Suche verwirft den ganzen Teilraum, ohne ein
//! einziges Dreieck anzufassen. Am Blatt zählt die exakte Punkt-
//! Dreiecks-Distanz (Ericsson, geschlossene Form). Das Minimum über
//! ausgewertete Dreiecke ist damit exakt das wahre Minimum: Wegwerfen
//! kann höchstens Verlierer.
//!
//! Alles läuft in `f32` mit festgelegter Auswertungsreihenfolge
//! (Punktprodukt geklammert, Division als Division), damit der
//! GPU-Spiegel dieselbe Spur bitgenau spiegeln kann — Klammerung und
//! Folgeberechnung sind Speichervertrag mit `meshdf.wgsl`.

/// Ein Punkt im Raum — durchgehend `f32`.
pub type V3 = [f32; 3];

/// Startwert des Minimums (kein `f32::INFINITY`, damit die GPU-Seite
/// denselben endlichen Wert führt). Kernvertrag mit `meshdf.wgsl`.
pub const MDF_START: f32 = 1.0e30;

/// Kein Kind / kein Treffer. Kernvertrag mit `meshdf.wgsl`.
pub const NO_CHILD: u32 = u32::MAX;

/// Der Strahl wird achsweise mit `MDF_EPS` statt exakt Null guarded,
/// damit die Slab-division auf beiden Seiten IEEE-konform große, aber
/// endliche T-Werte liefert (1e30 skaliert an Szenegröße ~1e2 immer
/// noch innerhalb von `f32`). Kernvertrag mit `meshdf.wgsl`.
pub const MDF_EPS: f32 = 1.0e-30;

/// Ein Dreieck mit Eigenemission — der Speichervertrag ist eine Zeile
/// aus vier vec4 (`a/0, b/0, c/0, emis/0`), identisch in `meshdf.wgsl`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tri {
    pub a: V3,
    pub b: V3,
    pub c: V3,
    pub emis: V3,
}

impl Tri {
    pub fn new(a: V3, b: V3, c: V3, emis: V3) -> Self {
        Self { a, b, c, emis }
    }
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
/// Normalisierung als Division — dieselbe Formel wie `norm3` im Spiegel.
fn norm(v: V3) -> V3 {
    let l = len(v);
    if l == 0.0 {
        [0.0; 3]
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

/// Exakte Punkt-Dreiecks-Distanz nach Ericsson (geschlossene Form über
/// die sechs Bereiche). Entartete Dreiecke sind Kern-Eingabefehler und
/// werden beim Backen abgewiesen, hier nicht abgefangen.
/// Spiegel: `mdf_tri_dist`.
pub fn tri_dist(t: &Tri, p: V3) -> f32 {
    let ab = sub(t.b, t.a);
    let ac = sub(t.c, t.a);
    let ap = sub(p, t.a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return len(sub(p, t.a));
    }
    let bp = sub(p, t.b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return len(sub(p, t.b));
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return len(sub(p, add(t.a, scale(ab, v))));
    }
    let cp = sub(p, t.c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return len(sub(p, t.c));
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return len(sub(p, add(t.a, scale(ac, w))));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return len(sub(p, add(t.b, scale(sub(t.c, t.b), w))));
    }
    let dn = 1.0 / (va + vb + vc);
    let v = vb * dn;
    let w = vc * dn;
    len(sub(p, add(add(t.a, scale(ab, v)), scale(ac, w))))
}

/// Konservative Untergrenze für alle Dreiecke unter einem Knoten:
/// Box-Abstand der Dreieckshülle, gedreht gegen die Kugel um den
/// Zellenmittelpunkt. Spiegel: `mdf_lb`.
fn node_lb(p: V3, n: &MdfNode) -> f32 {
    let dx = (n.sub_mn[0] - p[0]).max(0.0).max(p[0] - n.sub_mx[0]);
    let dy = (n.sub_mn[1] - p[1]).max(0.0).max(p[1] - n.sub_mx[1]);
    let dz = (n.sub_mn[2] - p[2]).max(0.0).max(p[2] - n.sub_mx[2]);
    let box_d = ((dx * dx + dy * dy) + dz * dz).sqrt();
    box_d.max(n.center_d - len(sub(p, n.c)))
}

/// Ein Baumknoten. Die Feldreihenfolge ist Speichervertrag mit
/// `MdfNode` in `meshdf.wgsl` (6 × 16 Byte). `cell_mn`/`cell_mx` sind
/// die Zellgrenzen (der Split-Raum), `sub_mn`/`sub_mx` die Hüllbox der
/// Dreiecke unter dem Knoten — die darf über die Zelle hinausragen,
/// weil zugewiesene Dreiecke aus der Zelle herausragen dürfen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MdfNode {
    pub cell_mn: V3,
    pub cell_mx: V3,
    /// Zellenmittelpunkt `(cell_mn + cell_mx) * 0.5` — gebacken, nicht
    /// zur Laufzeit rekonstruiert, damit beide Seiten denselben Wert
    /// führen.
    pub c: V3,
    pub center_d: f32,
    pub sub_mn: V3,
    pub sub_mx: V3,
    /// Index des ersten Kindes; `NO_CHILD` markiert das Blatt.
    pub child0: u32,
    pub child1: u32,
    /// Dreiecksscheibe im Blatt (`tris[tri0 .. tri0+trin]`).
    pub tri0: u32,
    pub trin: u32,
}

/// Ein Treffer des exakten Strahltests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshHit {
    pub t: f32,
    /// Index ins Dreieckfeld.
    pub tri: u32,
    pub pos: V3,
    /// Geometrische Flächennormale, zur Einschussseite gedreht.
    pub n: V3,
    pub emis: V3,
}

/// Backkonditionen: Blattobergrenze und max. Baumtiefe. Kernvertrag:
/// die Spiegel-Kernel führen einen festen Trampel-Stack von 64
/// Knoten, `max_depth` darf 30 nicht überschreiten.
#[derive(Clone, Copy, Debug)]
pub struct BakeCfg {
    pub leaf_cap: u32,
    pub max_depth: u32,
}

impl Default for BakeCfg {
    fn default() -> Self {
        Self {
            leaf_cap: 4,
            max_depth: 12,
        }
    }
}

/// Das zurückgelegte Feld. `nodes[0]` ist die Wurzel; `pool` trägt die
/// Dreiecksscheiben der Blätter (`nodes[i].tri0 .. +trin` zeigt hinein).
#[derive(Clone, Debug)]
pub struct MeshDF {
    pub tris: Vec<Tri>,
    pub nodes: Vec<MdfNode>,
    pub pool: Vec<u32>,
    pub cfg: BakeCfg,
}

impl MeshDF {
    /// Backt die Dreiecksliste in den konservativen KD-Baum.
    /// Nicht-leere Eingabe, nicht entartete Dreiecke.
    pub fn bake(tris: &[Tri], cfg: BakeCfg) -> Self {
        assert!(!tris.is_empty(), "meshdf: leere Dreiecksliste");
        assert!(
            cfg.max_depth <= 30 && cfg.leaf_cap >= 1,
            "meshdf: Backkonditionen außerhalb des Kernvertrags"
        );
        for (i, t) in tris.iter().enumerate() {
            let ar = cross(sub(t.b, t.a), sub(t.c, t.a));
            assert!(dot(ar, ar) > 0.0, "meshdf: entartetes Dreieck {i}");
        }
        let mut field = Self {
            tris: tris.to_vec(),
            nodes: Vec::new(),
            pool: Vec::new(),
            cfg,
        };
        let mut mn = [f32::MAX; 3];
        let mut mx = [f32::MIN; 3];
        for t in tris {
            for p in [t.a, t.b, t.c] {
                for k in 0..3 {
                    mn[k] = mn[k].min(p[k]);
                    mx[k] = mx[k].max(p[k]);
                }
            }
        }
        let all: Vec<u32> = (0..tris.len() as u32).collect();
        field.build(mn, mx, &all, 0);
        field
    }

    /// Rekursiver Ausbau; liefert den Index des angelegten Knotens.
    fn build(&mut self, cell_mn: V3, cell_mx: V3, list: &[u32], depth: u32) -> u32 {
        let c = [
            (cell_mn[0] + cell_mx[0]) * 0.5,
            (cell_mn[1] + cell_mx[1]) * 0.5,
            (cell_mn[2] + cell_mx[2]) * 0.5,
        ];
        let (sub_mn, sub_mx) = self.hull(list);
        let center_d = list.iter().fold(MDF_START, |b, &i| {
            b.min(tri_dist(&self.tris[i as usize], c))
        });
        let here = self.nodes.len() as u32;
        self.nodes.push(MdfNode {
            cell_mn,
            cell_mx,
            c,
            center_d,
            sub_mn,
            sub_mx,
            child0: NO_CHILD,
            child1: NO_CHILD,
            tri0: 0,
            trin: 0,
        });

        // Achse längster Zellkante, bei Gleichstand die niedrigste.
        let e = sub(cell_mx, cell_mn);
        let axis = if e[0] >= e[1] && e[0] >= e[2] {
            0
        } else if e[1] >= e[2] {
            1
        } else {
            2
        };
        let split = c[axis];
        let worth = list.len() as u32 > self.cfg.leaf_cap
            && depth < self.cfg.max_depth
            && cell_mn[axis] < split
            && split < cell_mx[axis];
        if !worth {
            let start = self.pool.len() as u32;
            self.pool.extend_from_slice(list);
            let n = &mut self.nodes[here as usize];
            n.tri0 = start;
            n.trin = list.len() as u32;
            return here;
        }

        let mut left = Vec::new();
        let mut right = Vec::new();
        for &i in list {
            let (tmn, tmx) = self.tri_hull(i);
            let hit_l = tmn[axis] <= split && tmx[axis] >= cell_mn[axis];
            let hit_r = tmx[axis] >= split && tmn[axis] <= cell_mx[axis];
            if hit_l {
                left.push(i);
            }
            if hit_r {
                right.push(i);
            }
        }
        let (lmn, lmx, rmn, rmx) = match axis {
            0 => (
                cell_mn,
                [split, cell_mx[1], cell_mx[2]],
                [split, cell_mn[1], cell_mn[2]],
                cell_mx,
            ),
            1 => (
                cell_mn,
                [cell_mx[0], split, cell_mx[2]],
                [cell_mn[0], split, cell_mn[2]],
                cell_mx,
            ),
            _ => (
                cell_mn,
                [cell_mx[0], cell_mx[1], split],
                [cell_mn[0], cell_mn[1], split],
                cell_mx,
            ),
        };
        // Ein leerer Zweig wird zum Durchgriff aufs andere Kind — die
        // Suche darf dasselbe Teilgebiet zweimal sehen (min ist
        // folgenunabhängig), aber nie ein Dreieck verlieren.
        let ch0 = if left.is_empty() {
            self.build(rmn, rmx, &right, depth + 1)
        } else {
            self.build(lmn, lmx, &left, depth + 1)
        };
        let ch1 = if right.is_empty() {
            ch0
        } else {
            self.build(rmn, rmx, &right, depth + 1)
        };
        self.nodes[here as usize].child0 = ch0;
        self.nodes[here as usize].child1 = ch1;
        here
    }

    /// Dreiecksscheibe der Blätter — erst nach dem Ausbau fertig.
    fn hull(&self, list: &[u32]) -> (V3, V3) {
        let mut mn = [f32::MAX; 3];
        let mut mx = [f32::MIN; 3];
        for &i in list {
            let (tmn, tmx) = self.tri_hull(i);
            for k in 0..3 {
                mn[k] = mn[k].min(tmn[k]);
                mx[k] = mx[k].max(tmx[k]);
            }
        }
        (mn, mx)
    }

    fn tri_hull(&self, i: u32) -> (V3, V3) {
        let t = &self.tris[i as usize];
        let mut mn = t.a;
        let mut mx = t.a;
        for p in [t.b, t.c] {
            for k in 0..3 {
                mn[k] = mn[k].min(p[k]);
                mx[k] = mx[k].max(p[k]);
            }
        }
        (mn, mx)
    }

    /// Die konservative Feld-Distanz: exaktes Minimum über alle
    /// Dreiecke, erarbeitet durch Knoten-Verwurf. Feste
    /// Trampelreihenfolge (zuerst `child0`) — das Ergebnis ist ein
    /// Minimum und damit folgenunabhängig, die Reihenfolge nur für die
    /// Nachvollziehbarkeit festgelegt. Spiegel: `cs_mdf_dist`.
    pub fn distance(&self, p: V3) -> f32 {
        let mut best = MDF_START;
        let mut stack = [0u32; 64];
        let mut sp = 1usize;
        stack[0] = 0;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if node_lb(p, n) >= best {
                continue;
            }
            if n.child0 == NO_CHILD {
                for k in 0..n.trin {
                    let ti = self.pool[(n.tri0 + k) as usize];
                    let d = tri_dist(&self.tris[ti as usize], p);
                    if d < best {
                        best = d;
                    }
                }
            } else {
                stack[sp] = n.child1;
                sp += 1;
                stack[sp] = n.child0;
                sp += 1;
            }
        }
        best
    }

    /// Der Strahl wird achsweise gegen `MDF_EPS` guarded — identisch
    /// auf beiden Seiten des Spiegels.
    fn guarded(d: V3) -> V3 {
        [
            if d[0] == 0.0 { MDF_EPS } else { d[0] },
            if d[1] == 0.0 { MDF_EPS } else { d[1] },
            if d[2] == 0.0 { MDF_EPS } else { d[2] },
        ]
    }

    /// Exakter Strahltreffer (Möller–Trumbore beidseitig, Slab-Pruning
    /// über die Dreieckshülle): kleinster `t` in `(tmin, tmax]`, bei
    /// Gleichstand der niedrigere Dreiecksindex. Spiegel: `cs_mdf_ray`.
    pub fn ray_hit(&self, o: V3, d: V3, tmin: f32, tmax: f32) -> Option<MeshHit> {
        let d = Self::guarded(d);
        let mut best_t = tmax;
        let mut best_tri = NO_CHILD;
        let mut stack = [0u32; 64];
        let mut sp = 1usize;
        stack[0] = 0;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            // Slab-Test gegen die Dreieckshülle des Teilraums.
            let mut tn = 0.0f32;
            let mut tf = f32::MAX;
            let mut dead = false;
            for k in 0..3 {
                let inv = 1.0 / d[k];
                let t1 = (n.sub_mn[k] - o[k]) * inv;
                let t2 = (n.sub_mx[k] - o[k]) * inv;
                let (a, b) = if t1 <= t2 { (t1, t2) } else { (t2, t1) };
                if a > tn {
                    tn = a;
                }
                if b < tf {
                    tf = b;
                }
                if !matches!(
                    tn.partial_cmp(&tf),
                    Some(std::cmp::Ordering::Less | std::cmp::Ordering::Equal)
                ) {
                    dead = true;
                    break;
                }
            }
            if dead || tn > best_t {
                continue;
            }
            if n.child0 == NO_CHILD {
                for k in 0..n.trin {
                    let ti = self.pool[(n.tri0 + k) as usize];
                    if let Some(t) = mdf_ray_tri(&self.tris[ti as usize], &d, o) {
                        if t > tmin && (t < best_t || (t == best_t && ti < best_tri)) {
                            best_t = t;
                            best_tri = ti;
                        }
                    }
                }
            } else {
                stack[sp] = n.child1;
                sp += 1;
                stack[sp] = n.child0;
                sp += 1;
            }
        }
        if best_tri == NO_CHILD {
            return None;
        }
        let t = &self.tris[best_tri as usize];
        let n = norm(cross(sub(t.b, t.a), sub(t.c, t.a)));
        let n = if dot(n, d) > 0.0 { scale(n, -1.0) } else { n };
        Some(MeshHit {
            t: best_t,
            tri: best_tri,
            pos: add(o, scale(d, best_t)),
            n,
            emis: t.emis,
        })
    }

    /// Die Feldspur: Sphere-Tracing durch das conservative Feld —
    /// jeder Schritt ist die exakte Luftlücke, die Konvergenz wie im
    /// analytischen SDF. Liefert den Treffer-`t` gegen `ray_hit`
    /// aufgelöst; Fehlschläge `None`.
    pub fn trace_field(
        &self,
        o: V3,
        d: V3,
        tmax: f32,
        eps_hit: f32,
        eps_step: f32,
        max_steps: u32,
    ) -> Option<MeshHit> {
        let mut t = 0.0f32;
        let mut hit = None;
        for _ in 0..max_steps {
            let p = add(o, scale(d, t));
            let dd = self.distance(p);
            if dd < eps_hit {
                hit = self.ray_hit(o, d, 0.0, tmax);
                break;
            }
            if dd < eps_step {
                break;
            }
            t += dd;
            if t > tmax {
                break;
            }
        }
        hit
    }

    /// Sammel-Kern für Dreiecksszenen (CPU-Referenz des `d-rthw`-Zweigs):
    /// pro Punkt `n_dirs` Hemisphären-Strahlen (`sdf::hemi_dir` — derselbe
    /// Richtung-Kern wie `sdf::gather`), Treffer zählen als Emission des
    /// getroffenen Dreiecks, Fehlschläge als Ambient; gemittelt über
    /// `n_dirs`. Der Hardware-Zweig schickt dieselben Punkte und
    /// Richtungen durch den TLAS — das Parity-Tor vergleicht Raster für
    /// Raster, nur der Strahl-Rücken ist ein anderer.
    pub fn gather(
        &self,
        pts: &[(V3, V3)],
        n_dirs: u32,
        ambient: V3,
        tmin: f32,
        tmax: f32,
    ) -> Vec<V3> {
        let nd = n_dirs.max(1);
        let w = nd as f32;
        pts.iter()
            .map(|(p, n)| {
                let mut acc = [0.0f32; 3];
                for i in 0..nd {
                    let dir = crate::sdf::hemi_dir(*n, i);
                    let col = match self.ray_hit(*p, dir, tmin, tmax) {
                        Some(h) => h.emis,
                        None => ambient,
                    };
                    acc = [acc[0] + col[0], acc[1] + col[1], acc[2] + col[2]];
                }
                [acc[0] / w, acc[1] / w, acc[2] / w]
            })
            .collect()
    }
}

/// Möller–Trumbore, beidseitig offen für `t > 0`. Klammerung ist
/// Speichervertrag mit `mdf_ray_tri`.
fn mdf_ray_tri(t: &Tri, d: &V3, o: V3) -> Option<f32> {
    let e1 = sub(t.b, t.a);
    let e2 = sub(t.c, t.a);
    let pv = cross(*d, e2);
    let det = dot(e1, pv);
    if det == 0.0 {
        return None;
    }
    let inv = 1.0 / det;
    let tv = sub(o, t.a);
    let u = dot(tv, pv) * inv;
    if u < 0.0 || u > 1.0 {
        return None;
    }
    let qv = cross(tv, e1);
    let v = dot(*d, qv) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let tt = dot(e2, qv) * inv;
    if tt > 0.0 {
        Some(tt)
    } else {
        None
    }
}

impl MdfNode {
    /// Words für den Storage-Buffer — 24 Words = 96 Bytes, Wort für
    /// Wort identisch zum `MdfNode`-Speichervertrag in `meshdf.wgsl`
    /// (vec3-Felder an 16-Byte-Grenzen, Kind- und Scheibenwerte als
    /// `u32` im letzten Wortpaar-Satz).
    pub fn pack(&self) -> [u32; 24] {
        let f = |v: f32| v.to_bits();
        [
            f(self.cell_mn[0]),
            f(self.cell_mn[1]),
            f(self.cell_mn[2]),
            0,
            f(self.cell_mx[0]),
            f(self.cell_mx[1]),
            f(self.cell_mx[2]),
            0,
            f(self.c[0]),
            f(self.c[1]),
            f(self.c[2]),
            f(self.center_d),
            f(self.sub_mn[0]),
            f(self.sub_mn[1]),
            f(self.sub_mn[2]),
            0,
            f(self.sub_mx[0]),
            f(self.sub_mx[1]),
            f(self.sub_mx[2]),
            0,
            self.tri0,
            self.trin,
            self.child0,
            self.child1,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministische Sonde: LCG-Kette, Werte über 2^24-skalierte
    /// Bits in die Box gemischt — beide Male dieselbe Folge.
    fn probe(i: u32, mn: V3, mx: V3) -> V3 {
        let mut x = i.wrapping_mul(2654435761).wrapping_add(1013904223) ^ 0x9e37_79b9;
        let mut out = [0.0f32; 3];
        for k in 0..3 {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            let u = ((x >> 8) as f32) * (1.0 / 16777216.0);
            out[k] = mn[k] + (mx[k] - mn[k]) * u;
        }
        out
    }

    fn cube() -> Vec<Tri> {
        // Würfeloberfläche in 12 rechtwinkligen Dreiecken, sechs Facetten.
        let faces: [(V3, V3, V3); 12] = [
            // x = −1
            ([-1.0, -1.0, -1.0], [-1.0, -1.0, 1.0], [-1.0, 1.0, 1.0]),
            ([-1.0, -1.0, -1.0], [-1.0, 1.0, 1.0], [-1.0, 1.0, -1.0]),
            // x = +1
            ([1.0, -1.0, -1.0], [1.0, 1.0, 1.0], [1.0, -1.0, 1.0]),
            ([1.0, -1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0]),
            // y = −1
            ([-1.0, -1.0, -1.0], [-1.0, -1.0, 1.0], [1.0, -1.0, 1.0]),
            ([-1.0, -1.0, -1.0], [1.0, -1.0, 1.0], [1.0, -1.0, -1.0]),
            // y = +1
            ([-1.0, 1.0, -1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0]),
            ([-1.0, 1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0]),
            // z = −1
            ([-1.0, -1.0, -1.0], [1.0, 1.0, -1.0], [-1.0, 1.0, -1.0]),
            ([-1.0, -1.0, -1.0], [1.0, -1.0, -1.0], [1.0, 1.0, -1.0]),
            // z = +1
            ([-1.0, -1.0, 1.0], [1.0, -1.0, 1.0], [1.0, 1.0, 1.0]),
            ([-1.0, -1.0, 1.0], [1.0, 1.0, 1.0], [-1.0, 1.0, 1.0]),
        ];
        faces
            .iter()
            .map(|&(a, b, c)| Tri::new(a, b, c, [1.0, 0.5, 0.25]))
            .collect()
    }

    fn brute(tris: &[Tri], p: V3) -> f32 {
        tris.iter().fold(MDF_START, |b, t| b.min(tri_dist(t, p)))
    }

    #[test]
    fn feld_distanz_ist_das_brutale_minimum_bitgenau() {
        let tris = cube();
        let f = MeshDF::bake(&tris, BakeCfg::default());
        for i in 0..2048 {
            let p = probe(i, [-3.0, -3.0, -3.0], [3.0, 3.0, 3.0]);
            assert_eq!(f.distance(p), brute(&tris, p), "Sonde {i} @ {p:?}");
        }
        // an Würfelseiten liegt die Distanz auf Null: an Ecken exakt
        // (Vertex-Zweig, Subtraktion selbst), in Flächeninnenpunkten
        // über Baryzentrien gerechnet — dort ulp-genau.
        assert_eq!(f.distance([1.0, 1.0, 1.0]), 0.0);
        assert_eq!(f.distance([-1.0, -1.0, -1.0]), 0.0);
        assert!(f.distance([1.0, 0.25, -0.5]) < 1e-6, "Flächeninnenpunkt");
        assert!(f.distance([-1.0, -1.0, 0.5]) < 1e-6, "Kantenpunkt");
    }

    #[test]
    fn strahltreffer_wie_der_brutkraft_lauf() {
        let tris = cube();
        let f = MeshDF::bake(&tris, BakeCfg::default());
        for i in 0..512 {
            let p = probe(i, [-8.0, -8.0, -8.0], [8.0, 8.0, 8.0]);
            let d0 = norm(scale(sub([0.0; 3], p), 1.0));
            let d = MeshDF::guarded(d0);
            let mut bt = f32::MAX;
            let mut bi = NO_CHILD;
            for (k, t) in tris.iter().enumerate() {
                if let Some(tt) = mdf_ray_tri(t, &d, p) {
                    if tt < bt || (tt == bt && (k as u32) < bi) {
                        bt = tt;
                        bi = k as u32;
                    }
                }
            }
            let got = f.ray_hit(p, d0, 0.0, 50.0);
            if bi == NO_CHILD {
                assert!(got.is_none(), "Sonde {i}: Erdachte Treffer {got:?}");
            } else {
                let h = got.expect("Treffer wie Brutkraft");
                assert_eq!(h.tri, bi, "Sonde {i} Dreieck");
                assert_eq!(h.t, bt, "Sonde {i} t");
            }
        }
    }

    #[test]
    fn feldspur_traegt_zum_ziel_und_schlaeft_daneben() {
        let tris = cube();
        let f = MeshDF::bake(&tris, BakeCfg::default());
        // Gerade auf die +x-Fläche: Treffer bei t = 9 (von x = 10 auf x = 1).
        let exact = f.ray_hit([10.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 0.0, 60.0);
        let h = exact.expect("Treffer von vorn");
        assert!((h.t - 9.0).abs() < 1e-5, "t {}", h.t);
        assert!((h.n[0] + 1.0).abs() < 1e-6 || (h.n[0] - 1.0).abs() < 1e-6);
        let sp = f
            .trace_field([10.0, 0.0, 0.0], [-1.0, 0.0, 0.0], 60.0, 1e-4, 1e-4, 256)
            .expect("Feldspur trifft");
        assert!((sp.t - h.t).abs() < 2e-3, "Spur t {}", sp.t);
        // Vorbeischuss: beidseitig None.
        assert!(f
            .ray_hit([10.0, 3.0, 3.0], [-1.0, 0.0, 0.0], 0.0, 60.0)
            .is_none());
        assert!(f
            .trace_field([10.0, 3.0, 3.0], [-1.0, 0.0, 0.0], 60.0, 1e-4, 1e-4, 256)
            .is_none());
    }

    #[test]
    fn knoten_sind_konservativ() {
        let tris = cube();
        let f = MeshDF::bake(&tris, BakeCfg::default());
        // Jede Dreieckshülle muss die Dreiecke des Teilraums umschließen,
        // und center_d darf nie über einer wahren Dreiecksentfernung
        // liegen — sonst wäre der Knoten-Verwurf unredlich.
        for (i, n) in f.nodes.iter().enumerate() {
            let mut list: Vec<u32> = Vec::new();
            if n.child0 == NO_CHILD {
                list.extend_from_slice(&f.pool[n.tri0 as usize..(n.tri0 + n.trin) as usize]);
            } else {
                collect(&f, i as u32, &mut list);
            }
            for &ti in &list {
                let (mn, mx) = f.tri_hull(ti);
                for k in 0..3 {
                    assert!(n.sub_mn[k] <= mn[k] + 1e-6 && n.sub_mx[k] >= mx[k] - 1e-6);
                }
                assert!(n.center_d <= tri_dist(&f.tris[ti as usize], n.c) + 1e-6);
            }
        }
    }

    fn collect(f: &MeshDF, i: u32, out: &mut Vec<u32>) {
        let n = &f.nodes[i as usize];
        if n.child0 == NO_CHILD {
            out.extend_from_slice(&f.pool[n.tri0 as usize..(n.tri0 + n.trin) as usize]);
        } else {
            collect(f, n.child0, out);
            if n.child1 != n.child0 {
                collect(f, n.child1, out);
            }
        }
    }
}
