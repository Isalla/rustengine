//! Pose-System (Animation Box B): Animatoren als ECS-Komponenten, die
//! der [`Schedule`](re_ecs::Schedule) jeden Frame zu Gelenk-Matrizen
//! rechnet — dem Fütterungspfad des GPU-Skinning in `re-wgpu`.
//!
//! Der CPU-Kern [`re_core::anim`] (Box A) bleibt die einzige
//! Pose-Instanz; dieses Modul hebt ihn nur in die Welt: ein
//! [`PoseRig`] trägt Skelett-Instanz, [`Animator`] und Qualitätsstufe,
//! das [`PoseSystem`] schiebt jeden Frame die Zeit vor und schreibt
//! die Bone-Space-Matrizen in die Komponente.
//!
//! Bone-Matrix-Doktrin (Linear Blend Skinning, glTF-kompatibel):
//!
//! * `bones[i] = global_i · inverse(bind_global_i)` — die Matrizen
//!   führen aus der Bind-Pose in die aktuelle Pose; ein Vertex
//!   rechnet `pos' = (Σ wₖ · bones[jₖ]) · pos`.
//! * [`blend_bone`] ist DER Referenzkern: GPU (WGSL) und jede
//!   CPU-Route müssen Zug um Zug spiegeln (Paritäts-Doktrin); er
//!   summiert in Einfluss-Reihenfolge (0,1,2,3) — auch die GPU.
//! * Das System rechnet rein deterministisch: gleiche Eingaben,
//!   bitgleiche Matrizen (Tor).
//!
//! Qualitätsstufen-Routing (Plan §8: „die Stufen teilen Transform
//! und Zustandsmaschine"): der Animator läuft in ALLEN Stufen —
//! derselbe Takt, dieselbe Pose; ab `T2` (Billboard-Zone) schreibt
//! das System keine Bone-Matrizen mehr, der Draw-Pfad wechselt auf
//! das Billboard-Batch. So holt ein Übergang `T1 → T2` die Figur
//! nicht aus dem Takt. [`PoseRig::draw_route`] ist die Weiche.

use std::collections::BTreeMap;

use glam::{Mat4, Vec4};
use re_core::anim::{Animator, Pose};
use re_core::animation::Animation;
use re_core::id::AnimationId;
use re_core::skeleton::Skeleton;
use re_ecs::System;

use crate::tier::Tier;

/// Eine animierte Instanz: Skelett (aus der Library kopiert — die
/// Szene instanziert, der Kern editiert nicht), Zustandsmaschine
/// und die letzte Gelenk-Matrix-Ausgabe.
#[derive(Clone, Debug)]
pub struct PoseRig {
    pub skeleton: Skeleton,
    pub animator: Animator,
    /// Aktuelle Qualitätsstufe (der App-Pfad schreibt sie aus den
    /// `TierChange`-Ereignissen der Partition).
    pub tier: Tier,
    /// Bone-Space-Matrizen, eine je Gelenk — der Skin-Fütterungspfad
    /// (`DrawBatch::bones`). Vor dem ersten System-Lauf leer.
    pub bones: Vec<Mat4>,
}

impl PoseRig {
    pub fn new(skeleton: Skeleton, clip: AnimationId) -> Self {
        Self {
            skeleton,
            animator: Animator::new(clip),
            tier: Tier::T0,
            bones: Vec::new(),
        }
    }

    /// Draw-Weiche nach Stufe (Plan §8): `T0`/`T1` häuten das Mesh
    /// (Linear Blend Skinning), ab `T2` zeichnet der Aufrufer das
    /// Billboard — bei unveränderter Zustandsmaschine.
    pub fn draw_route(&self) -> DrawRoute {
        match self.tier {
            Tier::T0 | Tier::T1 => DrawRoute::Skinned,
            _ => DrawRoute::Billboard,
        }
    }
}

/// Wie zeichnet der Aufrufer diese Instanz?
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawRoute {
    /// Skinned-Mesh-Batch (`bones` füttern!).
    Skinned,
    /// Billboard-Batch (`sprite: Some(..)`), die Pose braucht kein
    /// Skelett mehr auf der GPU.
    Billboard,
}

/// Lineare Blend-Skinning-Mischung eines Vertex — der Referenzkern,
/// den die WGSL-Seite Zug um Zug spiegelt. Leere/ungültige
/// Einflüsse (Joint-Index jenseits `bones`) zählen nicht; summiert
/// wird streng in Reihenfolge 0..3.
pub fn blend_bone(joints: [u16; 4], weights: [f32; 4], bones: &[Mat4]) -> Mat4 {
    let mut acc = Mat4::ZERO;
    let mut any = false;
    for k in 0..4 {
        let w = weights[k];
        let j = joints[k] as usize;
        if w == 0.0 || j >= bones.len() {
            continue;
        }
        // glam skaliert Spalte für Spalte — exakt die Zugfolge, die
        // auch der Shader addiert (`bones.m[j] * w`).
        acc += bones[j] * w;
        any = true;
    }
    // Ohne gültigen Einfluss: Identität — der Vertex bleibt, wie er
    // ist (Gewicht-0-Vertex = unhäutbarer Anteil des Meshes).
    if any {
        acc
    } else {
        Mat4::IDENTITY
    }
}

