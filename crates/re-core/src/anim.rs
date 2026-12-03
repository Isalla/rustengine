//! Runtime pose evaluation on top of the clip data (`animation` +
//! `skeleton`): sampling a clip into a joint pose, blending poses,
//! override layers with joint masks, and CCD inverse kinematics.
//!
//! Determinism contract (same doctrine as the other CPU cores): fixed-step
//! time, pure `glam` arithmetic, no randomness. Keyframe interpolation keeps
//! using `KeyValue::lerp` (slerp for rotations); pose *blends* use
//! shortest-arc normalized lerp, and the IK builds its align rotations with
//! `Quat::from_rotation_arc` (square roots and cross products only — no
//! transcendental at runtime). Evaluation stays a pure function of
//! (skeleton, clip library, animator state) — the precondition for a
//! scrubbable editor timeline and for offline rendering.

use std::collections::BTreeMap;

use glam::{Mat4, Quat, Vec3};

use crate::animation::{Animation, ChannelPath, KeyValue, Space, Target};
use crate::id::AnimationId;
use crate::skeleton::Skeleton;
use crate::transform::Transform;

/// A full local pose of a skeleton: one `Transform` per joint, index-aligned
/// with `Skeleton::joints`.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub local: Vec<Transform>,
}

impl Pose {
    /// The bind pose straight from the skeleton.
    pub fn bind(skel: &Skeleton) -> Self {
        Self {
            local: skel.joints.iter().map(|j| j.local).collect(),
        }
    }

    pub fn len(&self) -> usize {
        self.local.len()
    }

    pub fn is_empty(&self) -> bool {
        self.local.is_empty()
    }

    pub fn joint(&self, i: usize) -> Option<Transform> {
        self.local.get(i).copied()
    }

    /// Global transform per joint under this pose. Same composition as
    /// `Skeleton::global_transform` (parent-before-child joint order is a
    /// standing invariant of `add_joint`), but pose-driven and iterative.
    pub fn globals(&self, skel: &Skeleton) -> Vec<Transform> {
        let n = self.local.len().min(skel.joints.len());
        let mut g: Vec<Transform> = Vec::with_capacity(n);
        for i in 0..n {
            g.push(match skel.joints[i].parent {
                Some(p) if p < n => g[p].then(&self.local[i]),
                _ => self.local[i],
            });
        }
        g
    }

    /// Write every `Target::Joint` channel of `anim` (sampled at `t`, loop
    /// wrapped) into the pose, honoring each channel's `Space`.
    /// `Target::Node` channels belong to scene evaluation and are skipped.
    pub fn apply_clip(&mut self, skel: &Skeleton, anim: &Animation, t: f32) {
        let t = wrap_time(anim, t);
        for ch in &anim.channels {
            let Target::Joint(name) = &ch.target else {
                continue;
            };
            let Some(i) = skel.joint_by_name(name) else {
                continue;
            };
            let Some(slot) = self.local.get_mut(i) else {
                continue;
            };
            let Some(v) = ch.sample(t) else {
                continue;
            };
            let bind = skel.joints[i].local;
            *slot = apply_component(*slot, bind, ch.space, ch.path, v);
        }
    }

    /// Blend toward `other` in place: `w = 0` keeps everything, `w = 1`
    /// takes `other` wholesale.
    pub fn blend_toward(&mut self, other: &Pose, w: f32) {
        let n = self.local.len().min(other.local.len());
        for i in 0..n {
            self.local[i] = blend_transform(self.local[i], other.local[i], w);
        }
    }
}

/// Blend two poses: `w = 0` keeps `a`, `w = 1` takes `b`.
pub fn blend(a: &Pose, b: &Pose, w: f32) -> Pose {
    let n = a.local.len().min(b.local.len());
    Pose {
        local: (0..n)
            .map(|i| blend_transform(a.local[i], b.local[i], w))
            .collect(),
    }
}

