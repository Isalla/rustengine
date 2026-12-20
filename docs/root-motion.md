# Root motion & additive layers (M21)

A clip can do more than wave the arms: it can *move the body*, and a
second clip can lean on top of that — an aim that follows a crosshair,
a foot pressed onto a stair. Both doors live in `re-core::anim`
beside the pose pipeline they extend, and both stay within the crate's
determinism contract: fixed-step `dt`, pure `glam`, no transcendental
at runtime (align rotations and nlerp only), no clock, no allocator
surprises.

## Root motion

`root_delta(skel, anim, root, t0, t1)` answers what the clip carried
its motion root between two playhead times, as a `RootDelta`:

* `drift` — the displacement, expressed in the frame the root held
  **before** the step. The game applies it as `entity.trans +=
  entity.rot * drift`, so a clip authored once walks correctly no
  matter where the character faces.
* `turn` — the rotation change in the global frame: `entity.rot =
  turn * entity.rot`. `RootDelta::flattened()` drops everything but
  the yaw (walkers do not bank) while the body-frame drift keeps its
  climb — steps still go up.

Successive deltas stack with `RootDelta::then`, and the stack
telescopes: splitting a step anywhere and re-composing reproduces the
whole step exactly (the tests sweep straight, turning and reversed
clips at three split points). That is what makes per-frame extraction
safe to integrate: take small steps, apply each, never drift from the
big-step answer.

`RootTracker` is the stateful door for that loop: `take(anim, t)`
hands out the motion *since the previous call*; the first call only
baselines. After `Animator::play` switches clips, `reset()` — and the
crossfade never teleports the entity, it simply starts reporting the
new clip's motion.

Looping clips are walked lap by lap, not sampled at `t % duration`:
a drifting run cycle delivers its stride through the seam instead of
snapping back, and a step spanning several laps accumulates them all
(64 laps bound the work). `motion_root(skel)` finds the usual suspect
(`Root`, `MotionRoot`, `Hips`, …), falling back to joint 0.

## Additive layers

An override `Layer` drives masked joints *toward* its clip (weight 1
= wholesale). An `AdditiveLayer` instead contributes what its clip
does **as a difference from a reference sample** — the deviation from
the clip's own reference playhead (`reference`, typically its rest
frame) or from the bind pose (`AdditiveLayer::bind_relative`, for a
sculpted aim pose that *is* the deviation). Weight 0 adds nothing,
weight 1 adds the full deviation; the rotation shrinks along the
short arc (nlerp), and `Animator::additive` rides these layers last,
over the base clip and every override.

```rust
an.additive.push(AdditiveLayer { weight: aim_strength, ..AdditiveLayer::new(aim_clip) });
let d = tracker.take(skel, walk_clip, an.t).flattened();
entity.trans += entity.rot * d.drift;
entity.rot = d.turn * entity.rot;
let mut p = an.pose(skel, &lib);
p.aim(skel, &spine_chain, crosshair, 0.7);
p.plant(skel, &left_leg, probed_foot_pos);
```

## Aim & foot placement on top

* `Pose::aim(chain, target, weight)` bends a consecutive joint chain
  so the line from its root to its tip leans toward `target`, the
  correction spread over the joints — one deterministic pass, align
  rotations only, returns `1 - dot` (0 = exactly aimed). It runs
  *after* the animator, so procedural aim rides on top of whatever
  clip is playing.
* `Pose::plant(chain, target)` is the gameplay face of `ik_ccd`: the
  fixed-step defaults (32 rounds, 1 mm) pressing the leg's toe onto a
  probed ground point.

## Honest edges

`root_delta` reports endpoint motion; the *shape* between samples
lives only in the sampling rate — integrate per frame for curved
paths. Backward playback across a loop seam resolves the long way;
split the step. Aim is one pass (iterate externally for harder
targets); plant inherits CCD's fixed-point residual. And root motion
means nothing without drifting clips — starter content authored in
place simply yields zero deltas, which is the correct answer.
