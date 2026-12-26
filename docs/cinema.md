# Cinema editor — cutscenes inside the game (concept, M7)

English | [Deutsch](cinema.de.md)

An editor mode in which users and the AI **build cutscenes**: the camera
flies over the map, units act out a scene, a door closes, music kicks
in — all inside the game/editor, without an external video editor.

## Building block: `Sequence` as an engine asset

The existing animation layer (`re-core::animation` with `Channel`,
`KeyValue`, `Interpolation`, `Target::Node/Joint`) is already half of
the timeline. A cinema asset is a **collection of tracks** writing to
the same scene math:

| Track type | Target | Example |
|---|---|---|
| Transform | node | marine runs to the hatch (position + rotation on a curve) |
| Camera | own path | spline with look-at point + FOV animation (dolly/crash zoom) |
| Property | node/material | hatch `open: 0→1` (uses the sockets from the tank case!) |
| Visibility | node | rubble fading in, UI fading out |
| Audio | mix | voice line + music swell at time X |
| FX | emitter | dust cloud on impact, time signal to gameplay |
| Dialogue | overlay | text/speech with lip-sync trigger (later) |

Important: **evaluation is a pure function** `eval(sequence, t) → scene
state`. That makes everything scrubbable, rewindable and deterministic —
the precondition for the editor timeline AND for offline rendering by
the AI. The bake kept that promise: `seq.bake` (and `re-offline
frames --dok`) walk the sequence frame by frame over the CPU
reference core — same document, byte-identical frames on every
machine, location-neutral manifest beside them.
With M28 the bake cuts to film: `film` (door) or `--video` (CLI)
frames the very same raw images into an uncompressed RGB24 AVI
(`bake::schneiden`) — pure byte arithmetic, no codec, so the strip
is bit-identical on every rerun and machine, and the manifest names
it under `video`. Picture only; the sound track follows with the
score.

## Editor (M7)

Timeline panel below the 3D viewport (the viewport shows a live scrub):
tracks as a list, keyframes as dopesheet/curves, camera track with
spline handles — the same selection tools as in the mesh editor (tank
case): whatever you can click, you can key. Playhead, loop ranges,
blend zones between sequences.

## Camera layer (Signature box)

The camera track does not stop at a linear `pos/yaw/pitch` path any
more. A track declared `weich` (`spur <name> camera weich`, or
`seq.track.add` with `weich: true`) drives its position through a
uniform Catmull-Rom curve over the keys — the curve still hits every
key exactly, so a track without the flag samples bit-identical to the
old linear core. Two fields per key are hold values that never
interpolate: `blick x y z` aims the camera at a point (deriving
yaw/pitch with the same math as `EditorCamera::forward`) and `fov
<radians>` sets the vertical opening angle — unset keeps
`FOV_EDITOR`, so every existing scene renders unchanged. `seq.bake`
and `re-offline frames --dok` ride the same sampler; old documents
stay byte-identical by construction (shortest-arc yaw only kicks in
beyond π).

The player gained the two cut-room conveniences: `cutscene.play`
accepts `bis` — the end of the playback range, so with `schleife` the
loop runs inside `[von, bis]` instead of over the whole sequence — and
`blende` now also covers a jump into the middle of a sequence when
`schwebe: true` asks for it. Without that flag a jump stays a
deliberate cut, as before. `cutscene.status` and `cutscene.tick`
report the active `range`, and `seq.get` names a track's `weich`.

## Dopesheet drag (timeline panel)

The `timeline` panel of the animation preset works with the mouse.
Every row lists the active clip's channels with their keys as squares
on the time scale. A press on a square selects the channel, puts the
playhead on the key and grabs it. While you drag, the key follows the
pointer — the panel calls `anim.key.move` step by step with the old
and the new time, the key's value travels with it and the playhead
pulls along. If the key would land on a neighbour, the door says no
and the key honestly stops instead of hopping over. Releasing ends
the drag. The curve lane below keeps sampling the core: the panel
stores no in-between values of its own, only doors, so the drag is a
pure view on the very document an agent edits through the registry.
Open remain curve handles (tangent editing), key creation by dragging
in the viewport, and blend zones between sequences.

## In the game

`re-cinema` player: the game pauses logic, the player hands over
control, the sequence runs, signals go to gameplay (dialog options,
spawn events). The cutscene rig (briefing camera) and the in-engine
cutscene are the same code — no "baked video" needed.

The signal half is live: a `signal` track's keys (`sende <name>` in
the recipe grammar, optional `daten` payload) land in one signal box
as the playhead crosses them — `signal.poll` reports and clears it
for gameplay, `signal.peek` counts without consuming. Scrub and skip
stay level; edges only fire while playing.

## AI operation (capabilities, from M6)

* `cinema.create(name)` / `cinema.add_camera(keys)` /
  `cinema.key(node, prop, t, value)`
* `cinema.from_script("The marine reaches the hatch and closes it")`
  — the AI uses scene knowledge (`SceneDigest`) + sockets + animations
  and builds the tracks itself; manual correction in the editor any
  time.
* `cinema.preview(seq, t)` → offscreen frames (re-wgpu already does
  this) back into the AI conversation: the AI **sees** its cutscene.

## The tour over the registry (M28)

The demo tour is door-addressable end to end — what the mouse shows,
an agent rebuilds registry by registry, no mouse: `tour.bauen` paints
the harbour from one seed (the Kiste-2 kernel, stamps in the report),
`tour.blatt` exports port and active sequence into the project sheet
(`tour.hafen`, `tour.folge`), and `tour.reise` rebuilds the whole
tour from the sheet alone — bit-identical, or an honest refusal.
The tour also has an ear: the `partitur.*` doors stack mood layers
of loop events over the live mixer and re-sequence them on gameplay
signals — the mixer paints the crossfades, and `partitur.blatt`
carries the score into the same project sheet.