/// Per-component linear blend with shortest-arc normalized quaternion lerp.
fn blend_transform(a: Transform, b: Transform, w: f32) -> Transform {
    let lerp3 = |x: [f32; 3], y: [f32; 3]| {
        [
            x[0] + (y[0] - x[0]) * w,
            x[1] + (y[1] - x[1]) * w,
            x[2] + (y[2] - x[2]) * w,
        ]
    };
    let qa = a.rotation_quat();
    let mut qb = b.rotation_quat();
    if qa.dot(qb) < 0.0 {
        // The double cover must not take the long way round.
        qb = -qb;
    }
    let m = qa.lerp(qb, w);
    let q = if m.length_squared() > 0.0 {
        m.normalize()
    } else {
        qb
    };
    Transform {
        translation: lerp3(a.translation, b.translation),
        rotation: q.to_array(),
        scale: lerp3(a.scale, b.scale),
    }
}

/// Which joints a layer is allowed to drive.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum LayerMask {
    /// Every joint of the skeleton.
    #[default]
    All,
    /// Only the listed joint indices (e.g. the upper body for an "aim").
    Joints(Vec<usize>),
}

/// An override layer above the base animation. `weight = 0` is inert,
/// `weight = 1` lets the layer's clip drive its masked joints wholesale.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub clip: AnimationId,
    /// Local playhead; `step` advances it by `speed * dt`.
    pub t: f32,
    pub speed: f32,
    pub weight: f32,
    pub mask: LayerMask,
}

impl Layer {
    pub fn new(clip: AnimationId) -> Self {
        Self {
            clip,
            t: 0.0,
            speed: 1.0,
            weight: 1.0,
            mask: LayerMask::All,
        }
    }

    pub fn step(&mut self, dt: f32) {
        self.t += self.speed * dt;
    }

    fn drives(&self, joint: usize) -> bool {
        match &self.mask {
            LayerMask::All => true,
            LayerMask::Joints(v) => v.contains(&joint),
        }
    }
}

impl Pose {
    /// Blend every masked joint toward the layer's clip pose by `weight`.
    /// A missing clip or zero weight leaves the pose untouched.
    pub fn apply_layer(
        &mut self,
        skel: &Skeleton,
        animations: &BTreeMap<AnimationId, Animation>,
        layer: &Layer,
    ) {
        let w = layer.weight.clamp(0.0, 1.0);
        if w <= 0.0 {
            return;
        }
        let Some(anim) = animations.get(&layer.clip) else {
            return;
        };
        let mut target = Pose::bind(skel);
        target.apply_clip(skel, anim, layer.t);
        for (i, slot) in self.local.iter_mut().enumerate() {
            if w >= 1.0 && layer.drives(i) {
                *slot = target.local[i];
            } else if layer.drives(i) {
                *slot = blend_transform(*slot, target.local[i], w);
            }
        }
    }

    /// Cyclic coordinate descent toward `target`, pulling the last joint of
    /// `chain` (a consecutive parent→child run) along. Returns the final tip
    /// distance. `iters` bounds the work; `tol` stops early once close
    /// enough. Invalid chains do nothing and report `INFINITY`.
    ///
    /// Each joint move is one world-space align rotation (arc quat from the
    /// pivot→tip and pivot→target directions, no `acos`); the push back into
    /// the local slot goes through matrix composition, so joint scales and
    /// parent chains stay exact.
    pub fn ik_ccd(
        &mut self,
        skel: &Skeleton,
        chain: &[usize],
        target: Vec3,
        iters: u32,
        tol: f32,
    ) -> f32 {
        if chain.len() < 2 || chain.iter().any(|&j| j >= self.local.len()) {
            return f32::INFINITY;
        }
        for pair in chain.windows(2) {
            if skel.joints[pair[1]].parent != Some(pair[0]) {
                return f32::INFINITY;
            }
        }
        let tip = *chain.last().expect("chain checked non-empty");
        let mut dist = self.tip_distance(skel, tip, target);
        for _ in 0..iters {
            if dist <= tol {
                break;
            }
            // From the joint in front of the tip up to the chain root:
            // rotating a joint moves the tip, rotating the tip itself does not.
            for k in (0..chain.len() - 1).rev() {
                let j = chain[k];
                let g = self.globals(skel);
                let pivot = Vec3::from_array(g[j].translation);
                let to_tip = Vec3::from_array(g[tip].translation) - pivot;
                let to_tgt = target - pivot;
                let lt = to_tip.length();
                let lq = to_tgt.length();
                if lt < 1e-6 || lq < 1e-6 {
                    continue;
                }
                let q = Quat::from_rotation_arc(to_tip / lt, to_tgt / lq);
                // Rotate the joint's whole subtree around the joint itself:
                // T(pivot) · R(q) · T(−pivot) · global — without the pivot
                // sandwich the chain would spin about the world origin.
                let new_global = Mat4::from_translation(pivot)
                    * Mat4::from_quat(q)
                    * Mat4::from_translation(-pivot)
                    * g[j].to_mat4();
                let new_local = match skel.joints[j].parent {
                    Some(p) if p < g.len() => g[p].to_mat4().inverse() * new_global,
                    None => new_global,
                    Some(_) => continue,
                };
                // Singular parent or NaN garbage: `from_mat4` refuses and
                // the joint simply keeps its current rotation.
                if let Some(t) = Transform::from_mat4(&new_local) {
                    self.local[j] = t;
                }
            }
            dist = self.tip_distance(skel, tip, target);
        }
        dist
    }

