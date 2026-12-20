//! Runtime pose evaluation on top of the clip data (`animation` +
//! `skeleton`): sampling a clip into a joint pose, blending poses,
//! override layers with joint masks, additive layers riding on top,
//! CCD inverse kinematics, and root-motion extraction so a clip can
//! move the body in gameplay (`RootDelta`, `RootTracker`).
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
        self.apply_clip_raw(skel, anim, t);
    }

    /// `apply_clip` without the loop wrap: `t` reads literally, so past the
    /// last key the channels clamp — root-motion sampling walks lap by lap
    /// through [`root_delta`] and needs the seam posed, not wrapped.
    pub fn apply_clip_raw(&mut self, skel: &Skeleton, anim: &Animation, t: f32) {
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

/// Single-track playback with crossfades, a stack of override layers and a
/// stack of additive layers on top. `step` is the fixed-timestep door (the
/// physics doctrine): drive it with a constant `dt` for replayable results.
/// Switching to the *same* clip is a deliberate no-op — restarts belong to
/// the caller (sequencer).
#[derive(Clone, Debug, PartialEq)]
pub struct Animator {
    pub clip: AnimationId,
    /// Base playhead; `step` advances it by `speed * dt`.
    pub t: f32,
    pub speed: f32,
    /// Override layers, applied bottom to top.
    pub layers: Vec<Layer>,
    /// Additive layers, applied last — over the base clip and every
    /// override (aim, breath, step correction ride here).
    pub additive: Vec<AdditiveLayer>,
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
            additive: Vec::new(),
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
        for l in &mut self.additive {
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
        for l in &self.additive {
            p.apply_additive(skel, animations, l);
        }
        p
    }
}

// ── Root motion & additive layers (M21-9) ──────────────────────────

/// What one clip step carries its motion root: a drift measured in the
/// frame the root held BEFORE the step (so the game can rotate it by the
/// entity's own orientation), and a turn to apply in the global frame.
/// Compose-and-apply: `entity.trans += entity.rot * drift`,
/// `entity.rot = turn * entity.rot`; stack successive steps with
/// [`RootDelta::then`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RootDelta {
    pub drift: Vec3,
    pub turn: Quat,
}

impl RootDelta {
    /// This step, then `after` — `after`'s drift rides the frame this turn
    /// leaves behind.
    pub fn then(&self, after: &RootDelta) -> RootDelta {
        RootDelta {
            drift: self.drift + self.turn * after.drift,
            turn: after.turn * self.turn,
        }
    }

    /// Ground version: the turn flattened to world-Y (a walking character
    /// does not bank), the body-frame drift kept whole — steps still climb.
    pub fn flattened(&self) -> RootDelta {
        let fwd = self.turn * Vec3::Z;
        let flat = Vec3::new(fwd.x, 0.0, fwd.z);
        let turn = if flat.length_squared() > 1e-12 {
            Quat::from_rotation_arc(Vec3::Z, flat.normalize())
        } else {
            Quat::IDENTITY
        };
        RootDelta {
            drift: self.drift,
            turn,
        }
    }
}

/// The motion root a rig is likely to carry: the usual Mixamo-ish names
/// first, else the topmost joint — a skeleton always has joint 0.
pub fn motion_root(skel: &Skeleton) -> usize {
    ["Root", "root", "MotionRoot", "Hips", "hips"]
        .iter()
        .find_map(|n| skel.joint_by_name(n))
        .unwrap_or(0)
}

/// Global pose of one joint with the clip sampled at `t` literally
/// (channels clamp outside their keys — no loop wrap).
fn root_at(skel: &Skeleton, anim: &Animation, root: usize, t: f32) -> Transform {
    let mut p = Pose::bind(skel);
    p.apply_clip_raw(skel, anim, t);
    let g = p.globals(skel);
    match g.into_iter().nth(root) {
        Some(g) => g,
        None => skel.global_transform(root.min(skel.joints.len().saturating_sub(1))),
    }
}

