# Quickstart — a playable scene in five minutes

Getting Started builds the tool shelf. This page boots a world you can
fly through — relief, sea, props — and fills it with pieces you build
on the spot. No assets, no modelling tools, no downloads: everything
runs through the capability doors that the mouse and AI agents share,
so the scene you click and the scene an agent calls are the very same
sequence of calls.

**The honest stopwatch.** The first `cargo build --workspace` takes as
long as any Rust project of this size — one-time, and not part of the
five minutes. From a built binary, everything below is seven door
calls; they run in seconds, and the proof test that replays this
page's call list runs in milliseconds.

## The mouse path

1. **Boot the editor.**

   ```sh
   cargo run -p re-editor --bin re-editor
   ```

2. **A new world.** File menu → *Neu: desktop* (the other targets work
   the same way, they only boot a smaller world budget). This menu
   item is one door call — `project.start` — and it boots the whole
   starter world in one shot: the procedural relief and sea from a
   fixed seed, six curated primitives baked onto the ground, the
   camera framing the cluster from the west rim. You are in a playable
   scene at this point: WASD/QE fly, dragging the mouse looks around,
   the wheel sets speed.

3. **Your own props.** Open *Projekt-Einstellungen* (the settings
   window; the menu opens it through the `settings.window` door like
   everything else). Its **Grundformen** row holds seven curated
   primitives — Würfel, Kugel, Walze, Kegel, Kapsel, Ring, Platte.
   Each click calls `scene.grundform` and drops the piece onto the
   relief at the origin, standing on the ground. Fly over and look.

4. **Make it yours.** Repeated clicks compose a skyline; the outliner
   lists every node, the inspector edits its transform live. To keep
   the world, save it: the console panel (bottom of the default
   layout) takes door calls as typed lines, so save is literally

   ```text
   project.save {"path": "spielwiese.wbproj"}
   ```

   (the menu's *project.save* item re-saves once the project has a
   file path — a brand-new one declares it with this first call).

## The agent path — the same doors in JSON

Every button above is a call below. An agent (or the console, or a
script over the RPC bridge) replays exactly this sequence — and the
handbook's proof test replays it too, so this list cannot drift from
reality:

```jsonc
project.start   {"ziel": "desktop", "name": "Spielwiese", "samen": 7}
// → elemente: 6 curated primitives, already standing on the relief

scene.grundform {"art": "capsule", "masse": 0.4, "masse_b": 1.8,
                 "ort": [-40.0, 0.0, 30.0], "auf_boden": true,
                 "name": "Sendemast"}
// → netz + knoten; "auf_boden" turns the y-value into a distance
//   above the relief — the same ground rule the mouse row uses

scene.grundform {"art": "box",  "masse": 1.2, "masse_b": 0.6,
                 "ort": [-30.0, 0.0, -20.0], "auf_boden": true}   // Sockel
scene.grundform {"art": "cone", "masse": 0.5, "masse_b": 1.6}     // Spitze

netz.kompose    {"name": "Denkmal", "teile": [
                   {"netz": <Sockel-netz>},
                   {"netz": <Spitze-netz>, "ort": [0.0, 0.9, 0.0]}]}
// → one new library mesh: the parts' transforms baked into the
//   vertices and merged — a prop welded from the kit, no external

scene.spawn     {"netz": <Denkmal-netz>, "ort": [-35.0, 0.0, -22.0],
                 "auf_boden": true}

project.save    {"path": "spielwiese.wbproj"}   // workspace-bound file
```

One door's character is worth knowing: `scene.grundform` always both
builds *and* places, so the two monument parts stand in the world as
props of their own — the composed monument is the tenth node, and
`project.info` says so. That is the door behaving honestly, not the
course papering over anything.

## Why the two paths cannot drift

The doctrine of this engine: every panel click ends as a capability
call — the Grundformen row calls `scene.grundform`, the *Neu: desktop*
menu item calls `project.start`, nothing is hand-wired beside the
doors. The audit (`editor.registry.audit`) counts 294 such doors,
every live panel among them, and CI gates on that report. So the
five-minute scene you just clicked is the same ten-node project an
agent can rebuild door by door — byte for byte, on any machine that
passes the same gates.

## What to read next

- [The Editor](./editor.md) — the panels this course clicked through.
- [Capabilities & AI](./capabilities.md) — the door shelf, including
  the prop kit (`scene.grundform`, `netz.kompose`) and the starter
  world (`project.start`).
- [Getting Started](./getting-started.md) — build, test, and the
  streaming fly-over proof.