    fn tip_distance(&self, skel: &Skeleton, tip: usize, target: Vec3) -> f32 {
        let g = self.globals(skel);
        match g.get(tip) {
            Some(t) => (target - Vec3::from_array(t.translation)).length(),
            None => f32::INFINITY,
        }
    }
}

/// Loop-wrap a playhead for a looping clip (negative times wrap forward).
fn wrap_time(anim: &Animation, t: f32) -> f32 {
    let d = anim.duration();
    if anim.looping && d > 0.0 {
        let m = t % d;
        if m < 0.0 {
            m + d
        } else {
            m
        }
    } else {
        t
    }
}

/// Patch one TRS component from a sampled key onto the joint's local
/// transform. `RelativeToBind` mirrors the exporter's bake exactly: the
/// delta rides on the bind transform (`bind * delta`), only the animated
/// component is read back.
fn apply_component(
    mut local: Transform,
    bind: Transform,
    space: Space,
    path: ChannelPath,
    v: KeyValue,
) -> Transform {
    match (space, path, v) {
        (Space::Absolute, ChannelPath::Translation, KeyValue::Vec3(x)) => {
            local.translation = x;
        }
        (Space::Absolute, ChannelPath::Rotation, KeyValue::Quat(q)) => {
            local.rotation = q;
        }
        (Space::Absolute, ChannelPath::Scale, KeyValue::Vec3(s)) => {
            local.scale = s;
        }
        (Space::RelativeToBind, path, v) => {
            let mut delta = Transform::default();
            match (path, v) {
                (ChannelPath::Translation, KeyValue::Vec3(x)) => delta.translation = x,
                (ChannelPath::Rotation, KeyValue::Quat(q)) => delta.rotation = q,
                (ChannelPath::Scale, KeyValue::Vec3(s)) => delta.scale = s,
                _ => return local,
            }
            let abs = bind.then(&delta);
            match path {
                ChannelPath::Translation => local.translation = abs.translation,
                ChannelPath::Rotation => local.rotation = abs.rotation,
                ChannelPath::Scale => local.scale = abs.scale,
            }
        }
        // Key type does not fit the path (broken import): leave the joint.
        _ => {}
    }
    local
}

/// Single-track playback with crossfades plus a stack of override layers.
/// `step` is the fixed-timestep door (the physics doctrine): drive it with a
/// constant `dt` for replayable results. Switching to the *same* clip is a
/// deliberate no-op — restarts belong to the caller (sequencer).
#[derive(Clone, Debug, PartialEq)]
pub struct Animator {
    pub clip: AnimationId,
    /// Base playhead; `step` advances it by `speed * dt`.
    pub t: f32,
    pub speed: f32,
    /// Override layers, applied bottom to top.
    pub layers: Vec<Layer>,
    /// Running crossfade toward `clip`; `None` = plain playback.
    fade: Option<Fade>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fade {
    from: AnimationId,
    /// The old clip keeps playing out its own run during the fade.
    t_from: f32,
    speed_from: f32,
    left: f32,
    total: f32,
}

impl Animator {
    pub fn new(clip: AnimationId) -> Self {
        Self {
            clip,
            t: 0.0,
            speed: 1.0,
            layers: Vec::new(),
            fade: None,
        }
    }

