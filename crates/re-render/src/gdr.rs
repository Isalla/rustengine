//! Referenz-Kern des GPU-getriebenen Draw-Pfads (M5, Box 3).
//!
//! Der Getrieben-Pfad lässt die GPU entscheiden, was gezeichnet wird:
//! ein Compute-Test je Instanz (Frustum nach [`crate::cull::Frustum`],
//! Okklusion nach [`crate::cull::HiZPyramid`]) sammelt Sichtbare in
//! kompaktierte Listen und zählt die Indirect-Draw-Argumente je Mesh
//! hoch; der Geometrie-Pass zeichnet pro Mesh genau einen
//! Multi-Draw-Indirect-Aufruf. Damit das prüfbar bleibt, lebt dieselbe
//! Entscheidung hier — backend-neutral, deterministisch, headless
//! testbar; die WGSL spiegelt Folge für Folge.
//!
//! Die Bindless-Abweichung (dokumentiert in docs/rendering.md): wgpu
//! kennt kein echtes Bindless. Der portable Ersatz ist die
//! Instanz-Tabelle im Storage-Buffer — Materialwerte liegen je Instanz
//! imselben Buffer, den Vertex-Shader indexiert ansieht; echte
//! Textur-Arrays folgen, sobald Materialien Textur-Slots tragen.

use crate::cull::{Frustum, HiZPyramid};
use glam::{Mat4, Vec3};

/// Eine getriebene Instanz: Welt-Matrix, world-space AABB (vom Aufruhr
/// mit [`mesh_bounds`] konservativ gerechnet), Material-Werte und die
/// Mesh-Schublade, in deren Indirect-Argument sie zeichnet.
///
/// Die Materialfelder entsprechen dem Batch-Uniform des klassischen
/// Pfads (Albedo + Metallic, Roughness + Material-ID/255) — identische
/// Bytes, damit beides dieselben Pixel liefert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GdrInstance {
    pub world: Mat4,
    pub center: Vec3,
    pub half: Vec3,
    pub albedo: [f32; 4],
    pub params: [f32; 4],
    pub mesh: u32,
}

/// Indirect-Draw-Argument eines Meshes — WGSL-Seite `GdrArgs` und
/// Feld-fuer-Feld `wgpu::util::DrawIndexedIndirectArgs` (20 Byte, u32
/// ausser base_vertex). Die GPU schreibt nur `instance_count` (per
/// atomicAdd); den Rest liefert der Aufruhr als Frame-Initial.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GdrArgs {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

/// Eine Indirect-Argument-Zeile als Tupel — dieselben fünf Werte wie
/// [`GdrArgs`] in API-Reihenfolge. So gibt der GPU-Readback
/// (`re_wgpu::Gfx::read_deferred_gdr_args`) die Argumente zurück und
/// Spiegel-Tests vergleichen sie gegen [`GdrArgs`].
pub type GdrArgsRow = (u32, u32, u32, i32, u32);

/// Bildschirm-Fenster des Okklusionstests (Pixel, y von oben) und die
/// naechste NDC-Tiefe (0 = nah, 1 = fern) — beides aus den
/// projizierten Ecken des AABB, Zug-fuer-Zug wie im Shader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScreenWindow {
    pub x0: u32,
    pub y0: u32,
    pub w: u32,
    pub h: u32,
    pub near: f32,
}