/// Ein Vertex durch die gemischte Bone-Matrix (Homogenteil w=1).
pub fn skin_vertex(joints: [u16; 4], weights: [f32; 4], bones: &[Mat4], pos: [f32; 3]) -> [f32; 3] {
    let p = blend_bone(joints, weights, bones) * Vec4::new(pos[0], pos[1], pos[2], 1.0);
    // Affine Bone-Matrizen: w bleibt 1 — gerundet zurückgegeben.
    [p.x, p.y, p.z]
}

/// Das System: schiebt jeden Animator vor und schreibt die
/// Bone-Matrizen. Es hält dazu die Clip-Bibliothek als eigene Kopie
/// — die Skelette wohnen in den Komponenten, die Animations-Maps
/// sind klein und werden beim Aufbau übergeben.
pub struct PoseSystem {
    animations: BTreeMap<AnimationId, Animation>,
}

impl PoseSystem {
    pub fn new(animations: BTreeMap<AnimationId, Animation>) -> Self {
        Self { animations }
    }

    /// Bone-Space-Matrizen einer Pose (Referenz-Kern, auch für
    /// CPU-Deformation und Paritätstore): `global · inverse(bind)`.
    pub fn bone_matrices(skel: &Skeleton, pose: &Pose) -> Vec<Mat4> {
        let now = pose.globals(skel);
        let bind = Pose::bind(skel).globals(skel);
        now.iter()
            .zip(&bind)
            .map(|(g, b)| g.to_mat4() * b.to_mat4().inverse())
            .collect()
    }
}

impl System for PoseSystem {
    fn name(&self) -> &str {
        "pose"
    }

    fn update(&mut self, world: &mut re_ecs::World, dt: f32) {
        let anims = &self.animations;
        world.for_each_mut::<PoseRig>(|_e, rig| {
            // Zustandsmaschine läuft in jeder Stufe — §8: geteilter
            // Takt, geteilte Pose.
            rig.animator.step(dt);
            if rig.draw_route() != DrawRoute::Skinned {
                return; // Billboard-Zone: keine Bone-Rechenarbeit.
            }
            let pose = rig.animator.pose(&rig.skeleton, anims);
            rig.bones = Self::bone_matrices(&rig.skeleton, &pose);
        });
    }
}