    pub fn fading(&self) -> bool {
        self.fade.is_some()
    }

    /// Switch clips. `fade > 0` crossfades from the current pose over
    /// `fade` seconds (the new clip starts at `t = 0`); `fade = 0` cuts.
    /// If the old or new clip is missing from the library the fade is
    /// skipped — a plain cut still lands on the new id.
    pub fn play(&mut self, clip: AnimationId, fade: f32) {
        if clip == self.clip {
            return;
        }
        self.fade = if fade > 0.0 {
            Some(Fade {
                from: self.clip,
                t_from: self.t,
                speed_from: self.speed,
                left: fade,
                total: fade,
            })
        } else {
            None
        };
        self.clip = clip;
        self.t = 0.0;
    }

    /// Advance every playhead by one fixed step (`dt` seconds).
    pub fn step(&mut self, dt: f32) {
        self.t += self.speed * dt;
        if let Some(f) = &mut self.fade {
            f.t_from += f.speed_from * dt;
            f.left = (f.left - dt).max(0.0);
            if f.left == 0.0 {
                self.fade = None;
            }
        }
        for l in &mut self.layers {
            l.step(dt);
        }
    }

    /// Evaluate the full stack as a pure function: bind pose, base clip
    /// (crossfade-aware), then every layer bottom to top. Missing clip ids
    /// degrade quietly to the layers below them.
    pub fn pose(&self, skel: &Skeleton, animations: &BTreeMap<AnimationId, Animation>) -> Pose {
        let mut base = Pose::bind(skel);
        if let Some(f) = &self.fade {
            if let Some(old) = animations.get(&f.from) {
                base.apply_clip(skel, old, f.t_from);
            }
        }
        let mut next = Pose::bind(skel);
        if let Some(cur) = animations.get(&self.clip) {
            next.apply_clip(skel, cur, self.t);
        }
        let mut p = match &self.fade {
            Some(f) => blend(&base, &next, 1.0 - f.left / f.total),
            None => next,
        };
        for l in &self.layers {
            p.apply_layer(skel, animations, l);
        }
        p
    }
}

// ── Unit gates ─────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Animation, ChannelPath, KeyValue, Space, Target};
    use glam::Vec3;

    fn tr(x: f32, y: f32, z: f32) -> Transform {
        Transform::from_parts(Vec3::new(x, y, z), Default::default(), Vec3::ONE)
    }

    fn clip_keys(
        joint: &str,
        path: ChannelPath,
        space: Space,
        looping: bool,
        keys: &[(f32, KeyValue)],
    ) -> Animation {
        let mut a = Animation::new("clip");
        a.looping = looping;
        {
            let ch = a.get_or_create(Target::Joint(joint.to_string()), path);
            ch.space = space;
            for (t, v) in keys {
                ch.set_key(*t, *v);
            }
        }
        a
    }

    fn two_bone_arm() -> Skeleton {
        let mut sk = Skeleton::new("arm");
        let sh = sk.add_joint("Shoulder", None, tr(0.0, 0.0, 0.0));
        let el = sk.add_joint("Elbow", Some(sh), tr(0.0, -1.0, 0.0));
        sk.add_joint("Hand", Some(el), tr(0.0, -1.0, 0.0));
        sk
    }

