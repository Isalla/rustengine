//! Referenz-Kern der Meshlet-Pipeline (M19, Box 1) — die Desktop-Stufe
//! des Getrieben-Pfads aus [`crate::gdr`].
//!
//! Der Getrieben-Pfad entscheidet je *Instanz*, was gezeichnet wird; der
//! schwere Geometrie-Pfad entscheidet feiner: jedes Mesh wird in
//! Meshlets geclustert (feste Obergrenzen an Dreiecken und Vertexen je
//! Ballen, konservative Kugel-Huelle je Ballen im Objekt-Raum), die GPU
//! prueft je *(Instanz, Meshlet)*-Paar Frustum und Hi-Z und kompaktiert
//! die Sichtbaren in Indirect-Argumente — eine Zeile je Meshlet, gefuellt
//! per `atomicAdd`, gezeichnet durch einen Multi-Draw. Damit das
//! pruefbar bleibt, lebt dieselbe Entscheidung hier — backend-neutral,
//! deterministisch, headless testbar; die WGSL (`cs_msl` in
//! `re-wgpu/deferred.wgsl`) spiegelt Folge fuer Folge.
//!
//! Die Clusterung ist bewusst schlicht und strikt deterministisch:
//! Wachstum ueber shared-edge-Adjazenz — Kandidat ist jeweils der
//! Frontier-Dreieck mit dem naechsten Mittelpunkt zum laufenden
//! Cluster (ID-Tiebreak), das haelt die Ballen kompakt. Erst wenn die
//! Nachbarschaft versiegt, fuellt die naechste Dreiecks-Mittelpunkts-
//! Distanz global auf (gleiche Regel, gleicher Lauf). Zweimal
//! derselbe Eingabe-Satz, zweimal bitgleiches Ergebnis — die
//! Grundlage jedes Paritaetsbeweises.
//!
//! Spiegel-Konvention wie beim Vorbild [`crate::gdr`]: Die GPU prueft
//! die Frustum-Ebenen unnormalisiert (vergleichs-invariant), der Kern
//! ueber [`crate::cull::Frustum`] normalisiert — dieselbe Entscheidung
//! bis auf Gleitkomma-Rundungsgrenze; die Tests halten die Geometrie
//! von den Ebenen fern, wie es der Getrieben-Test vorlebt.

use crate::cull::{Frustum, HiZPyramid};
use crate::gdr::{GdrArgs, GdrInstance, ScreenWindow};
use glam::{Mat4, Vec3};
use re_core::mesh::{Mesh, new_mesh_stamp};

/// Hochstzahl Dreiecke je Meshlet — dieselbe Groessenordnung wie die
/// Hardware-Mesh-Shader-Granularitaet (16..=32), damit der Pfad auf
/// echten Mesh-Shadern (spaettere Backends) 1:1 weiterzeichnen kann.
pub const MSL_MAX_TRIS: u32 = 32;
/// Hochstzahl Vertexe je Meshlet — das Index-Fenster eines Ballens
/// bleibt damit in 8-Bit-Reichweite, wie bei Nanite-artigen Ketten
/// ublich.
pub const MSL_MAX_VERTS: u32 = 64;

/// Ein Vertex des Meshlet-Pools: Position, Normale, UV — dieselben
/// Attribute wie das Batch-Vertex-Format des Deferred-Pfads (ohne
/// Haut-Anteile: Gewichte bleiben null).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshletVertex {
    pub pos: [f32; 3],
    pub nrm: [f32; 3],
    pub uv: [f32; 2],
}

/// Ein Meshlet: ein Stueck Index-Pool plus seine konservative
/// Kugel-Huelle im Objekt-Raum des Quell-Meshes. Die Indirect-
/// Draw-Parameter lesen direkt aus diesem Satz: `index_count =
/// 3 * tri_count`, `first_index = index_offset`, `base_vertex = 0`
/// (die Indizes zeigen absolut in den Pool).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshletDesc {
    /// Quell-Mesh dieses Meshlets (Schubladen-Nummer der Instanzen).
    pub mesh: u32,
    /// Anfang in [`MeshletGeometry::vertices`].
    pub vertex_offset: u32,
    /// Zahl der Vertexe dieses Meshlets (`<= MSL_MAX_VERTS`).
    pub vertex_count: u32,
    /// Anfang in [`MeshletGeometry::indices`].
    pub index_offset: u32,
    /// Zahl der Dreiecke (`<= MSL_MAX_TRIS`).
    pub tri_count: u32,
    /// Kugelmittelpunkt im Objekt-Raum des Quell-Meshes.
    pub center: Vec3,
    /// Kugelradius (lokal) — konservativ, umschliesst alle Vertexe.
    pub radius: f32,
}

/// Wo die Meshlets eines Quell-Meshes liegen und welche
/// Positionshuelle das Mesh selbst traegt (Objekt-Raum) — die
/// Instanz-Huelle des Cull-Laufs entsteht daraus wie in
/// [`crate::gdr::mesh_bounds`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshRange {
    /// Erstes Meshlet dieses Meshes in [`MeshletGeometry::descs`].
    pub first_msl: u32,
    /// Zahl der Meshlets dieses Meshes.
    pub n_msl: u32,
    /// Lokale Positions-Huelle (AABB) des Quell-Meshes; beim leeren
    /// Mesh beide null.
    pub local_min: Vec3,
    pub local_max: Vec3,
}