/// Drift + turn between two raw samples, in the before-frame.
fn seg(skel: &Skeleton, anim: &Animation, root: usize, ta: f32, tb: f32) -> RootDelta {
    let g0 = root_at(skel, anim, root, ta);
    let g1 = root_at(skel, anim, root, tb);
    let q0 = g0.rotation_quat();
    RootDelta {
        drift: q0.inverse() * (Vec3::from_array(g1.translation) - Vec3::from_array(g0.translation)),
        turn: g1.rotation_quat() * q0.inverse(),
    }
}

/// The motion a clip gives its root between two playhead times. For
/// looping clips the path is walked lap by lap: a drifting run cycle
/// delivers its stride per lap instead of snapping the motion back at the
/// seam, and each lap crossing composes through [`RootDelta::then`].
/// (A step spanning more laps accumulates them all; 64 laps bound the
/// work for absurd dt.) Backward playback samples literally — a seam
/// inside a negative step resolves the long way and should be split.
pub fn root_delta(skel: &Skeleton, anim: &Animation, root: usize, t0: f32, t1: f32) -> RootDelta {
    let d = anim.duration();
    if !anim.looping || d <= 0.0 || (t1 - t0).abs() <= 1e-9 {
        return seg(skel, anim, root, t0, t1);
    }
    let mut acc = RootDelta::default();
    let mut pos = t0.rem_euclid(d);
    if t1 > t0 {
        let mut left = t1 - t0;
        for _ in 0..64 {
            let piece = left.min(d - pos);
            acc = acc.then(&seg(skel, anim, root, pos, pos + piece));
            left -= piece;
            if left <= 1e-9 {
                break;
            }
            pos = 0.0;
        }
    } else {
        let mut left = t0 - t1;
        for _ in 0..64 {
            let piece = left.min(pos);
            acc = acc.then(&seg(skel, anim, root, pos, pos - piece));
            left -= piece;
            if left <= 1e-9 {
                break;
            }
            pos = d;
        }
    }
    acc
}

/// Playhead companion for the "clips that move the body" door: remembers
/// the last sampled time, so each [`RootTracker::take`] hands out exactly
/// the motion since the previous call. The first call marks time and
/// reports nothing — which is also the answer to a clip switch: `reset()`
/// on `Animator::play` and the crossfade never teleports the entity.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RootTracker {
    pub joint: usize,
    last: Option<f32>,
}

impl RootTracker {
    pub fn new(joint: usize) -> Self {
        Self { joint, last: None }
    }

    /// Motion of `anim`'s root since the previous call at playhead `t`.
    pub fn take(&mut self, skel: &Skeleton, anim: &Animation, t: f32) -> RootDelta {
        let delta = match self.last {
            Some(t0) => root_delta(skel, anim, self.joint, t0, t),
            None => RootDelta::default(),
        };
        self.last = Some(t);
        delta
    }

    /// Forget the mark (next `take` only baselines).
    pub fn reset(&mut self) {
        self.last = None;
    }
}

/// A layer that ADDS what its clip does, measured as the difference from
/// a reference sample — the aim-and-step-correction workhorse. Where an
/// override `Layer` blends the pose toward the clip (weight 1 = drive
/// wholesale), an additive layer at weight 1 contributes the clip's full
/// *deviation* from its reference, and at weight 0 nothing at all. The
/// base pose keeps its own root motion; the layer rides on top.
#[derive(Clone, Debug, PartialEq)]
pub struct AdditiveLayer {
    pub clip: AnimationId,
    /// Local playhead; `step` advances it by `speed * dt`.
    pub t: f32,
    pub speed: f32,
    pub weight: f32,
    pub mask: LayerMask,
    /// Clip time the deviation is measured from (ignored when `from_bind`).
    pub reference: f32,
    /// `true`: the reference is the bind pose; `false`: the clip sampled
    /// at `reference`.
    pub from_bind: bool,
}

impl AdditiveLayer {
    pub fn new(clip: AnimationId) -> Self {
        Self {
            clip,
            t: 0.0,
            speed: 1.0,
            weight: 1.0,
            mask: LayerMask::All,
            reference: 0.0,
            from_bind: false,
        }
    }