    #[test]
    fn clip_writes_absolute_and_relative_channels() {
        let mut sk = Skeleton::new("rig");
        sk.add_joint("J", None, tr(1.0, 0.0, 0.0));
        // Absolute: the value *is* the local component; linear in between.
        let a = clip_keys(
            "J",
            ChannelPath::Translation,
            Space::Absolute,
            false,
            &[
                (0.0, KeyValue::Vec3([0.0, 1.0, 0.0])),
                (1.0, KeyValue::Vec3([0.0, 2.0, 0.0])),
            ],
        );
        let mut p = Pose::bind(&sk);
        p.apply_clip(&sk, &a, 0.5);
        assert_eq!(p.local[0].translation, [0.0, 1.5, 0.0]);
        p.apply_clip(&sk, &a, 5.0); // clamps at the last key
        assert_eq!(p.local[0].translation, [0.0, 2.0, 0.0]);
        // RelativeToBind: `bind * delta`, mirroring the export bake.
        let r = clip_keys(
            "J",
            ChannelPath::Translation,
            Space::RelativeToBind,
            false,
            &[(0.0, KeyValue::Vec3([0.0, 1.0, 0.0]))],
        );
        let mut p = Pose::bind(&sk);
        p.apply_clip(&sk, &r, 0.0);
        assert_eq!(p.local[0].translation, [1.0, 1.0, 0.0]);
        // Loop wrap: t = 1.25 reads the same as t = 0.25.
        let l = clip_keys(
            "J",
            ChannelPath::Translation,
            Space::Absolute,
            true,
            &[
                (0.0, KeyValue::Vec3([0.0, 0.0, 0.0])),
                (1.0, KeyValue::Vec3([0.0, 2.0, 0.0])),
            ],
        );
        let mut p1 = Pose::bind(&sk);
        let mut p2 = Pose::bind(&sk);
        p1.apply_clip(&sk, &l, 1.25);
        p2.apply_clip(&sk, &l, 0.25);
        assert_eq!(p1, p2);
        // A node-targeted channel belongs to scene evaluation: untouched.
        let mut n = Animation::new("nodeclip");
        n.get_or_create(Target::Node(crate::id::NodeId(7)), ChannelPath::Translation)
            .set_key(0.0, KeyValue::Vec3([9.0, 9.0, 9.0]));
        let mut p = Pose::bind(&sk);
        p.apply_clip(&sk, &n, 0.0);
        assert_eq!(p, Pose::bind(&sk));
    }

    #[test]
    fn blend_hits_endpoints_and_midpoint() {
        let mut sk = Skeleton::new("rig");
        sk.add_joint("J", None, tr(0.0, 0.0, 0.0));
        let a = Pose {
            local: vec![Transform {
                translation: [0.0, 0.0, 0.0],
                rotation: Quat::IDENTITY.to_array(),
                scale: [1.0, 1.0, 1.0],
            }],
        };
        let rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let b = Pose {
            local: vec![Transform {
                translation: [2.0, 0.0, 0.0],
                rotation: rot.to_array(),
                scale: [1.0, 1.0, 1.0],
            }],
        };
        // Endpoints: translation exact, rotation same arc (normalize may
        // cost the last ulp, so compare by dot, not bits).
        let e0 = blend(&a, &b, 0.0);
        assert_eq!(e0.local[0].translation, a.local[0].translation);
        assert!((e0.local[0].rotation_quat().dot(Quat::IDENTITY).abs() - 1.0).abs() < 1e-6);
        let e1 = blend(&a, &b, 1.0);
        assert_eq!(e1.local[0].translation, b.local[0].translation);
        assert!((e1.local[0].rotation_quat().dot(rot).abs() - 1.0).abs() < 1e-6);
        let m = blend(&a, &b, 0.5);
        assert_eq!(m.local[0].translation, [1.0, 0.0, 0.0]);
        let qm = m.local[0].rotation_quat();
        let want = Quat::from_rotation_z(std::f32::consts::FRAC_PI_4);
        assert!(
            (qm.dot(want).abs() - 1.0).abs() < 1e-6,
            "nlerp half: {qm:?} vs {want:?}"
        );
        assert!((qm.length() - 1.0).abs() < 1e-6);
        // The double cover must not take the long way: negating b's quat
        // represents the same rotation and must blend the same.
        let b_neg = Pose {
            local: vec![Transform {
                rotation: (-rot).to_array(),
                ..b.local[0]
            }],
        };
        let m2 = blend(&a, &b_neg, 0.5);
        let q2 = m2.local[0].rotation_quat();
        assert!((q2.dot(want).abs() - 1.0).abs() < 1e-6, "sign flip: {q2:?}");
        // blend_toward matches blend.
        let mut p = a.clone();
        p.blend_toward(&b, 0.5);
        assert_eq!(p, m);
    }