/// Das fertige Meshlet-Geometry: ein Vertex-Pool, ein Index-Pool, eine
/// Deskriptor-Tabelle (mesh-major) und je Quell-Mesh sein Bereich.
///
/// Der `stamp` folgt der [`Mesh`]-Konvention: beim Build eindeutig,
/// nach Eingriffen per [`MeshletGeometry::touch`] erneuert; GPU-Spiegel
/// schluesseln ihre Buffer daran. Er ist nie Teil von [`PartialEq`].
#[derive(Clone, Debug)]
pub struct MeshletGeometry {
    pub vertices: Vec<MeshletVertex>,
    /// Absolute Pool-Indizes — je Meshlet `3 * tri_count` Stellen,
    /// lueckenlos ab `index_offset` aufeinanderfolgend.
    pub indices: Vec<u32>,
    pub descs: Vec<MeshletDesc>,
    /// Ein Bereich je Quell-Mesh, in Reihenfolge der Build-Eingabe.
    pub ranges: Vec<MeshRange>,
    /// CPU→GPU-Invalidation wie bei [`Mesh`] (siehe oben).
    pub stamp: u64,
}

impl PartialEq for MeshletGeometry {
    fn eq(&self, other: &Self) -> bool {
        self.vertices == other.vertices
            && self.indices == other.indices
            && self.descs == other.descs
            && self.ranges == other.ranges
    }
}

impl MeshletGeometry {
    /// Invalidation-Stempel nach Eingriff in die Pools (Spiegel von
    /// [`Mesh::touch`]).
    pub fn touch(&mut self) {
        self.stamp = new_mesh_stamp();
    }

    /// Konservative Welt-Huelle einer Instanz des Meshes `mesh`
    /// (dieselbe Eckpunkt-Mathematik wie [`crate::gdr::mesh_bounds`]).
    pub fn instance_bounds(&self, mesh: usize, world: &Mat4) -> (Vec3, Vec3) {
        let r = &self.ranges[mesh];
        crate::gdr::mesh_bounds(world, r.local_min, r.local_max)
    }
}

/// Die dreieckige Nachbarschaftsordnung einer Index-Liste: Kanten-
/// Schluessel (kleinerer Index zuerst) sortiert — gleiche Kante,
/// gleiche Nachbarn. Deterministisch durch Sortierung, nicht durch
/// Hashreihenfolge; nicht-manifolde Kanten (Gruppen >2) werden voll
/// vermascht, was die Sortierordnung nicht aendert.
fn adjacency(n_tri: usize, indices: &[u32]) -> Vec<Vec<u32>> {
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(n_tri * 3);
    for t in 0..n_tri {
        let v = &indices[t * 3..t * 3 + 3];
        for k in 0..3 {
            let (a, b) = (v[k], v[(k + 1) % 3]);
            let key = if a < b {
                (u64::from(a) << 32) | u64::from(b)
            } else {
                (u64::from(b) << 32) | u64::from(a)
            };
            edges.push((key, t as u32));
        }
    }
    edges.sort_unstable();
    let mut adj = vec![Vec::new(); n_tri];
    let mut i = 0;
    while i < edges.len() {
        let mut j = i;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        for a in i..j {
            for b in a + 1..j {
                let (ta, tb) = (edges[a].1 as usize, edges[b].1 as usize);
                if ta != tb {
                    adj[ta].push(tb as u32);
                    adj[tb].push(ta as u32);
                }
            }
        }
        i = j;
    }
    for a in adj.iter_mut() {
        a.sort_unstable();
        a.dedup();
    }
    adj
}

/// Mittelpunkt eines Dreiecks (Mittel der drei Positionen in fester
/// Aufloetreihenfolge — Rundungs-treu identisch auf jedem Lauf).
fn tri_centroid(pos: &[[f32; 3]], indices: &[u32], t: usize) -> Vec3 {
    let mut s = Vec3::ZERO;
    for k in 0..3 {
        s += Vec3::from(pos[indices[t * 3 + k] as usize]);
    }
    s / 3.0
}

/// Passt Dreieck `t` ins wachsende Meshlet (Dreieck- und
/// Vertex-Budget)? Zaehlt nur die noch fehlenden Vertexe.
fn fits(tri_count: u32, vert_count: u32, indices: &[u32], t: usize, verts: &[u32]) -> bool {
    if tri_count >= MSL_MAX_TRIS {
        return false;
    }
    let mut extra = 0u32;
    for k in 0..3 {
        let v = indices[t * 3 + k];
        if !verts.contains(&v) {
            extra += 1;
        }
    }
    vert_count + extra <= MSL_MAX_VERTS
}