    /// Reference = bind pose: the clip itself is the deviation (a sculpted
    /// "aim up" pose becomes a full-strength additive push).
    pub fn bind_relative(clip: AnimationId) -> Self {
        Self {
            from_bind: true,
            ..Self::new(clip)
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

/// The clip's deviation from its reference, shrunk toward rest by `w`.
/// Rotation shrinks along the short arc from identity (nlerp — sqrt only,
/// the same doctrine as every other blend here).
fn additive_delta(reference: Transform, now: Transform, w: f32) -> Transform {
    let m = reference.to_mat4().inverse() * now.to_mat4();
    let Some(d) = Transform::from_mat4(&m) else {
        return Transform::default();
    };
    let mut q = d.rotation_quat();
    if q.w < 0.0 {
        q = -q; // shortest arc away from identity
    }
    let rot = Quat::IDENTITY.lerp(q, w).normalize();
    Transform::from_parts(
        d.translation_vec() * w,
        rot,
        Vec3::ONE.lerp(d.scale_vec(), w),
    )
}

impl Pose {
    /// Add the masked joints' clip-deviation on top of this pose. A missing
    /// clip or zero weight leaves the pose untouched, exactly like the
    /// override layers.
    pub fn apply_additive(
        &mut self,
        skel: &Skeleton,
        animations: &BTreeMap<AnimationId, Animation>,
        layer: &AdditiveLayer,
    ) {
        let w = layer.weight.clamp(0.0, 1.0);
        if w <= 0.0 {
            return;
        }
        let Some(anim) = animations.get(&layer.clip) else {
            return;
        };
        let mut now = Pose::bind(skel);
        now.apply_clip(skel, anim, layer.t);
        let reference = if layer.from_bind {
            Pose::bind(skel)
        } else {
            let mut r = Pose::bind(skel);
            r.apply_clip(skel, anim, layer.reference);
            r
        };
        let n = self.local.len().min(now.len()).min(reference.len());
        for i in 0..n {
            if !layer.drives(i) {
                continue;
            }
            let delta = additive_delta(reference.local[i], now.local[i], w);
            self.local[i] = self.local[i].then(&delta);
        }
    }

    /// Procedural aim on top: bend `chain` (a consecutive parent→child run)
    /// so the line from its root joint to its tip leans toward `target`,
    /// the rotation spread evenly over the joints. `weight` scales how much
    /// of the correction lands; 0 changes nothing. Pure align rotations
    /// (`from_rotation_arc` + nlerp — no transcendental at runtime), one
    /// pass, deterministic. Returns `1 - dot` between the resulting tip
    /// direction and the target direction: 0 = exactly aimed.
    pub fn aim(&mut self, skel: &Skeleton, chain: &[usize], target: Vec3, weight: f32) -> f32 {
        let w = weight.clamp(0.0, 1.0);
        let n = chain.len();
        if n == 0 || w <= 0.0 || chain.iter().any(|&j| j >= self.local.len()) {
            return 1.0;
        }
        for pair in chain.windows(2) {
            if skel.joints[pair[1]].parent != Some(pair[0]) {
                return 1.0; // broken chain: report and do nothing
            }
        }
        let (first, tip) = (chain[0], chain[n - 1]);
        let mut left = w;
        for (k, &j) in chain.iter().enumerate() {
            let share = left / (n - k) as f32;
            left -= share;
            let g = self.globals(skel);
            let origin = Vec3::from_array(g[first].translation);
            let (cur, want) = match (
                normalize(Vec3::from_array(g[tip].translation) - origin),
                normalize(target - origin),
            ) {
                (Some(c), Some(v)) => (c, v),
                _ => break,
            };
            let q = Quat::IDENTITY
                .lerp(Quat::from_rotation_arc(cur, want), share)
                .normalize();
            // Swing the joint's whole subtree about the joint itself:
            // apply the share in global space, push back to local.
            let new_g_rot = q * g[j].rotation_quat();
            let new_local_rot = match skel.joints[j].parent {
                Some(p) if p < g.len() => g[p].rotation_quat().inverse() * new_g_rot,
                _ => new_g_rot,
            };
            self.local[j].rotation = new_local_rot.to_array();
        }
        let g = self.globals(skel);
        let origin = Vec3::from_array(g[first].translation);
        match (
            normalize(Vec3::from_array(g[tip].translation) - origin),
            normalize(target - origin),
        ) {
            (Some(c), Some(t)) => 1.0 - c.dot(t),
            _ => 1.0,
        }
    }

    /// Foot placement on top: press the tip of `chain` onto `target` (the
    /// ground point the game probed) with the fixed-step defaults. The
    /// gameplay face of [`Pose::ik_ccd`]; returns the residual distance.
    pub fn plant(&mut self, skel: &Skeleton, chain: &[usize], target: Vec3) -> f32 {
        self.ik_ccd(skel, chain, target, 32, 1e-3)
    }
}

fn normalize(v: Vec3) -> Option<Vec3> {
    let l = v.length();
    if l > 1e-6 {
        Some(v / l)
    } else {
        None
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

    // ── Root motion & additive layers ────────────────────────────────

    /// A hips-only clip walking forward in +X and turning about Y.
    fn walk_forward(turn_deg: f32) -> Animation {
        let yaw = turn_deg * std::f32::consts::PI / 180.0;
        let q = |a: f32| Quat::from_rotation_y(a).to_array();
        let mut a = Animation::new("walk");
        a.looping = false;
        {
            let ch = a.get_or_create(Target::Joint("Hips".into()), ChannelPath::Translation);
            ch.space = Space::Absolute;
            ch.set_key(0.0, KeyValue::Vec3([0.0, 1.0, 0.0]));
            ch.set_key(1.0, KeyValue::Vec3([2.0, 1.0, 0.0]));
        }
        if turn_deg.abs() > 1e-6 {
            let ch = a.get_or_create(Target::Joint("Hips".into()), ChannelPath::Rotation);
            ch.space = Space::Absolute;
            ch.set_key(0.0, KeyValue::Quat(q(0.0)));
            ch.set_key(1.0, KeyValue::Quat(q(yaw)));
        }
        a
    }

    #[test]
    fn motion_root_finds_the_hips() {
        let sk = Skeleton::humanoid("hum");
        assert_eq!(motion_root(&sk), sk.joint_by_name("Hips").unwrap());
        let bare = two_bone_arm();
        assert_eq!(motion_root(&bare), 0, "no known name: the topmost joint");
    }

    #[test]
    fn root_delta_reads_forward_walk_and_turn() {
        let sk = Skeleton::humanoid("hum");
        let hips = motion_root(&sk);
        // Pure forward walk: drift is the whole X-span in the (identity)
        // before-frame; no turn.
        let d = root_delta(&sk, &walk_forward(0.0), hips, 0.0, 1.0);
        assert!(
            (d.drift - Vec3::X * 2.0).length() < 1e-5,
            "drift {:?}",
            d.drift
        );
        assert!(d.turn.is_near_identity(), "turn {:?}", d.turn);
        // A 90° Y turn: the turn quaternion carries it; drift stays
        // body-relative (the frame before the step).
        let d = root_delta(&sk, &walk_forward(90.0), hips, 0.0, 1.0);
        let (axis, ang) = d.turn.to_axis_angle();
        assert!(
            (ang - std::f32::consts::FRAC_PI_2).abs() < 1e-4,
            "turn ang {ang}"
        );
        assert!((axis - Vec3::Y).length() < 1e-4, "turn axis {axis:?}");
    }

    #[test]
    fn root_delta_halves_compose_to_the_whole() {
        // `RootDelta::then` is the associative door the engine integrates
        // through: split a step at any playhead and re-compose it, and both
        // the drift and the turn telescope back to the whole step — for a
        // walking-AND-turning clip, where drift is body-relative (so the
        // second half's drift must be swung by the first half's turn before
        // it sums) and the turn composes.
        let sk = Skeleton::humanoid("hum");
        let hips = motion_root(&sk);
        // Zero-length step is a clean rest.
        let rest = root_delta(&sk, &walk_forward(90.0), hips, 0.5, 0.5);
        assert!(rest.drift.length() < 1e-6 && rest.turn.is_near_identity());
        for deg in [0.0f32, 45.0, 90.0, -120.0] {
            let clip = walk_forward(deg);
            for split in [0.25, 0.5, 0.8] {
                let a = root_delta(&sk, &clip, hips, 0.0, split);
                let b = root_delta(&sk, &clip, hips, split, 1.0);
                let whole = root_delta(&sk, &clip, hips, 0.0, 1.0);
                let joined = a.then(&b);
                assert!(
                    (joined.drift - whole.drift).length() < 1e-4,
                    "drift compose {deg}@{split}: {:?} vs {:?}",
                    joined.drift,
                    whole.drift
                );
                assert!(
                    (joined.turn.dot(whole.turn).abs() - 1.0).abs() < 1e-5,
                    "turn compose {deg}@{split}: {:?} vs {:?}",
                    joined.turn,
                    whole.turn
                );
            }
        }
    }

    #[test]
    fn root_delta_walks_loop_seams_lap_by_lap() {
        // A drifting loop: hips slide +X by 1 per lap. Naive `t % d` sampling
        // snaps the motion back each lap; the lap-walker must instead keep
        // accumulating the stride across the seam.
        let mut a = Animation::new("drift");
        a.looping = true;
        {
            let ch = a.get_or_create(Target::Joint("Hips".into()), ChannelPath::Translation);
            ch.space = Space::Absolute;
            ch.set_key(0.0, KeyValue::Vec3([0.0, 1.0, 0.0]));
            ch.set_key(1.0, KeyValue::Vec3([1.0, 1.0, 0.0]));
        }
        let sk = Skeleton::humanoid("hum");
        let hips = motion_root(&sk);
        // Cross one seam (t = 0.75 -> 1.25, duration 1.0): forward by the
        // 0.25 to the seam plus 0.25 after it = 0.5 X, not a backwards snap.
        let d = root_delta(&sk, &a, hips, 0.75, 1.25);
        assert!(
            (d.drift - Vec3::X * 0.5).length() < 1e-5,
            "seam drift {:?}",
            d.drift
        );
        // Two full laps accumulate two strides.
        let d2 = root_delta(&sk, &a, hips, 0.0, 2.0);
        assert!(
            (d2.drift - Vec3::X * 2.0).length() < 1e-5,
            "2 laps {:?}",
            d2.drift
        );
    }

    #[test]
    fn flattened_keeps_climb_and_drops_bank() {
        // A turn about a tilted axis flattens to pure yaw; a body-frame
        // drift with a Y component survives whole.
        let d = RootDelta {
            drift: Vec3::new(1.0, 0.5, 0.0),
            turn: Quat::from_rotation_y(std::f32::consts::FRAC_PI_2) * Quat::from_rotation_x(0.3),
        };
        let f = d.flattened();
        assert_eq!(f.drift, d.drift, "climb survives");
        let (axis, ang) = f.turn.to_axis_angle();
        assert!(
            (ang - std::f32::consts::FRAC_PI_2).abs() < 1e-3,
            "yaw {ang}"
        );
        assert!((axis - Vec3::Y).length() < 1e-3, "axis leaves Y: {axis:?}");
    }

    #[test]
    fn tracker_baselines_then_reports() {
        let sk = Skeleton::humanoid("hum");
        let walk = walk_forward(0.0);
        let mut tr = RootTracker::new(motion_root(&sk));
        // First take only marks the playhead.
        let first = tr.take(&sk, &walk, 0.0);
        assert!(first.drift.length() < 1e-6, "baseline must be still");
        // Later takes report the motion since.
        tr.take(&sk, &walk, 0.25);
        let d = tr.take(&sk, &walk, 0.5);
        assert!(
            (d.drift - Vec3::X * 0.5).length() < 1e-5,
            "step drift {:?}",
            d.drift
        );
        // Reset makes the next take baseline again.
        tr.reset();
        let r = tr.take(&sk, &walk, 0.9);
        assert!(r.drift.length() < 1e-6, "after reset: still");
    }

    #[test]
    fn additive_layer_adds_only_the_deviation() {
        // Base pose drives the hips to X=2 (a walk). The additive clip is a
        // relative-to-bind "lean" of +Y 0.3 sampled at its reference (0.0)
        // as +Y 0.1 and at its current (1.0) as +Y 0.5 — so the deviation
        // is +Y 0.4, and at half weight +Y 0.2 rides on top.
        let mut sk = Skeleton::new("rig");
        sk.add_joint("Hips", None, tr(0.0, 1.0, 0.0));
        let base = clip_keys(
            "Hips",
            ChannelPath::Translation,
            Space::Absolute,
            false,
            &[(0.0, KeyValue::Vec3([2.0, 1.0, 0.0]))],
        );
        let lean = clip_keys(
            "Hips",
            ChannelPath::Translation,
            Space::RelativeToBind,
            false,
            &[
                (0.0, KeyValue::Vec3([0.0, 0.1, 0.0])),
                (1.0, KeyValue::Vec3([0.0, 0.5, 0.0])),
            ],
        );
        let mut lib: BTreeMap<AnimationId, Animation> = BTreeMap::new();
        lib.insert(AnimationId(1), base);
        lib.insert(AnimationId(2), lean);
        // Full additive at t=1.0, reference t=0.0: hips = base + (0.5-0.1)Y.
        let mut p = Pose::bind(&sk);
        p.apply_clip(&sk, lib.get(&AnimationId(1)).unwrap(), 0.0);
        let mut lay = AdditiveLayer::new(AnimationId(2));
        lay.t = 1.0;
        lay.reference = 0.0;
        p.apply_additive(&sk, &lib, &lay);
        assert!(
            (Vec3::from_array(p.local[0].translation) - Vec3::new(2.0, 1.4, 0.0)).length() < 1e-5,
            "full additive {:?}",
            p.local[0].translation
        );
        // Half weight: half the deviation.
        let mut p2 = Pose::bind(&sk);
        p2.apply_clip(&sk, lib.get(&AnimationId(1)).unwrap(), 0.0);
        lay.weight = 0.5;
        p2.apply_additive(&sk, &lib, &lay);
        assert!(
            (Vec3::from_array(p2.local[0].translation) - Vec3::new(2.0, 1.2, 0.0)).length() < 1e-5,
            "half additive {:?}",
            p2.local[0].translation
        );
        // Zero weight and a missing clip leave the pose untouched.
        lay.weight = 0.0;
        p2.apply_additive(&sk, &lib, &lay);
        assert!(
            (Vec3::from_array(p2.local[0].translation) - Vec3::new(2.0, 1.2, 0.0)).length() < 1e-5
        );
        let ghost = AdditiveLayer::new(AnimationId(99));
        p2.apply_additive(&sk, &lib, &ghost);
        assert!(
            (Vec3::from_array(p2.local[0].translation) - Vec3::new(2.0, 1.2, 0.0)).length() < 1e-5
        );
    }

    #[test]
    fn animator_stacks_additive_on_top() {
        let mut sk = Skeleton::new("rig");
        sk.add_joint("Hips", None, tr(0.0, 1.0, 0.0));
        let base = clip_keys(
            "Hips",
            ChannelPath::Translation,
            Space::Absolute,
            false,
            &[(0.0, KeyValue::Vec3([2.0, 1.0, 0.0]))],
        );
        let lean = clip_keys(
            "Hips",
            ChannelPath::Translation,
            Space::RelativeToBind,
            false,
            &[
                (0.0, KeyValue::Vec3([0.0, 0.0, 0.0])),
                (1.0, KeyValue::Vec3([0.0, 0.5, 0.0])),
            ],
        );
        let mut lib: BTreeMap<AnimationId, Animation> = BTreeMap::new();
        lib.insert(AnimationId(1), base);
        lib.insert(AnimationId(2), lean);
        let mut an = Animator::new(AnimationId(1));
        let mut lay = AdditiveLayer::new(AnimationId(2));
        lay.reference = 0.0;
        an.additive.push(lay);
        // Advance so the additive playhead reaches t=1 (deviation full).
        for _ in 0..60 {
            an.step(1.0 / 60.0);
        }
        let p = an.pose(&sk, &lib);
        assert!(
            (Vec3::from_array(p.local[0].translation) - Vec3::new(2.0, 1.5, 0.0)).length() < 1e-4,
            "animator additive {:?}",
            p.local[0].translation
        );
    }

    #[test]
    fn aim_leans_the_chain_and_rest_is_neutral() {
        let sk = Skeleton::humanoid("hum");
        // Spine(1) -> Chest(2) -> Neck(3) is a consecutive parent→child run.
        let chain: Vec<usize> = sk
            .joint_by_name("Spine")
            .into_iter()
            .flat_map(|s| [s, s + 1, s + 2])
            .collect();
        assert_eq!(sk.joints[chain[1]].parent, Some(chain[0]));
        assert_eq!(sk.joints[chain[2]].parent, Some(chain[1]));
        // A target straight off to the side: aiming must rotate the spine.
        let mut p = Pose::bind(&sk);
        let before_err = {
            let g = p.globals(&sk);
            let origin = Vec3::from_array(g[chain[0]].translation);
            let cur = Vec3::from_array(g[*chain.last().unwrap()].translation) - origin;
            let want = Vec3::new(3.0, 1.0, 0.0) - origin;
            1.0 - cur.normalize().dot(want.normalize())
        };
        let target = Vec3::new(3.0, 1.0, 0.0);
        let after_err = p.aim(&sk, &chain, target, 1.0);
        assert!(
            after_err < before_err - 1e-3,
            "aim did nothing: {after_err} vs {before_err}"
        );
        // Weight 0 changes nothing; a broken chain reports 1.0 and holds.
        let mut q = Pose::bind(&sk);
        let untouched = q.aim(&sk, &chain, target, 0.0);
        assert_eq!(untouched, 1.0, "zero weight reports unaimed");
        assert_eq!(q, Pose::bind(&sk));
        let broken = q.aim(&sk, &[0, 2, 1], target, 1.0);
        assert_eq!(broken, 1.0, "broken chain reports and does nothing");
    }

    #[test]
    fn plant_presses_the_foot_and_bends_the_knee() {
        let sk = Skeleton::humanoid("hum");
        let mut p = Pose::bind(&sk);
        // LeftUpLeg chain: pull the toe down-and-out to a ground target.
        let up = sk.joint_by_name("LeftUpLeg").unwrap();
        let chain = [up, up + 1, up + 2, up + 3];
        assert_eq!(sk.joints[up + 1].parent, Some(up));
        let g0 = p.globals(&sk);
        let before = Vec3::from_array(g0[chain[3]].translation);
        let target = Vec3::new(0.35, 0.0, 0.25);
        let residual = p.plant(&sk, &chain, target);
        let g1 = p.globals(&sk);
        let after = Vec3::from_array(g1[chain[3]].translation);
        assert!(
            (after - target).length() < 0.06,
            "toe did not land: {after:?} (residual {residual})"
        );
        assert!((after - before).length() > 0.05, "leg never moved");
        // Every joint stayed finite.
        assert!(p
            .local
            .iter()
            .all(|t| t.translation.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn root_motion_replay_bitwise() {
        let sk = Skeleton::humanoid("hum");
        let walk = walk_forward(45.0);
        let run = || {
            let mut tr = RootTracker::new(motion_root(&sk));
            let mut drift = Vec3::ZERO;
            let mut acc = Quat::IDENTITY;
            for i in 0..240 {
                let t = i as f32 / 60.0;
                let d = tr.take(&sk, &walk, t);
                drift += acc * d.drift;
                acc = d.turn * acc;
            }
            (drift, acc)
        };
        let a = run();
        let b = run();
        assert_eq!(a.0, b.0, "drift replay differs");
        assert_eq!(a.1, b.1, "turn replay differs");
    }
}