impl ScreenWindow {
    /// Projektion des world-space AABB durch `view_proj` auf das
    /// `width×height`-Raster. `None`, wenn keine Okklusions-Pruefung
    /// moeglich ist: eine Ecke hinter der Kamera (clip.w ≤ 0) oder das
    /// Fenster ragt ueber den Rand hinaus — beides haelt konservativ
    /// sichtbar.
    pub fn from_aabb(
        view_proj: &Mat4,
        center: Vec3,
        half: Vec3,
        width: u32,
        height: u32,
    ) -> Option<Self> {
        let (mut mnx, mut mny) = (f32::MAX, f32::MAX);
        let (mut mxx, mut mxy) = (f32::MIN, f32::MIN);
        let mut near = f32::MAX;
        for i in 0..8 {
            let corner = center
                + Vec3::new(
                    if i & 1 == 0 { -half.x } else { half.x },
                    if i & 2 == 0 { -half.y } else { half.y },
                    if i & 4 == 0 { -half.z } else { half.z },
                );
            let clip = view_proj * corner.extend(1.0);
            if clip.w <= 0.0 {
                return None; // ueberschneidet die Kameraebene
            }
            let ndc = clip.truncate() / clip.w;
            mnx = mnx.min(ndc.x);
            mxx = mxx.max(ndc.x);
            mny = mny.min(ndc.y);
            mxy = mxy.max(ndc.y);
            near = near.min(ndc.z);
        }
        // NDC -> Pixel mit Framebuffer-Zaehlung (y von oben): ndc.y=+1
        // ist die oberste Zeile.
        let fx0 = (mnx * 0.5 + 0.5) * width as f32;
        let fx1 = (mxx * 0.5 + 0.5) * width as f32;
        let fy0 = (0.5 - mxy * 0.5) * height as f32;
        let fy1 = (0.5 - mny * 0.5) * height as f32;
        if fx0 < 0.0 || fy0 < 0.0 || fx1 > width as f32 || fy1 > height as f32 {
            return None; // partly offscreen — conservative: keep visible
        }
        let (x0, x1) = (
            fx0.floor().max(0.0) as u32,
            fx1.ceil().min(width as f32) as u32,
        );
        let (y0, y1) = (
            fy0.floor().max(0.0) as u32,
            fy1.ceil().min(height as f32) as u32,
        );
        Some(Self {
            x0,
            y0,
            w: (x1.saturating_sub(x0)).max(1),
            h: (y1.saturating_sub(y0)).max(1),
            near,
        })
    }

    /// Gespiegeltes Okklusionsurteil fuer dieses Fenster: konservatives
    /// Tiefenbeweis wie im Shader — auf dem Level aus der Fenstergroesse
    /// (ungeclamped, die Pyramide claendert intern; die GPU nimmt
    /// `min(level, max_mip)`) AND ueber das deckende Texel-Rechteck,
    /// dann Stufe fuer Stufe tiefer, bis Level 0 pixelgenau. Ein
    /// Scheitern auf irgendeiner Stufe haelt sichtbar; Fenster ueber
    /// 4096 Pixel werden auf Level 0 nicht bewiesen (konservativ
    /// sichtbar wie die GPU). `epsilon` negativ als Marge gegen
    /// Selbst-Okklusion durch die eigene Tiefe im Pyramiden-Entstehungsbild.
    pub fn occluded_by(&self, hiz: &HiZPyramid, epsilon: f32) -> bool {
        let limit = self.near + epsilon;
        let max_level = (hiz.level_count() - 1).min(13);
        let mut m = HiZPyramid::level_for_size(self.w, self.h).min(max_level);
        let mut occl = true;
        while occl && m >= 1 {
            let tx0 = self.x0 >> m;
            let ty0 = self.y0 >> m;
            let tx1 = (self.x0 + self.w - 1) >> m;
            let ty1 = (self.y0 + self.h - 1) >> m;
            let mut all = true;
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    if hiz.min_depth_in(m, tx, ty, tx + 1, ty + 1) > limit {
                        all = false;
                    }
                }
            }
            occl = all;
            m -= 1;
        }
        if occl {
            if u64::from(self.w) * u64::from(self.h) > 4096 {
                occl = false;
            } else {
                let mut all0 = true;
                for dy in 0..self.h {
                    for dx in 0..self.w {
                        let px = self.x0 + dx;
                        let py = self.y0 + dy;
                        if hiz.min_depth_in(0, px, py, px + 1, py + 1) > limit {
                            all0 = false;
                        }
                    }
                }
                occl = all0;
            }
        }
        occl
    }
}