/// Wachsender Zustand eines Meshlets: Dreiecke, Vertexe und Frontier
/// (sortiert, Epoche-gefuehrt) — die Clusterung selbst in einer Hand,
/// damit die Borrow-Regeln offen bleiben.
struct ClusterState<'a> {
    indices: &'a [u32],
    adj: &'a [Vec<u32>],
    clustered: &'a mut [bool],
    qmark: &'a mut [u32],
    epoch: u32,
    tris: Vec<u32>,
    verts: Vec<u32>,
    frontier: Vec<u32>,
}

impl ClusterState<'_> {
    /// Dreieck in den Ballen aufnehmen: Vertexe nachziehen, frische
    /// Nachbarn in die sortierte Frontier stellen (Epoche = dieses
    /// Meshlet, kein Nachbarkandidat wird doppelt vorgemerkt).
    fn add(&mut self, t: usize) {
        self.tris.push(t as u32);
        self.clustered[t] = true;
        for k in 0..3 {
            let v = self.indices[t * 3 + k];
            if !self.verts.contains(&v) {
                self.verts.push(v);
            }
        }
        // Die Nachbarschaft vorab kopieren (klein, <=6 IDs): die
        // Frontier-Arbeit unten braucht `self` mutabel.
        let neigh = self.adj[t].to_vec();
        for &n in &neigh {
            let n = n as usize;
            if !self.clustered[n] && self.qmark[n] != self.epoch {
                self.qmark[n] = self.epoch;
                let at = self.frontier.partition_point(|&x| x < n as u32);
                self.frontier.insert(at, n as u32);
            }
        }
    }
}