    #[test]
    fn layer_mask_only_drives_marked_joints() {
        let mut sk = Skeleton::new("rig");
        sk.add_joint("A", None, tr(0.0, 0.0, 0.0));
        sk.add_joint("B", None, tr(0.0, 0.0, 0.0));
        let base_clip = clip_keys(
            "A",
            ChannelPath::Translation,
            Space::Absolute,
            false,
            &[(0.0, KeyValue::Vec3([1.0, 0.0, 0.0]))],
        );
        let layer_clip = clip_keys(
            "A",
            ChannelPath::Translation,
            Space::Absolute,
            false,
            &[(0.0, KeyValue::Vec3([0.0, 1.0, 0.0]))],
        );
        let mut lib: BTreeMap<AnimationId, Animation> = BTreeMap::new();
        lib.insert(AnimationId(1), base_clip);
        lib.insert(AnimationId(2), layer_clip.clone());
        lib.insert(
            AnimationId(3),
            clip_keys(
                "B",
                ChannelPath::Translation,
                Space::Absolute,
                false,
                &[(0.0, KeyValue::Vec3([0.0, 0.0, 7.0]))],
            ),
        );
        let mut p = Pose::bind(&sk);
        p.apply_clip(&sk, lib.get(&AnimationId(1)).unwrap(), 0.0);
        // Full weight, masked to joint 0: joint A jumps, joint B stays at bind.
        let mut l = Layer::new(AnimationId(2));
        l.mask = LayerMask::Joints(vec![0]);
        p.apply_layer(&sk, &lib, &l);
        assert_eq!(p.local[0].translation, [0.0, 1.0, 0.0]);
        assert_eq!(p.local[1].translation, [0.0, 0.0, 0.0]);
        // Half weight blends the masked joint only.
        let mut p2 = Pose::bind(&sk);
        p2.apply_clip(&sk, lib.get(&AnimationId(1)).unwrap(), 0.0);
        l.weight = 0.5;
        p2.apply_layer(&sk, &lib, &l);
        assert_eq!(p2.local[0].translation, [0.5, 0.5, 0.0]);
        assert_eq!(p2.local[1].translation, [0.0, 0.0, 0.0]);
        // Inert and missing layers change nothing.
        let mut p3 = p.clone();
        let mut zero = Layer::new(AnimationId(3));
        zero.weight = 0.0;
        p3.apply_layer(&sk, &lib, &zero);
        assert_eq!(p3, p);
        let ghost = Layer::new(AnimationId(99));
        p3.apply_layer(&sk, &lib, &ghost);
        assert_eq!(p3, p);
    }