// ── Tore ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use re_core::animation::{ChannelPath, KeyValue, Space, Target};
    use re_core::transform::Transform;
    use re_ecs::{Schedule, World};
    use std::collections::BTreeMap;

    fn tr(x: f32, y: f32, z: f32) -> Transform {
        Transform::from_parts(
            glam::Vec3::new(x, y, z),
            Default::default(),
            glam::Vec3::ONE,
        )
    }

    /// Zweiknochen-Arm (wie das Kern-Vorbild): Schulter → Elle → Hand.
    fn arm() -> Skeleton {
        let mut sk = Skeleton::new("arm");
        let sh = sk.add_joint("Shoulder", None, tr(0.0, 1.0, 0.0));
        let el = sk.add_joint("Elbow", Some(sh), tr(0.0, -1.0, 0.0));
        sk.add_joint("Hand", Some(el), tr(0.0, -1.0, 0.0));
        sk
    }

    /// Clip: Schulter rotiert in 1 s von 0° auf 90° um Z (absolut).
    fn swing() -> Animation {
        let mut a = Animation::new("swing");
        let q0 = KeyValue::Quat([0.0, 0.0, 0.0, 1.0]);
        let q1 = KeyValue::Quat([
            0.0,
            0.0,
            (std::f32::consts::FRAC_PI_4).sin(),
            (std::f32::consts::FRAC_PI_4).cos(),
        ]);
        let ch = a.get_or_create(Target::Joint("Shoulder".into()), ChannelPath::Rotation);
        ch.space = Space::Absolute;
        ch.set_key(0.0, q0);
        ch.set_key(1.0, q1);
        a
    }

    fn world_with(rig: PoseRig) -> World {
        let mut w = World::new();
        let e = w.spawn();
        w.insert(e, rig);
        w
    }

    fn only_rig(w: &World) -> PoseRig {
        let mut got = None;
        w.for_each::<PoseRig>(|_e, r| got = Some(r.clone()));
        got.expect("eine Rig-Entität")
    }

    #[test]
    fn bind_pose_zaehlt_identitaeten() {
        // Unbekannter Clip => Pose bleibt Bind => Bone-Matrix Identität.
        let mut w = world_with(PoseRig::new(arm(), AnimationId(999)));
        let mut sys = Schedule::new();
        sys.add(PoseSystem::new(BTreeMap::new()));
        sys.run(&mut w, 0.5);
        let rig = only_rig(&w);
        assert_eq!(rig.bones.len(), 3);
        for (i, m) in rig.bones.iter().enumerate() {
            assert_eq!(*m, Mat4::IDENTITY, "Gelenk {i} nicht in Bind-Pose");
        }
    }

    #[test]
    fn clip_bewegt_kette_erwartungsgemaess() {
        let mut clips = BTreeMap::new();
        clips.insert(AnimationId(1), swing());
        let mut w = world_with(PoseRig::new(arm(), AnimationId(1)));
        let mut sys = Schedule::new();
        sys.add(PoseSystem::new(clips));
        sys.run(&mut w, 0.5); // halbe Zeit => halber Winkel (linear)
        let rig = only_rig(&w);
        // Schulter: global = T(0,1,0)·R(45°), bind ebenso mit R=0.
        let rot45 = glam::Quat::from_rotation_z(std::f32::consts::FRAC_PI_4);
        let want_sh = tr(0.0, 1.0, 0.0).to_mat4()
            * Mat4::from_quat(rot45)
            * tr(0.0, 1.0, 0.0).to_mat4().inverse();
        for (a, b) in rig.bones[0]
            .to_cols_array()
            .iter()
            .zip(want_sh.to_cols_array())
        {
            assert!((a - b).abs() < 1e-5, "Schulter-Matrix drifft: {a} vs {b}");
        }
        // Elle: relativ zur rotierten Schulter bleibt sie sich selbst
        // treu — Bone-Matrix wieder pure Rotation um Z an ihrem Ort.
        assert_ne!(rig.bones[1], Mat4::IDENTITY, "Elbe unbewegt?");
    }

    #[test]
    fn stufen_teilen_den_takt_kein_bone_fuer_billboards() {
        // §8-Routing: T2-Instanzen laufen im selben Takt weiter,
        // bekommen aber keine Bone-Matrizen (Billboard-Draw).
        let mut clips = BTreeMap::new();
        clips.insert(AnimationId(1), swing());
        let mut w = World::new();
        let a = w.spawn();
        w.insert(a, PoseRig::new(arm(), AnimationId(1)));
        let mut far = PoseRig::new(arm(), AnimationId(1));
        far.tier = Tier::T2;
        let b = w.spawn();
        w.insert(b, far);
        let mut sys = Schedule::new();
        sys.add(PoseSystem::new(clips));
        for _ in 0..4 {
            sys.run(&mut w, 0.25);
        }
        let ra = w.get::<PoseRig>(a).unwrap();
        let rb = w.get::<PoseRig>(b).unwrap();
        assert_eq!(ra.animator.t, rb.animator.t, "Takt gespalten");
        assert!(!ra.bones.is_empty(), "T0 ohne Bones");
        assert!(rb.bones.is_empty(), "T2 schreibt Bones (sollte Billboard)");
        assert_eq!(ra.draw_route(), DrawRoute::Skinned);
        assert_eq!(rb.draw_route(), DrawRoute::Billboard);
    }

    #[test]
    fn zwei_laeufe_bitgleich() {
        let build = || {
            let mut clips = BTreeMap::new();
            clips.insert(AnimationId(1), swing());
            let mut w = world_with(PoseRig::new(arm(), AnimationId(1)));
            let mut sys = Schedule::new();
            sys.add(PoseSystem::new(clips));
            for k in 1..=7 {
                sys.run(&mut w, 0.1 * k as f32);
            }
            only_rig(&w)
                .bones
                .iter()
                .flat_map(|m| m.to_cols_array())
                .map(|v| v.to_bits())
                .collect::<Vec<_>>()
        };
        assert_eq!(build(), build(), "Pose-Rekurrenz gebrochen");
    }

    #[test]
    fn blend_kern_ignoriert_leere_und_fremde_einfluesse() {
        let bones = vec![
            Mat4::from_translation(glam::Vec3::X),
            Mat4::from_translation(glam::Vec3::Y),
        ];
        // Nur Einfluss 0 zählt (Gewicht 1), Rest 0.
        let m = blend_bone([0, 1, 2, 9], [1.0, 0.0, 0.5, 0.5], &bones);
        assert_eq!(m, bones[0], "Null-Gewichte sollten rausfallen");
        // Joint jenseits der Liste: übersprungen.
        let m2 = blend_bone([9, 0, 0, 0], [1.0, 0.0, 0.0, 0.0], &bones);
        assert_eq!(m2, Mat4::IDENTITY, "fremder Jointindex sollte ignorieren");
        let v = skin_vertex([0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0], &bones, [1.0, 2.0, 3.0]);
        assert_eq!(v, [2.0, 2.0, 3.0]);
    }
}