/// Clustert ein Mesh in Meshlets und haengt sie an die Pools an.
/// Gleiche Eingabe, bitgleiches Ergebnis: wachst ueber Adjazenz
/// (kleinste ID zuerst); erst wenn die Nachbarschaft versiegt, fuellt
/// die kleinste Mittelpunkts-Distanz zum Cluster-Schwerpunkt auf
/// (ID-Tiebreak).
fn cluster_one(mesh_id: u32, mesh: &Mesh, out: &mut MeshletGeometry) {
    let pos = &mesh.positions;
    // Indizierte Dreiecke; ohne Indexliste ist die Positionsfolge die
    // fortlaufende Triple-Liste (flat triangle soup, wie das Format
    // sie meint). Der Rest einer unvollstaendigen Triple zaehlt nicht.
    let synth;
    let indices: &[u32] = match mesh.indices.as_deref() {
        Some(v) => v,
        None => {
            synth = (0..pos.len() as u32).collect::<Vec<u32>>();
            &synth
        }
    };
    let n_tri = indices.len() / 3;
    let first_msl = out.descs.len() as u32;
    let mut mn = Vec3::splat(f32::MAX);
    let mut mx = Vec3::splat(f32::MIN);
    for p in pos {
        let v = Vec3::from(*p);
        mn = mn.min(v);
        mx = mx.max(v);
    }
    if pos.is_empty() || n_tri == 0 {
        out.ranges.push(MeshRange {
            first_msl,
            n_msl: 0,
            local_min: if pos.is_empty() { Vec3::ZERO } else { mn },
            local_max: if pos.is_empty() { Vec3::ZERO } else { mx },
        });
        return;
    }
    let adj = adjacency(n_tri, indices);
    let centroids: Vec<Vec3> = (0..n_tri).map(|t| tri_centroid(pos, indices, t)).collect();
    let mut clustered = vec![false; n_tri];
    // Frontier-Merkung mit Epoche (je Cluster eine Zahl), damit kein
    // bool-Vektor je Cluster neu allokiert werden muss.
    let mut qmark = vec![0u32; n_tri];
    // Normale/UV-Quelle: fehlende Attribute wie im Deferred-Upload
    // (Normal +Y, UV null), damit Pool und Batch-Pfad dieselben Bytes
    // fuehren.
    let def_nrm = |v: u32| -> [f32; 3] {
        mesh.normals
            .as_ref()
            .and_then(|ns| ns.get(v as usize).copied())
            .unwrap_or([0.0, 1.0, 0.0])
    };
    let def_uv = |v: u32| -> [f32; 2] {
        mesh.uvs
            .as_ref()
            .and_then(|us| us.get(v as usize).copied())
            .unwrap_or([0.0, 0.0])
    };
    for seed in 0..n_tri {
        if clustered[seed] {
            continue;
        }
        // — ein Meshlet wachsen lassen —
        let mut st = ClusterState {
            indices,
            adj: &adj,
            clustered: &mut clustered,
            qmark: &mut qmark,
            epoch: seed as u32 + 1,
            tris: Vec::with_capacity(MSL_MAX_TRIS as usize),
            verts: Vec::with_capacity(MSL_MAX_VERTS as usize),
            frontier: Vec::new(),
        };
        st.add(seed);
        while (st.tris.len() as u32) < MSL_MAX_TRIS {
            // Kandidat: die Frontier-Station mit dem naechsten
            // Dreieck-Mittelpunkt zum laufenden Cluster-Schwerpunkt
            // (ID-Tiebreak) — das haelt die Ballen kompakt und damit
            // ihre Fenster beim Cull klein. Deterministisch: feste
            // Frontier-Reihenfolge, feste Schwerpunkt-Summe.
            // (Der Spatial-Fallback kann einen Frontier-Kandidaten
            // bereits geholt haben — die Stelle bleibt als Rest
            // liegen und wird uebersprungen.)
            let mut c = Vec3::ZERO;
            for &v in &st.verts {
                c += Vec3::from(pos[v as usize]);
            }
            c /= st.verts.len() as f32;
            let mut best: Option<(f32, usize)> = None;
            for (slot, &fr) in st.frontier.iter().enumerate() {
                let t = fr as usize;
                if st.clustered[t] {
                    continue;
                }
                if !fits(
                    st.tris.len() as u32,
                    st.verts.len() as u32,
                    indices,
                    t,
                    &st.verts,
                ) {
                    continue;
                }
                let d2 = (centroids[t] - c).length_squared();
                // Frontier aufsteigend sortiert: bei Gleichstand
                // gewinnt die kleinere ID von selbst.
                if best.is_none_or(|(bd, _)| d2 < bd) {
                    best = Some((d2, slot));
                }
            }
            if let Some((_, slot)) = best {
                let t = st.frontier.remove(slot) as usize;
                st.add(t);
                continue;
            }
            // Versiegt die Nachbarschaft, fuellt der Spatial-Fallback
            // auf: kleinste Mittelpunkts-Distanz zum Schwerpunkt der
            // bisher gefassten Vertexe, ID-Tiebreak — gleicher Lauf,
            // gleiches Ergebnis.
            let mut best: Option<(f32, usize)> = None;
            for (t, cen) in centroids.iter().enumerate() {
                if st.clustered[t]
                    || !fits(
                        st.tris.len() as u32,
                        st.verts.len() as u32,
                        indices,
                        t,
                        &st.verts,
                    )
                {
                    continue;
                }
                let d2 = (*cen - c).length_squared();
                let better = match best {
                    None => true,
                    Some((bd, bt)) => d2 < bd || (d2 == bd && t < bt),
                };
                if better {
                    best = Some((d2, t));
                }
            }
            match best {
                Some((_, t)) => st.add(t),
                None => break,
            }
        }
        let ClusterState {
            tris, mut verts, ..
        } = st;
        // Meshlet fertig: Vertexe sortiert in den Pool schreiben.
        verts.sort_unstable();
        let vertex_offset = out.vertices.len() as u32;
        for &v in &verts {
            out.vertices.push(MeshletVertex {
                pos: pos[v as usize],
                nrm: def_nrm(v),
                uv: def_uv(v),
            });
        }
        let index_offset = out.indices.len() as u32;
        for &t in &tris {
            for k in 0..3 {
                let v = indices[t as usize * 3 + k];
                let local = verts.partition_point(|&x| x < v);
                debug_assert!(local < verts.len() && verts[local] == v);
                out.indices.push(vertex_offset + local as u32);
            }
        }
        // Konservative Kugel: Schwerpunkt der Pool-Vertexe, Radius =
        // groesster Abstand (in Schreibordnung — deterministische
        // Summation).
        let mut ctr = Vec3::ZERO;
        for i in 0..verts.len() {
            ctr += Vec3::from(out.vertices[vertex_offset as usize + i].pos);
        }
        ctr /= verts.len() as f32;
        let mut rad = 0.0f32;
        for i in 0..verts.len() {
            rad = rad.max(Vec3::from(out.vertices[vertex_offset as usize + i].pos).distance(ctr));
        }
        out.descs.push(MeshletDesc {
            mesh: mesh_id,
            vertex_offset,
            vertex_count: verts.len() as u32,
            index_offset,
            tri_count: tris.len() as u32,
            center: ctr,
            radius: rad,
        });
    }
    out.ranges.push(MeshRange {
        first_msl,
        n_msl: out.descs.len() as u32 - first_msl,
        local_min: mn,
        local_max: mx,
    });
}

/// Clustert alle Meshes in EIN Meshlet-Geometry: ein Vertex-Pool, ein
/// Index-Pool, mesh-major Deskriptoren, ein [`MeshRange`] je Mesh.
/// Deterministisch — zweimal derselbe Eingabe-Satz, zweimal
/// bitgleiches Ergebnis.
pub fn build(meshes: &[&Mesh]) -> MeshletGeometry {
    let mut out = MeshletGeometry {
        vertices: Vec::new(),
        indices: Vec::new(),
        descs: Vec::new(),
        ranges: Vec::new(),
        stamp: new_mesh_stamp(),
    };
    for (i, m) in meshes.iter().enumerate() {
        cluster_one(i as u32, m, &mut out);
    }
    out
}