    #[test]
    fn ccd_pulls_tip_to_target() {
        let sk = two_bone_arm();
        let bind = Pose::bind(&sk);
        // Reachable target: front-right of the chain. CCD converges linearly
        // and its fixed point keeps a small tip-radius residual (pure align
        // rotations cannot change the tip's radius about the chain root) —
        // 2e-3 on unit bones is the honest gate.
        let mut p = bind.clone();
        let d = p.ik_ccd(&sk, &[0, 1, 2], Vec3::new(0.9, -1.4, 0.0), 64, 1e-3);
        assert!(d <= 2e-3, "tip distance {d}");
        let g = p.globals(&sk);
        // The elbow never leaves its radius around the shoulder.
        let r = (Vec3::from_array(g[1].translation) - Vec3::from_array(g[0].translation)).length();
        assert!((r - 1.0).abs() < 1e-3, "bone stretched: r = {r}");
        // Unreachable target straight below: the chain is already fully
        // extended toward it, so the honest outcome is "stay at reach" —
        // tip parked at [0,-2,0], distance 8 to the target.
        let mut p = bind.clone();
        let d = p.ik_ccd(&sk, &[0, 1, 2], Vec3::new(0.0, -10.0, 0.0), 40, 1e-3);
        assert!((d - 8.0).abs() < 0.05, "reach clamp: {d}");
        let g = p.globals(&sk);
        let tip = Vec3::from_array(g[2].translation);
        assert!(
            (tip - Vec3::new(0.0, -2.0, 0.0)).length() < 1e-3,
            "chain bent off reach line: {tip:?}"
        );
        // Side-ways unreachable target: must straighten to full reach.
        let mut p = bind.clone();
        let d = p.ik_ccd(&sk, &[0, 1, 2], Vec3::new(-9.0, 0.0, 0.0), 64, 1e-3);
        let g = p.globals(&sk);
        let tip = Vec3::from_array(g[2].translation);
        assert!((d - (9.0 - 2.0)).abs() < 0.05, "side straighten: {d}");
        assert!((tip.length() - 2.0).abs() < 0.05, "side reach: {tip:?}");
        // Degenerate: on-top-of-pivot target must not NaN the rig.
        let mut p = bind.clone();
        p.ik_ccd(&sk, &[0, 1, 2], Vec3::new(0.0, 0.0, 0.0), 4, 1e-3);
        assert!(p
            .local
            .iter()
            .all(|t| t.translation.iter().all(|v| v.is_finite())));
        // Broken chain (not consecutive) reports and does nothing.
        let mut p = bind.clone();
        assert_eq!(p.ik_ccd(&sk, &[0, 2], Vec3::X, 4, 1e-3), f32::INFINITY);
        assert_eq!(p, bind);
    }

    #[test]
    fn crossfade_ends_on_new_clip_and_replays_bitwise() {
        let mut sk = Skeleton::new("rig");
        sk.add_joint("J", None, tr(0.0, 0.0, 0.0));
        let clip_a = clip_keys(
            "J",
            ChannelPath::Translation,
            Space::Absolute,
            true,
            &[
                (0.0, KeyValue::Vec3([0.0, 0.0, 0.0])),
                (1.0, KeyValue::Vec3([2.0, 0.0, 0.0])),
            ],
        );
        let clip_b = clip_keys(
            "J",
            ChannelPath::Translation,
            Space::Absolute,
            true,
            &[
                (0.0, KeyValue::Vec3([0.0, 0.0, 0.0])),
                (1.0, KeyValue::Vec3([0.0, 2.0, 0.0])),
            ],
        );
        let mut lib: BTreeMap<AnimationId, Animation> = BTreeMap::new();
        lib.insert(AnimationId(1), clip_a);
        lib.insert(AnimationId(2), clip_b);

        let run = || {
            let mut an = Animator::new(AnimationId(1));
            let mut seen = Vec::new();
            let dt = 1.0 / 60.0;
            for _ in 0..30 {
                an.step(dt);
                seen.push(an.pose(&sk, &lib).local[0].translation);
            }
            an.play(AnimationId(2), 0.5);
            assert!(an.fading());
            for i in 0..40 {
                an.step(dt);
                let p = an.pose(&sk, &lib).local[0].translation;
                seen.push(p);
                if i == 10 {
                    // Mid fade: both rails contribute.
                    assert!(p[0] > 0.0 && p[1] > 0.0, "mid-fade one-sided: {p:?}");
                }
            }
            assert!(!an.fading());
            (seen, an)
        };
        let (run1, an) = run();
        let (run2, _) = run();
        assert_eq!(run1, run2, "same script, different bits");
        // After the fade the pose is the plain new-clip pose, bit for bit.
        let mut solo = Pose::bind(&sk);
        solo.apply_clip(&sk, lib.get(&AnimationId(2)).unwrap(), an.t);
        assert_eq!(an.pose(&sk, &lib), solo);
    }

    #[test]
    fn bind_pose_globals_match_skeleton() {
        let sk = Skeleton::humanoid("hum");
        let p = Pose::bind(&sk);
        let g = p.globals(&sk);
        assert_eq!(g.len(), sk.joints.len());
        for (i, got) in g.iter().enumerate() {
            assert_eq!(*got, sk.global_transform(i), "global {i} drifts");
        }
    }
}