/// Konservatives world-space AABB eines Meshes: die lokal-achsenden
/// Ecken der Positionshuelle durch `world` geschickt, Min/Max der
/// Bild-Ecken. identische Eckreihenfolge wie im Upload des
/// Getrieben-Pfads — die GPU bekommt nur das Ergebnis.
pub fn mesh_bounds(world: &Mat4, local_min: Vec3, local_max: Vec3) -> (Vec3, Vec3) {
    let mut mn = Vec3::splat(f32::MAX);
    let mut mx = Vec3::splat(f32::MIN);
    for i in 0..8 {
        let corner = world
            * Vec3::new(
                if i & 1 == 0 { local_min.x } else { local_max.x },
                if i & 2 == 0 { local_min.y } else { local_max.y },
                if i & 4 == 0 { local_min.z } else { local_max.z },
            )
            .extend(1.0);
        // Vec3::new aus homogen: perspektivische Welt-Matrizen sind hier
        // affine (w = 1); die Homogenie teilt der Aufruhr vorab aus.
        mn = mn.min(corner.truncate());
        mx = mx.max(corner.truncate());
    }
    ((mn + mx) * 0.5, (mx - mn) * 0.5)
}

/// Das Ergebnis eines Cull-Laufs: pro Mesh die fortlaufende Liste
/// sichtbarer Instanz-IDs plus die Indirect-Argumente mit der Zahl der
/// Sichtbaren — gespiegeltes `cs_gdr` der GPU.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GdrCullResult {
    /// Fortlaufend kompaktiert: Mesh `m` belegt die Positionen
    /// `bases[m] .. bases[m] + capacity[m]`.
    pub list: Vec<u32>,
    /// Listenanfang je Mesh (Index in `list`).
    pub bases: Vec<u32>,
    /// Kapazitaet je Mesh (Zahl der Instanzen dieses Meshes).
    pub capacity: Vec<u32>,
    /// Indirect-Argumente je Mesh; `instance_count` = Zahl der
    /// Sichtbaren (die GPU zaehlt per atomicAdd dieselbe Zahl).
    pub args: Vec<GdrArgs>,
}

/// Frame-Initial der Indirect-Argumente: Index-Laengen vom Upload,
/// Sichtbaren-Zaehler null und `first_instance` = Listenanfang des
/// Meshes — exakt das, was der Aufruhr pro Frame in den Args-Buffer
/// schreibt, bevor die Compute-Stage zaehlt. Der Shader liest seine
/// Listenstelle ueber `instance_index`, das die API mit
/// `first_instance` versieht; die Basis spart damit jede
/// Mesh-abhaengige Uniform.
pub fn initial_args(index_counts: &[u32], bases: &[u32]) -> Vec<GdrArgs> {
    index_counts
        .iter()
        .zip(bases)
        .map(|(&n, &b)| GdrArgs {
            index_count: n,
            instance_count: 0,
            first_index: 0,
            base_vertex: 0,
            first_instance: b,
        })
        .collect()
}