/// Das Ergebnis eines Meshlet-Cull-Laufs: pro Meshlet die Liste
/// sichtbarer Instanz-IDs plus die Indirect-Argumentzeile —
/// gespiegeltes `cs_msl` der GPU. Feldform wie
/// [`crate::gdr::GdrCullResult`], nur sind die Schubladen die Meshlets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshletCullResult {
    /// Fortlaufend kompaktiert: Meshlet `k` belegt
    /// `bases[k] .. bases[k] + capacity[k]`.
    pub list: Vec<u32>,
    /// Listenanfang je Meshlet (Index in `list`).
    pub bases: Vec<u32>,
    /// Kapazitaet je Meshlet = Zahl der Instanzen seines Meshes.
    pub capacity: Vec<u32>,
    /// Indirect-Argumente je Meshlet; `instance_count` = Zahl der
    /// Sichtbaren (die GPU zaehlt per atomicAdd dieselbe Zahl).
    pub args: Vec<GdrArgs>,
}

/// Der Cull-Lauf ueber *(Instanz, Meshlet)*-Paare: erst die Mesh-Huelle
/// der Instanz gegen den Frustum (faellt sie, fallen konservativ alle
/// ihre Meshlets — eine enthaltene Kugel kann dann nicht bleiben); je
/// Meshlet dann Welt-Kugel gegen Frustum und, wenn `hiz` gegeben, das
/// Kugel-AABB-Fenster gegen die Pyramide des Vorschaubilds
/// ([`ScreenWindow::occluded_by`], Zug um Zug wie im Shader).
/// Deterministische Reihenfolge: Instanzen aufsteigend — die Liste je
/// Meshlet traegt aufsteigende Instanz-IDs; die GPU-Fuellung per
/// atomicAdd bleibt als Menge gleich (wie beim Vorbild).
pub fn cull(
    geo: &MeshletGeometry,
    instances: &[GdrInstance],
    view_proj: &Mat4,
    screen: Option<(u32, u32)>,
    hiz: Option<(&HiZPyramid, f32)>,
) -> MeshletCullResult {
    let n_msl = geo.descs.len();
    let frustum = Frustum::from_view_proj(view_proj);
    let mut mesh_count = vec![0u32; geo.ranges.len()];
    for inst in instances {
        debug_assert!(
            (inst.mesh as usize) < geo.ranges.len(),
            "Mesh-Schublade ausserhalb der Tabelle"
        );
        mesh_count[inst.mesh as usize] += 1;
    }
    let mut bases = vec![0u32; n_msl];
    let mut total = 0u32;
    for k in 0..n_msl {
        bases[k] = total;
        total += mesh_count[geo.descs[k].mesh as usize];
    }
    let mut result = MeshletCullResult {
        list: vec![u32::MAX; total as usize],
        bases: bases.clone(),
        capacity: geo
            .descs
            .iter()
            .map(|d| mesh_count[d.mesh as usize])
            .collect(),
        args: geo
            .descs
            .iter()
            .zip(&bases)
            .map(|(d, &b)| GdrArgs {
                index_count: 3 * d.tri_count,
                instance_count: 0,
                first_index: d.index_offset,
                base_vertex: 0,
                first_instance: b,
            })
            .collect(),
    };
    let mut filled = vec![0u32; n_msl];
    for (id, inst) in instances.iter().enumerate() {
        if !frustum.intersects_aabb(inst.center, inst.half) {
            continue;
        }
        let range = &geo.ranges[inst.mesh as usize];
        // Konservative Skalen-Obergrenze der Welt-Matrix (laengste
        // Basis-Spalte) — Zug um Zug wie `scl` im Shader.
        let w = inst.world;
        let scl = w
            .x_axis
            .truncate()
            .length()
            .max(w.y_axis.truncate().length())
            .max(w.z_axis.truncate().length());
        for m in 0..range.n_msl {
            let ki = (range.first_msl + m) as usize;
            let d = &geo.descs[ki];
            let c = (w * d.center.extend(1.0)).truncate();
            let r = d.radius * scl;
            if !frustum.intersects_sphere(c, r) {
                continue;
            }
            if let (Some((pyramid, eps)), Some((sw, sh))) = (hiz, screen) {
                if let Some(win) = ScreenWindow::from_aabb(view_proj, c, Vec3::splat(r), sw, sh) {
                    if win.occluded_by(pyramid, eps) {
                        continue;
                    }
                }
            }
            result.list[(bases[ki] + filled[ki]) as usize] = id as u32;
            filled[ki] += 1;
        }
    }
    for (k, &count) in filled.iter().enumerate() {
        result.args[k].instance_count = count;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;

    fn persp(aspect: f32) -> Mat4 {
        Mat4::perspective_rh(std::f32::consts::FRAC_PI_2, aspect, 0.1, 100.0)
    }

    /// Gitter in der XZ-Ebene bei y=0: `nx × nz` Kacheln der Kanten
    /// `sx × sz`, Mitte im Ursprung. Zwei Dreiecke je Kachel, geteilte
    /// Eckpunkte (indexiert, manifold).
    fn grid(nx: usize, nz: usize, sx: f32, sz: f32) -> Mesh {
        let (w, h) = (nx + 1, nz + 1);
        let mut positions = Vec::new();
        for z in 0..h {
            for x in 0..w {
                positions.push([
                    x as f32 * sx - (nx as f32 * sx) * 0.5,
                    0.0,
                    z as f32 * sz - (nz as f32 * sz) * 0.5,
                ]);
            }
        }
        let mut indices = Vec::new();
        for z in 0..nz {
            for x in 0..nx {
                let a = (z * w + x) as u32;
                let b = a + 1;
                let c = a + w as u32;
                let d = c + 1;
                indices.extend_from_slice(&[a, c, b, b, c, d]);
            }
        }
        let n_verts = positions.len();
        Mesh {
            positions,
            normals: Some(vec![[0.0, 1.0, 0.0]; n_verts]),
            uvs: None,
            indices: Some(indices),
            ..Default::default()
        }
    }

    /// Wuerfel mit harten, getrennten Eckpunkten (24 Positionen,
    /// 6 Faces — wie im Deferred-Test).
    fn cube() -> Mesh {
        let c = 0.3f32;
        let face_quads: [([f32; 3], [[f32; 3]; 4]); 6] = [
            (
                [0.0, 0.0, 1.0],
                [[-c, -c, c], [c, -c, c], [c, c, c], [-c, c, c]],
            ),
            (
                [0.0, 0.0, -1.0],
                [[c, -c, -c], [-c, -c, -c], [-c, c, -c], [c, c, -c]],
            ),
            (
                [1.0, 0.0, 0.0],
                [[c, -c, c], [c, -c, -c], [c, c, -c], [c, c, c]],
            ),
            (
                [-1.0, 0.0, 0.0],
                [[-c, -c, -c], [-c, -c, c], [-c, c, c], [-c, c, -c]],
            ),
            (
                [0.0, 1.0, 0.0],
                [[-c, c, c], [c, c, c], [c, c, -c], [-c, c, -c]],
            ),
            (
                [0.0, -1.0, 0.0],
                [[-c, -c, c], [c, -c, c], [c, -c, -c], [-c, -c, -c]],
            ),
        ];
        let mut pos = Vec::new();
        let mut nrm = Vec::new();
        let mut idx = Vec::new();
        for (n, q) in face_quads {
            let base = pos.len() as u32;
            pos.extend_from_slice(&q);
            nrm.extend_from_slice(&[n; 4]);
            idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        Mesh {
            positions: pos,
            normals: Some(nrm),
            uvs: None,
            indices: Some(idx),
            ..Default::default()
        }
    }

    /// Dreiecks-Multimenge als Bitmuster-Schluessel — Gegenprobe
    /// geschlossen: Verlustring und Doppelung schliessen einander aus.
    fn tri_keys(pos: &[[f32; 3]], indices: &[u32]) -> Vec<[u32; 9]> {
        let mut v: Vec<[u32; 9]> = Vec::new();
        for t in 0..indices.len() / 3 {
            let mut k = [0u32; 9];
            for j in 0..3 {
                let p = pos[indices[t * 3 + j] as usize];
                k[j * 3..j * 3 + 3].copy_from_slice(&[
                    p[0].to_bits(),
                    p[1].to_bits(),
                    p[2].to_bits(),
                ]);
            }
            v.push(k);
        }
        v.sort_unstable();
        v
    }

    fn geo_triangles(geo: &MeshletGeometry) -> Vec<[u32; 9]> {
        let mut v: Vec<[u32; 9]> = Vec::new();
        for d in &geo.descs {
            let idx = &geo.indices
                [d.index_offset as usize..d.index_offset as usize + 3 * d.tri_count as usize];
            for t in 0..d.tri_count as usize {
                let mut k = [0u32; 9];
                for j in 0..3 {
                    let p = geo.vertices[idx[t * 3 + j] as usize].pos;
                    k[j * 3..j * 3 + 3].copy_from_slice(&[
                        p[0].to_bits(),
                        p[1].to_bits(),
                        p[2].to_bits(),
                    ]);
                }
                v.push(k);
            }
        }
        v.sort_unstable();
        v
    }

    fn source_triangles(meshes: &[&Mesh]) -> Vec<[u32; 9]> {
        let mut v = Vec::new();
        for m in meshes {
            let synth;
            let idx: &[u32] = match m.indices.as_deref() {
                Some(v) => v,
                None => {
                    synth = (0..m.positions.len() as u32).collect::<Vec<u32>>();
                    &synth
                }
            };
            v.extend(tri_keys(&m.positions, &idx[..idx.len() / 3 * 3]));
        }
        v.sort_unstable();
        v
    }

    #[test]
    fn wuerfel_klebt_zu_einem_meshlet() {
        let m = cube();
        let meshes = vec![&m];
        let geo = build(&meshes);
        assert_eq!(geo.ranges.len(), 1);
        let d = &geo.descs[0];
        assert_eq!(d.tri_count, 12);
        assert_eq!(d.vertex_count, 24, "harte Kanten: 24 getrennte Eckpunkte");
        assert_eq!(triangles_of(&geo), source_triangles(&meshes));
        for v in &geo.vertices {
            let p = Vec3::from(v.pos);
            assert!((p - d.center).length() <= d.radius + 1e-5);
        }
    }

    fn triangles_of(geo: &MeshletGeometry) -> Vec<[u32; 9]> {
        geo_triangles(geo)
    }

    #[test]
    fn gitter_reisst_in_meshlets_mit_budgets() {
        let g = grid(16, 16, 1.0, 1.0); // 512 Dreiecke
        let meshes = vec![&g];
        let geo = build(&meshes);
        assert!(
            geo.descs.len() >= 16,
            "512/32 = mind. 16 Ballen, waren {}",
            geo.descs.len()
        );
        let sum: u32 = geo.descs.iter().map(|d| d.tri_count).sum();
        assert_eq!(sum, 512, "Dreieck-Erhalt");
        for d in &geo.descs {
            assert!(d.tri_count >= 1 && d.tri_count <= MSL_MAX_TRIS);
            assert!(d.vertex_count >= 3 && d.vertex_count <= MSL_MAX_VERTS);
            assert_eq!(d.mesh, 0);
        }
        assert_eq!(triangles_of(&geo), source_triangles(&meshes));
        assert_eq!(geo.ranges[0].n_msl as usize, geo.descs.len());
    }

    #[test]
    fn build_ist_deterministisch() {
        let a = grid(7, 5, 1.0, 1.0);
        let b = cube();
        let meshes = vec![&a, &b];
        assert_eq!(build(&meshes), build(&meshes));
    }

    #[test]
    fn mehr_meshes_mit_lueckenlosen_bereichen() {
        let g = grid(4, 4, 1.0, 1.0);
        let c = cube();
        let meshes = vec![&g, &c];
        let geo = build(&meshes);
        assert_eq!(geo.ranges.len(), 2);
        assert_eq!(
            geo.ranges[0].first_msl + geo.ranges[0].n_msl,
            geo.ranges[1].first_msl,
            "Bereiche greifen lueckenlos ineinander"
        );
        assert_eq!(
            geo.ranges[1].first_msl + geo.ranges[1].n_msl,
            geo.descs.len() as u32
        );
        assert_eq!(geo.ranges[1].local_min, Vec3::splat(-0.3));
        assert_eq!(geo.ranges[1].local_max, Vec3::splat(0.3));
        assert_eq!(geo.descs[geo.ranges[1].first_msl as usize].mesh, 1);
    }

    fn inst_at(geo: &MeshletGeometry, mesh: usize, world: Mat4) -> GdrInstance {
        let (center, half) = geo.instance_bounds(mesh, &world);
        GdrInstance {
            world,
            center,
            half,
            albedo: [0.5, 0.5, 0.5, 0.0],
            params: [0.4, 0.0, 0.0, 0.0],
            mesh: mesh as u32,
        }
    }

    #[test]
    fn cull_trennt_meshlet_weise_an_einem_koerper() {
        // Gitterwand quer vor der Kamera (Ebene z = -5, Kacheln 0.5),
        // die Pyramide traegt eine mittlere Deckenwand ueber drei
        // Viertel des Schirms: Meshlets, deren Kugel-Fenster ganz in
        // der deckenden Flaeche liegt, fallen; die uebrigen bleiben —
        // bei EINER Instanz. Die Trennung kann nur die Meshlet-
        // Granularitaet sein (der Getrieben-Pfad M5 entscheidet je
        // Instanz und kaeme hier nicht her). Rand-Ballen ragen mit
        // ihrem Fenster ueber den Schirm — from_aabb hält sie
        // konservativ sichtbar, wie im Vorbild.
        let wall = grid(24, 24, 0.5, 0.5);
        let meshes = vec![&wall];
        let geo = build(&meshes);
        let vp = persp(1.0);
        let (sw, sh) = (64u32, 64u32);
        let world = Mat4::from_translation(Vec3::new(0.0, 0.0, -5.0))
            * Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        let inst = inst_at(&geo, 0, world);
        let mut p = HiZPyramid::new(sw, sh);
        let mut depth = vec![1.0f32; (sw * sh) as usize];
        for y in 0..sh {
            for x in sw / 8..7 * sw / 8 {
                depth[(y * sw + x) as usize] = 0.5;
            }
        }
        p.build_from_depth(&depth);
        let r = cull(
            &geo,
            std::slice::from_ref(&inst),
            &vp,
            Some((sw, sh)),
            Some((&p, 1e-4)),
        );
        let n = geo.descs.len();
        let visible = r.args.iter().filter(|a| a.instance_count == 1).count();
        assert!(visible > 0, "freie Meshlets bleiben sichtbar");
        assert!(visible < n, "Meshlets hinter der Wand fallen weg");
        for k in 0..n {
            if r.args[k].instance_count == 1 {
                assert_eq!(r.list[r.bases[k] as usize], 0);
            }
            // Gegenprobe Zug um Zug: culled nur, wenn das Fenster
            // beweisbar ganz in der Deckenwand liegt — und umgekehrt
            // darf ein solches Fenster nicht durchkommen.
            let d = &geo.descs[k];
            let c = (inst.world * d.center.extend(1.0)).truncate();
            let win = ScreenWindow::from_aabb(&vp, c, Vec3::splat(d.radius), sw, sh);
            let covered = win
                .is_some_and(|w| w.x0 >= sw / 8 && w.x0 + w.w <= 7 * sw / 8 && w.near > 0.5 + 1e-4);
            assert_eq!(
                r.args[k].instance_count == 0 && win.is_some(),
                covered,
                "Ballen {k}: Cull-Urteil und Deckenwand-Fenster nicht einig"
            );
        }
        // Indirect-Zeilen: Index-Laengen und Absolut-Offsets stimmen.
        for (k, d) in geo.descs.iter().enumerate() {
            assert_eq!(r.args[k].index_count, 3 * d.tri_count);
            assert_eq!(r.args[k].first_index, d.index_offset);
            assert_eq!(r.args[k].base_vertex, 0);
            assert_eq!(r.args[k].first_instance, r.bases[k]);
            assert_eq!(r.capacity[k], 1);
        }
        // Ohne Pyramide zaehlt jedes Meshlet der Instanz.
        let r2 = cull(&geo, std::slice::from_ref(&inst), &vp, Some((sw, sh)), None);
        assert!(r2.args.iter().all(|a| a.instance_count == 1));
    }

    #[test]
    fn cull_laesst_ausserhalb_des_frustums_alle_ballen_fallen() {
        let g = grid(4, 4, 1.0, 1.0);
        let meshes = vec![&g];
        let geo = build(&meshes);
        let vp = persp(1.0);
        let near = inst_at(&geo, 0, Mat4::from_translation(Vec3::new(0.0, 0.0, -5.0)));
        let far = inst_at(&geo, 0, Mat4::from_translation(Vec3::new(80.0, 0.0, -5.0)));
        let r = cull(&geo, &[near, far], &vp, None, None);
        for k in 0..geo.descs.len() {
            assert_eq!(r.args[k].instance_count, 1, "nur die vordere Instanz");
            assert_eq!(r.capacity[k], 2);
            assert_eq!(r.list[r.bases[k] as usize], 0);
        }
        // Leere Instanzliste: alles null, Basen sauber.
        let r0 = cull(&geo, &[], &vp, None, None);
        assert_eq!(r0.bases.len(), geo.descs.len());
        assert!(r0.args.iter().all(|a| a.instance_count == 0));
        assert_eq!(r0.bases[0], 0);
    }

    #[test]
    fn weltkugel_umschliesst_projizierte_instanz() {
        // Die Welt-Kugel je Meshlet muss die transformierten
        // Meshlet-Vertexe fassen — sonst waere der Cull nicht
        // konservativ (False Negative moeglich).
        let g = grid(5, 5, 1.3, 0.9);
        let meshes = vec![&g];
        let geo = build(&meshes);
        let world = Mat4::from_rotation_z(0.7) * Mat4::from_scale(Vec3::new(2.0, 0.5, 1.0));
        let scl = world
            .x_axis
            .truncate()
            .length()
            .max(world.y_axis.truncate().length())
            .max(world.z_axis.truncate().length());
        for d in &geo.descs {
            let c = (world * d.center.extend(1.0)).truncate();
            let r = d.radius * scl;
            for v in
                &geo.vertices[d.vertex_offset as usize..(d.vertex_offset + d.vertex_count) as usize]
            {
                let p = (world * Vec3::from(v.pos).extend(1.0)).truncate();
                assert!(
                    p.distance(c) <= r + 1e-4,
                    "transformierter Punkt {p:?} ausserhalb der Weltkugel {c:?} r={r}"
                );
            }
        }
        // Und die Instanz-Huelle faengt dieselben transformierten
        // Vertexe (Mesh-Grenze) — die Kugel selbst darf ueber sie
        // hinausragen, entschieden wird je Meshlet-Kugel.
        let (mc, mh) =
            crate::gdr::mesh_bounds(&world, geo.ranges[0].local_min, geo.ranges[0].local_max);
        for v in &geo.vertices {
            let p = (world * Vec3::from(v.pos).extend(1.0)).truncate();
            for k in 0..3 {
                assert!(p[k] >= mc[k] - mh[k] - 1e-4 && p[k] <= mc[k] + mh[k] + 1e-4);
            }
        }
    }

    #[test]
    fn leeres_mesh_und_nicht_indiziertes() {
        let soup = Mesh {
            positions: vec![
                [-1.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 0.0, -1.0],
                [1.0, 0.0, 0.0],
                [3.0, 0.0, 1.0],
            ],
            normals: None,
            uvs: None,
            indices: None,
            ..Default::default()
        };
        let empty = Mesh::default();
        let meshes = vec![&soup, &empty];
        let geo = build(&meshes);
        assert_eq!(geo.ranges[0].n_msl, 1, "zwei Dreiecke, ein Ballen");
        assert_eq!(geo.ranges[1].n_msl, 0, "leeres Mesh ohne Ballen");
        assert_eq!(triangles_of(&geo), source_triangles(&meshes));
        // Die fehlenden Attribute stehen wie im Deferred-Upload.
        assert_eq!(geo.vertices[0].nrm, [0.0, 1.0, 0.0]);
        assert_eq!(geo.vertices[0].uv, [0.0, 0.0]);
    }
}