/// Der Cull-Lauf ueber die Instanz-Tabelle: erst Frustum (Konservativ,
/// ohne False Negatives), dann — wenn `hiz` gegeben ist — Okklusion
/// gegen die Pyramide des Vorschaubilds. Deterministische Reihenfolge
/// (Instanz-Reihenfolge), damit die GPU-Fassung als Menge vergleichbar
/// bleibt, obwohl sie per atomicAdd kompaktiert.
pub fn cull(
    instances: &[GdrInstance],
    index_counts: &[u32],
    view_proj: &Mat4,
    screen: Option<(u32, u32)>,
    hiz: Option<(&HiZPyramid, f32)>,
) -> GdrCullResult {
    let n_mesh = index_counts.len();
    let frustum = Frustum::from_view_proj(view_proj);
    let mut capacity = vec![0u32; n_mesh];
    for inst in instances {
        let m = inst.mesh as usize;
        debug_assert!(m < n_mesh, "Mesh-Schublade ausserhalb der Tabelle");
        capacity[m] += 1;
    }
    let mut bases = vec![0u32; n_mesh];
    let mut total = 0u32;
    for m in 0..n_mesh {
        bases[m] = total;
        total += capacity[m];
    }
    let mut result = GdrCullResult {
        list: vec![u32::MAX; total as usize],
        bases: bases.clone(),
        capacity,
        args: initial_args(index_counts, &bases),
    };
    let mut filled = vec![0u32; n_mesh];
    for (id, inst) in instances.iter().enumerate() {
        let m = inst.mesh as usize;
        if !frustum.intersects_aabb(inst.center, inst.half) {
            continue;
        }
        if let (Some((pyramid, eps)), Some((sw, sh))) = (hiz, screen) {
            if let Some(win) = ScreenWindow::from_aabb(view_proj, inst.center, inst.half, sw, sh) {
                if win.occluded_by(pyramid, eps) {
                    continue;
                }
            }
        }
        result.list[(bases[m] + filled[m]) as usize] = id as u32;
        filled[m] += 1;
    }
    for (m, &count) in filled.iter().enumerate() {
        result.args[m].instance_count = count;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn persp(aspect: f32) -> Mat4 {
        Mat4::perspective_rh(std::f32::consts::FRAC_PI_2, aspect, 0.1, 100.0)
    }

    fn inst(mesh: u32, x: f32) -> GdrInstance {
        GdrInstance {
            world: Mat4::from_translation(Vec3::new(x, 0.0, -5.0)),
            center: Vec3::new(x, 0.0, -5.0),
            half: Vec3::splat(0.5),
            albedo: [0.6, 0.6, 0.6, 0.0],
            params: [0.4, 0.0, 0.0, 0.0],
            mesh,
        }
    }

    #[test]
    fn frustum_cull_haelt_sichtbare_verwirft_draussen() {
        let vp = persp(1.0);
        let list = [inst(0, 0.0), inst(0, 50.0), inst(1, -0.5), inst(0, 0.0)];
        let r = cull(&list, &[36, 12], &vp, None, None);
        assert_eq!(r.args[0].instance_count, 2, "zwei von Mesh 0 sichtbar");
        assert_eq!(r.args[1].instance_count, 1);
        assert_eq!(r.args[0].index_count, 36);
        // Liste traegt Instanz-IDs in Laufreihenfolge; die Kapazitaet
        // des Meshes bleibt hinter den Sichtbaren moglichst unbefuelle.
        assert_eq!(&r.list[0..2], &[0, 3]);
        assert_eq!(r.list[2], u32::MAX, "Mesh 0 lasst eine Stelle leer");
        assert_eq!(r.list[3], 2, "Mesh 1 fuellt nur eine Stelle");
        assert_eq!(r.bases, vec![0, 3]);
        assert_eq!(r.capacity, vec![3, 1]);
    }

    #[test]
    fn cull_is_deterministisch_ueber_wiederholungen() {
        let vp = persp(1.6);
        let list: Vec<_> = (0..64)
            .map(|i| inst(i % 3, ((i as f32) * 0.37).rem_euclid(12.0) - 6.0))
            .collect();
        let a = cull(&list, &[10, 20, 30], &vp, Some((64, 40)), None);
        let b = cull(&list, &[10, 20, 30], &vp, Some((64, 40)), None);
        assert_eq!(a, b);
    }

    #[test]
    fn bounds_umschliessen_rotierte_box_konservativ() {
        // 30° um Z: die achsendrehte Huelle muss alle 8 Eckpunkte fassen.
        let world = Mat4::from_rotation_z(std::f32::consts::FRAC_PI_6)
            * Mat4::from_translation(Vec3::X * 3.0);
        let mn = Vec3::new(-0.5, -1.0, -2.0);
        let mx = Vec3::new(0.5, 1.0, 2.0);
        let (c, h) = mesh_bounds(&world, mn, mx);
        for i in 0..8 {
            let corner = (world
                * Vec3::new(
                    if i & 1 == 0 { mn.x } else { mx.x },
                    if i & 2 == 0 { mn.y } else { mx.y },
                    if i & 4 == 0 { mn.z } else { mx.z },
                )
                .extend(1.0))
            .truncate();
            for k in 0..3 {
                assert!(
                    (corner[k] - c[k]).abs() <= h[k] + 1e-5,
                    "Ecke {corner:?} ausserhalb der Huelle {c:?}±{h:?}"
                );
            }
        }
    }

    #[test]
    fn okklusion_verdeckt_hinter_wand_und_laesst_freies_durch() {
        let vp = persp(1.0);
        let (sw, sh) = (64u32, 64u32);
        // Pyramide: linke Bildschirmhaelfte Wand mit Tiefe 0.5.
        let mut p = HiZPyramid::new(sw, sh);
        let mut depth = vec![1.0; (sw * sh) as usize];
        for y in 0..sh {
            for x in 0..sw / 2 {
                depth[(y * sw + x) as usize] = 0.5;
            }
        }
        p.build_from_depth(&depth);
        // Zwei Naeheltern bei z-NDC 0.6: links hinter der Wand, rechts frei.
        let win_left =
            ScreenWindow::from_aabb(&vp, Vec3::new(-1.6, 0.0, -5.0), Vec3::splat(0.2), sw, sh)
                .expect("ganz im Bild");
        let win_right =
            ScreenWindow::from_aabb(&vp, Vec3::new(1.6, 0.0, -5.0), Vec3::splat(0.2), sw, sh)
                .expect("ganz im Bild");
        assert!(
            win_left.near > 0.5,
            "Hinter der Wand: {:+.3} > 0.5",
            win_left.near
        );
        assert!(win_left.occluded_by(&p, 1e-4), "hinter Wand verdeckt");
        assert!(!win_right.occluded_by(&p, 1e-4), "neben der Wand frei");
        // Und der Cull-Lauf nutzt beides: links faellt weg, rechts bleibt.
        let mut hidden = inst(0, -1.6);
        hidden.half = Vec3::splat(0.2);
        let mut open = inst(0, 1.6);
        open.half = Vec3::splat(0.2);
        let r = cull(
            &[hidden, open],
            &[12],
            &vp,
            Some((sw, sh)),
            Some((&p, 1e-4)),
        );
        assert_eq!(r.args[0].instance_count, 1);
        assert_eq!(r.list[r.bases[0] as usize], 1, "nur das freie Objekt");
        // Ohne Pyramide zaehlen beide.
        let r2 = cull(&[hidden, open], &[12], &vp, Some((sw, sh)), None);
        assert_eq!(r2.args[0].instance_count, 2);
    }

    #[test]
    fn fenster_am_rand_und_hinter_kamera_bleiben_sichtbar() {
        let vp = persp(1.0);
        // Half out of frame: from_aabb returns None (conservative).
        let edge =
            ScreenWindow::from_aabb(&vp, Vec3::new(3.6, 0.0, -1.2), Vec3::splat(0.5), 64, 64);
        assert!(edge.is_none(), "ueber den Rand: kein Okklusions-Beweis");
        // Ueberschneidet die Kameraebene (center z = -0.05 inside near):
        let cross =
            ScreenWindow::from_aabb(&vp, Vec3::new(0.0, 0.0, -0.05), Vec3::splat(0.2), 64, 64);
        assert!(cross.is_none(), "Kameraebene: kein Okklusions-Beweis");
    }

    #[test]
    fn leere_tabellen_sind_sauber() {
        let vp = persp(1.0);
        let r = cull(&[], &[], &vp, None, None);
        assert!(r.list.is_empty() && r.args.is_empty() && r.bases.is_empty());
        let i0 = initial_args(&[6, 3], &[0, 6]);
        assert_eq!(i0[0].index_count, 6);
        assert_eq!(i0[0].first_instance, 0);
        assert_eq!(i0[1].instance_count, 0);
        assert_eq!(i0[1].first_instance, 6);
    }
}
