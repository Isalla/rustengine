# Capabilities & AI

The engine's second signature idea: **every function a human can operate
in the editor is a named, JSON-schema'd capability that an AI agent can
call — the same code path, the same permissions.** The roadmap calls
this the rule of double addressability.

## The registry

`re_agent::CapabilityRegistry` holds `ToolSpec` (name, description,
parameter schema) plus a runner closure. One registry serves three
consumers: the editor UI, the in-process agent loop (`run_agent` with
an `AiProvider` — Ollama, llama.cpp, OpenAI-compatible, Anthropic), and
an MCP export for external clients. Since box AG the editor also
ships its own assistant door: `agent.run` drives the in-process agent
loop over a std-only HTTP transport — Ollama and any OpenAI-compatible
endpoint (llama.cpp's server included) answer on localhost, and the
loop's tool calls re-enter the very same registry through an
Arc-shareable door panel. Approval is a door parameter: without
`approve: true` the permission hook blocks every call. TLS, streaming
and Anthropic's wire format are refused honestly, not silently. The
provider is one central setting for everything: `agent.config` writes
the single cell that panels, the window and later AI pipelines read,
`agent.config.get` reports it (variable name, never a key value), and
`RE_AGENT_KIND`/`RE_AGENT_BASE_URL`/`RE_AGENT_MODEL` optionally boot
it at startup — no component stores a provider of its own. Box AH
completed the picture with two central settings windows: one for the
engine (generic fields in an engine file — `RE_ENGINE_SETTINGS` names
it, XDG/HOME is the fallback — plus the provider section, booted from
file first, then environment) and one for the project (fields that
travel inside the `.wbproj`). `engine.cfg.*`, `project.cfg.*` and
`settings.window` are the only doors; the windows are overlays that
open exclusively through them, so the agent can literally open the
same window the mouse uses. `audio.ai.generate` and `audio.ai.music`
turn a spoken idea into sound: the one provider answers with a strict
JSON synth patch, which the door validates against exactly the bounds
`audio.event.add` enforces and applies as a single undo step — the
assistant and the audio panel's KI row share the door, and sequencer
audio keys place the result on the timeline.
The note patch also knows the `note` field (semitone → Hz,
69 = A4 = 440 Hz); `audio.ai.music` optionally snaps tones into a
scale (`skala`) and rounds lengths onto a step grid (`raster`).
The audio document's tempo document keeps BPM, beats per bar and
subdivision as data (`audio.tempo.set`, `audio.get`);
`audio.ai.music` can borrow its grid step (`takt_raster`), and
`seq.key.set` rides the tempo: `schlag` places keys by beat number,
`rastern` snaps them onto the grid step. The effects workbench makes
sound effects data: `audio.sfx.list` shows the stock (click, step,
hit, explosion, hum, beep, splash, sweep) and the document's own
recipes, `audio.sfx.set` bakes a recipe from nine clamped numbers
(tone and noise, gliding frequency, damping, wobble), and
`audio.sfx.play` rides it live into the game — the same seed bakes
bit-identical. The audio panel carries the
workbench: the name field, the bake button and clicking a recipe row
all go through the same doors. The mixing desk hands its knobs
through the same door: `audio.sfx.play` takes `speed` (pitch and
tempo), `hall` (a reverb send to the bus that boots with the
engine), `bus` (a target bus on the live rail) and as an offset
`verzoegerung` in seconds or `schlag` in tempo beats;
`audio.bus.add` and `audio.bus.gain.set` mirror buses onto the live
rail. The arts ride the same
frames: `audio.sfx.play` takes `ruckwaerts`, `echo` (with
`echo_zeit` and `echo_ruck`), `sat` (saturation) and `pass`
(`tief` or `hoch`) with `pass_hz`. Tuning rides the
workbench as data: `audio.sfx.set` takes `stimmton` (0..=1, how far
the grid reaches) and `stimmung` (a name from the scale, `chromatisch`
being the free one); the grid acts on the recipe as it bakes. Every
event may carry `hall` (0..=1) — through `audio.event.add`, `_set`
and the AI patch — and the offline mix `audio.mix` only raises the
reverb zone when an event truly wants the room. The buses duck on
call: `audio.bus.duck.set` sets a key (another bus's name), threshold,
ratio and envelope on a bus and mirrors them onto the live rail;
`audio.get` reports the ducking on every bus.
The tour gained an ear: `partitur.setze` arranges mood **layers** of
loop events (gain, play signal, crossfade seconds), `partitur.start`
throws the opening layer in, `partitur.signal` re-sequences on a
gameplay signal — the mixer paints both ramps, bit-identical — and
`partitur.stand` reports honestly which layer sounds. Like the tour
itself, the score exports to the project sheet (`partitur.blatt`,
key `partitur.schichten`), so a `project.save` carries it in the
`.wbproj`.

## World tools

`re_agent::register_world_tools` binds a live `WorldPartition` into the
registry behind an `Arc<Mutex<…>>` shared with the editor:

| Tool | What it does |
|---|---|
| `world.stats` | time, camera, cell budget, IO telemetry, HLOD, instance count |
| `world.cells.resident` / `world.cell.state` | what is streamed where |
| `world.hlod.list` | far-field clusters |
| `world.height` | relief ground height at a world coordinate (x, z) |
| `world.cell.at` | which HLOD cell a world point falls in, with visibility |
| `world.instances.list` / `.spawn` / `.move` / `.remove` | scene editing |
| `world.camera.set` / `world.tick` | move the viewpoint, advance the simulation |

```rust
use re_agent::{register_world_tools, CapabilityRegistry, SharedWorld};

let mut reg = CapabilityRegistry::new();
register_world_tools(&mut reg, shared_world);
let stats = reg.call("world.stats", serde_json::json!({})).unwrap();
```

## Why it matters

Because editing and querying run through one door, every call is also
booked in one usage ledger per run (`telemetry.get` reports it,
`telemetry.reset` starts a fresh run, `telemetry.policy` caps calls and
latency per tool and provider side). A call over its cap is refused
before its door runs — honest rejection instead of after-the-fact
beautification — and the `telemetry.*` doors stay budget-free, so an
exhausted run can still audit and reset itself.

Because editing and querying run through one door, an agent can do
exactly what the editor does — no second scripting API to keep in sync,
no "automation layer" that drifts from the UI. The M4 editor consumes
the same registry for its own panels.

## The extension seam (M11)

Since M11, editor panels and tools arrive over one plug-in seam
(`re-plugin`, ADR-0007): a plug-in hands the host a `PluginDescriptor`
(id, minimum API version, own tool prefix) and registers through the
host's docks — `CapabilityDock` for tools, `PanelDock` for panels, with
every panel spec required to name the capabilities it is driven by.
Tier-1 (in-tree) plug-ins may serve `editor.*`/`world.*` doors; dynamic
plug-ins are restricted to their own prefix. VFX, animation, the level
editor (`level.*`: snapping, undo-safe transforms, duplicate/array with
yaw step, `level.pick*` selection via `PickBox` shells, and the
in-viewport transform gizmos — `level.gizmo.get` plus
`level.gizmo.drag/rotate/scale` commit pixel-dragged arms and rings
through the same CPU kernel the mouse uses, the window cycling kinds
with G),
the sequencer
(`seq.*`: camera/property/anim/fx/audio tracks, text recipes, CPU
sampling) with its sequence library (`seq.lib.*`: named intro/
chapter/outro documents stored as `sequenzen/<name>.seq.json` in the
workspace — list, new, open, save, rename, duplicate and delete are
doors of their own, the active sequence is one cell shared by panel
and agent — the panel's library rows list every sequence as a click
target and rename or duplicate the active one through these very
doors) and the audio editor (`audio.*`: buses, undo-safe sound
events over deterministic sine/sweep/noise and waveform
synthesis (sawtooth, square, triangle) with a named ADSR envelope,
offline mix with
peak/RMS stats, live playback on a virtual clock, WAV export) all ship
over this seam. The behavior-graph editor (`behavior.*`: finite state
machines — states with entry actions, guarded transitions and a numeric
blackboard — plus a deterministic CPU simulator) and the navigation
editor (`nav.*`: an XZ walkability grid with a deterministic A* kernel
— integer costs, no corner cuts, line-of-sight smoothing — world
collision shells as obstacles, 3D obstacle volumes (AABBs that block
their XZ footprint only where they cut the walker's walk-height band,
so a bridge leaves the ground free) and jump links (extra A* edges
over walls, cost 14 per Chebyshev cell)) ship the same way. The terrain editor
(`terrain.*`) adds a sculptable heightfield with a deterministic
value-noise kernel: equal seeds give equal landscapes — and over that
relief, paint layers (density brushes, blended preview colors) and
seeded scatter rules that rejection-sample placements within a height
band and slope cap, byte for byte on every run. The relief also rides
into the scene viewport: the window mirrors the document as a mesh with
a paint-layer color sheet and scatter tufts — `terrain.mesh` reports
the very vertex and triangle counts it draws. The behavior
machine reaches into the world too: `behavior.bind`/`go`/`tick` walk a
bound entity along paths from the navigation grid — still pure
simulation, never history. A rolling profiler (`prof.*`) rounds the set
out with runtime telemetry: frame times from the main loop and named
sections, kept in a ring the panel plots — telemetry, never history.
The window also feeds the GPU's own per-pass durations (scene pass, UI
overlay) through the same door — wgpu timestamp queries resolved a
frame behind, silently skipped on drivers without the feature.
A crash trail (`absturz.*`) leaves evidence: a rolling last-frame
crumb ring, and an opt-in panic hook that writes a readable fall
report — runtime evidence, never a document.
The material editor (`material.*`) authors a node graph whose channels
a deterministic CPU interpreter evaluates — and that a generator
compiles to a byte-stable WGSL variant, mirroring the interpreter
formula for formula. The viewport draws those compiled graphs too:
bind one and every lit mesh batch rides its pipeline variant — with
an empty or invalid document the image stays bit-identical to the
base path. Graphs can tap textures too: a texture node samples the
batch's bound albedo at the surface uv with seamless tiling — repeat
addressing, hardware mip blending and anisotropic filtering, so a
parketted map shows no hard edge and betrays no tile size (white when
the batch carries no texture) — and a channel node taps out one
component; the CPU kernel mirrors the tiling rule — linear, mip 0, uv
wrapped across the seam, sRGB-decoded — as reference samples (mip
blend and anisotropy stay hardware) and refuses, honestly, to
evaluate a texture node without a sample template.
Since M16 box 4 graphs read the scene itself: position, height,
slope and uv input nodes hand world data to the formula, and since
box 7 so does the drawn surface's own inclination (`neigung`,
`1 − |n · up|`, flat 0 wall 1 — the skin of the batch, not the
relief sheet); a band
node turns any value into a mask — a softstep ramp around an edge,
a hard step at width 0, expanded f32 chains, never a builtin curve.
Height and slope come from a relief sheet: the very grid the window
bakes from the world's relief function and binds as an R32Float
texture (`bind_relief`), eight metres per texel, two kilometres to
each side of the origin.
Both worlds tap it with one bit-identical integer rule — nearest
texel, edge-clamped, no filtering — so the CPU reference and the GPU
fragment read the same number at the same point; outside the sheet
the edge clamps, an honest bound. Without a relief template the CPU
interpreter refuses height-tapping inputs honestly, as it already
did with texture nodes. These inputs are the precondition the
material library (box 5) is authored on.
And since box 6 the ground can splat: a `kachelung` node divides
world xz by a metre tiling — terrain meshes carry no mesh uv — and
a `schicht` node mixes two cards of a viewport-bound splat array
(`bind_splats`, a Rgba8UnormSrgb 2D array hanging off the camera
binding like the relief sheet) under a mask, both through the same
seamless tiling sampler. The mix formula is the `mischung` one; the
CPU reference taps the array templates in `Taster::kacheln` with the
identical wrap rule. An index past the end clamps to the last layer
on the GPU and refuses honestly on the CPU without a template; with
no set bound, one white layer holds the binding. The base path never
touches any of it — its image stays pinned.

Since box 7 the viewport grounds itself in that splat path by
default. A second material program slot (`bind_terrain_graph`) runs
the curated ground graph — `kachelung` tiles world xz, `neigung`
masks grass on flats and rock on hangs through a `band`, `schicht`
mixes the two cards — and the window flags only terrain batches
(`terrain: true`) to route through it, embedding the grass and rock
cards as bytes so the browser boots without a disk. A door
(`terrain.splat`) reads and sets the rule — tiling, band edge and
width, roughness, and an `an` switch that falls the ground back to
its painted colour-sheet sprite when off; the panel clicks the very
same door. The terrain mesh is built from the doc's own grid while
the relief sheet follows the world's relief function; masking on the
surface's own inclination keeps the grass-rock band on the visible
hangs even where the two disagree — a documented boundary. The proof
run showed the headless stamps never contain a terrain doc, so no
gold stamp moved — the guard holds them in place rather than
re-pinning on suspicion.

Box 8 proved the grazing-angle promise the same sampler carries: a
GPU suite lays a red-white striped map on flat ground and looks
almost horizontally over it; just under the horizon the strips keep
full contrast, where isotropic mip stepping must average them to
mush — on the material route and on the curated ground program
alike. Where an adapter lacks anisotropic filtering the suite frees
its expectation instead of failing, and `anisotropie_stufe()`
reports which level really applies (8 or clamped 1, 0 before init).
The documented boundaries: sea and foam are pure procedural, no
sampler to act on, and the base pipeline stays pinned to mip 0 for
CPU parity; no stamp run carries a textured surface, so the golds
never moved.

The prop kit (box 9) puts props behind doors on both sides:
`scene.grundform` builds any of the nine primitives — the mesh lands
in the library and the node rides the very spawn machine of
`scene.spawn`, so the ground rule (auf_boden), vater and material
checks read identically for both spawn doors; `netz.kompose` bakes
per-part transforms into the vertices and unions library meshes into
one composed prop (a documented boundary: geometry only — normals
recomputed, uv and per-part materials fall away; one prop wears one
material at spawn). The settings window shows a „Grundformen" row:
seven curated buttons, each clicking the same door the agent calls,
and no rejected call changes the project fingerprint.

The seam's bookkeeping is itself addressable: `editor.registry.audit`
reports whether every live panel has a callable door and every preset
binds only existing capabilities — `re-editor --registry-audit` turns
the same report into a CI gate. Its live state, December 2026:
**306 tools / 17 panels / zero problems**.

## Template targets (M16)

A project declares where it wants to ship: `project.new` takes
`ziel` (`desktop` · `web` · `steamdeck` · `switch-1` · `switch-2` ·
`ps4` · `ps5` · `xbox-one` · `xbox-series`) plus `welt` (`leer` or
`bestueckt`), and `project.vorlage.set` moves an open project between
targets — the same door the settings window clicks, so mouse and
agent share one switch. The choice is stored in the `.wbproj` sheet;
old files stay byte-identical because desktop-and-empty is implied.

The audit grew a `profile` section: per target it lists the doors
that target does not carry — no loaders, no cpal device doors and no
microphone for `web`, no loaders for the consoles (the promises
written in `docs/web.md` and `docs/console-porting.md`) — plus the
target's hardware hints (`hinweise`: devices built in or reachable as
accessories, such as the headset jack on a controller) and the open
project's choice. Doors never vanish (parity doctrine): a host filter
on the tool board itself refuses any door before it runs when the
open project targets a platform that does not carry it — window,
agent and wasm guest hear the same refusal, naming the target and the
reason. Only doors this build never registered stay unknown. No
console target locks the microphone: the controller jack is the
common accessory path, and the door honestly lists whatever is
plugged in. This is
a capability promise, not a quality tier; the withdrawn M13
downgrade ladder stays withdrawn.

## Populated world (M16 1c)

`vorlage.bauen {samen?}` is the build door of the populated world —
one click in the settings window, one call for the agent. It writes
the open project's target recipe into the sheet (`einstellungen`, key
`vorlage.rezept`): the seed, the target's world budget as half
flight distance, and the sea line, and sets `welt` to `bestueckt`.
Setting the world back to `leer` removes the recipe — an empty world
keeps no commission. The budget is a template choice (what a new
project honestly shows, sized by display and memory of the target),
not an engine limit: desktop keeps the proven 2 · 3600 m flight,
steam deck and switch 2 fly 2 · 1760 m, ps5 and xbox series 2 · 2560 m,
ps4 and xbox one 2 · 1280 m, switch 1 2 · 960 m, web 2 · 640 m.

A boot that loads such a sheet (`--scene file.wbproj`, window or
headless) follows the commission: the seed shifts the terrain field
deterministically, the budget sets the seeding range, the recipe's
sea appears when no `--meer` flag was given, and the camera stands at
the west end looking over the world the target shows. Hand-set flags
outrank the recipe; without a recipe every pixel stays as proven —
all four gold stamps (idle, baseline, sea, foam) hold byte-identical.
`re-editor --vorlage <ziel> <out.wbproj> [samen]` writes a template
file through the very doors the agent uses (`project.new`,
`vorlage.bauen`, `project.save`). Proof: all nine targets, two
headless runs each at 120 frames — every pair byte-identical, the six
distinct budgets render six distinct worlds, and seed 0 versus seed
1337 on one target renders two.

## Assets and curated scenes (M16 Box 2)

Templates boot into worlds, and a world wants real things in it. Four
additive doors put them there — the mouse and the agent walk through
the same ones: `asset.lade {pfad}` imports one `.glb`/`.gltf` into the
library without replacing anything, deduplicating by file stamp (load
the same model twice, get one copy); image textures embedded in the
model are written next to it and pointed at — a hand-painted file
already sitting there wins. `scene.spawn` places a mesh instance with
position, rotation, scale, an optional motion (`schaukel`, `welle`,
`schwimm` — read at draw time, so wind and water move headless too)
and an optional `auf_boden`: the Y value then counts as a distance
above the template relief at that spot (one shared truth in
`re_world::relief`, seeded by the sheet's recipe), so curated props
stand on the ground on every target. `scene.bewege` changes a node,
`scene.despawn` removes it.

The asset store itself is readable too. `re-pack` keeps content in
addressed archives (mounted as an overlay), and four stateless read
doors expose that library on the same registry: `db.liste` lists every
path across the given archive(s), `db.suche` filters those paths by a
case-insensitive substring, `db.eintrag` reports one path's presence,
SHA-256 fingerprint and byte size without ever reading its content, and
`db.pruefe` re-reads each entry against its stored hash and lists the
broken ones. All four are pure reads — nothing is written, extracted,
created or signed; integrity is checked, never healed.

The release layer on top is readable too. Four more stateless doors,
prefixed `paket.`, inspect the deliverables `re-pack` builds:
`paket.stand {pfad}` reads a release.toml and reports its name, version
and file pairs (source → destination); `paket.pruefe {pfad}` compares a
sealed archive against its sidecar manifest (hash and size must match)
and reports intact plus, on a finding, the reason; `paket.arzt {ordner}`
walks a staging directory read-only and lists every complaint (unreadable
`.rpak`, malformed manifest, non-UTF-8 file); and `paket.rex {pfad}`
looks inside a file and reports whether it is a valid ELF64 (type,
machine), whether an `REX1` signature trailer is present and its key id —
without ever executing or writing anything. Like the `db.*` doors these
only check, never heal: sealing, assembling and signing stay out on
purpose, and the Ross manifest/catalog (which has no on-disk reader yet)
is left for a later box.

`vorlage.kur {pfad}` stitches those doors into one cut: a manifest
(a JSON file with `modelle` and `instanzen`) describes where which
asset stands at which scale, and instances tagged `ab_ziel` appear
only on targets whose world budget reaches that mark — the web
template gets the curated selection, the desktop gets the full scene.
Everything in such a scene is a curated file: meshes arrive through
the image-to-model pipeline and a human rescue pass (voxel-remesh
silhouette, hand-set colours where the shipped atlas is broken),
never through procedural generation. `re-editor --vorlage <ziel>
<out.wbproj> [samen] [--kur <manifest>]` builds a template sheet,
recipe and curation both, through the doors above.

## Import doors (M16 Box 3)

Everything the editor shows should be enterable through a door, so
box 3 opened the four media kinds to raw files — and the mouse walks
through the very same ones (each panel row below calls the door by
name, the console reaches all of them anyway):

- **Heightmaps**: `terrain.raw.lade {path, breite?, hoehe?, seiten?,
  skala?}` reads a raw u16 little-endian grid or any decoded image
  (greyscale luminance folded onto the 0..=65535 range) and stamps it
  into the terrain document, nearest-neighbour decimating oversized
  grids down to `seiten` (1..=128) with pure integer steps; rejected
  calls leave the document untouched. `terrain.raw.schreibe {path}`
  writes the support points back as raw u16-LE — raw → document →
  raw is byte-identical. The terrain panel gained a path field with
  both buttons.
- **Audio samples**: `audio.sample.lade {path, spielen?}` decodes a
  WAV file (16-bit PCM or 32-bit float, mono or stereo — the same
  codec the mix export writes) and hands the mixer a sample cell;
  `spielen` starts it as a 2D voice on the master bus. The sheet
  stays untouched — the sample lives in the live engine. The audio
  panel row loads and starts one file per click.
- **Room acoustics core**: `re_audio::raumklang` decides by geometry
  rather than authoring luck: reverb zones (circle, preset, share),
  occlusion by discs (rational chord damping, an unobstructed line
  returns bit-exactly one) and the submerged mix by depth — the
  `Klanglage` hands its decay straight through `route_reverb`. No
  editor door taps it yet; the scene supplies geometry, the hookup
  follows.
  follows.
- **Damage as a state**: `re_physics::schaden` keeps damage as a sum,
  not a flag — thresholds per material (wood splinters and breaks,
  stone spalls and cracks, metal dents and tears), glass brittle: a
  blow under the threshold leaves bit-exactly nothing; energy splits
  into swallowed and passed, repair lowers the stage (for glass: swap
  the pane). The `bericht` reads ASCII; no `schaden.*` door taps it
  yet.
- **Deterministic fracturing**: `re_physics::zerbruch` chunks a box
  by seed — fragments as intersections of half-spaces that never
  overlap and fill the object exactly; same blow, same seed ⇒
  bit-identical the same ruin. `wurf` throws pieces away from the
  impact (speed falling rationally with distance), `als_brocken`
  hands mass-weighted cuboids with material identity to the solver
  seam. Honestly: debris-LOD and shape fidelity (a hull body)
  follow, and no door calls the fracture yet.
- **Felling trees**: `re_physics::baum` reads the fate from notch,
  depth, back-cut height and wind (clean, wind, chair, jam), weighs
  root hold against the tipping moment, and drops the trunk in a
  real jointed world — where the decision points, twins
  bit-identical. `explosion` shreds trunk and crown through seeded
  fracturing. Honestly: no door, cuboid trunks, the chair is a kick.
- **Vehicle damage**: `re_physics::fahrzeug` walks from dent to total
  loss — six parts with their own damage accounts, ripped doors drive
  on, bent axles halve the speed, the tank smokes, ignites and bursts
  on a linear countdown; its pressure is the chain's next explosion.
  Honestly: axles are not solver joints yet, doors do not fly off.
- **Building load paths**: `re_physics::gebaeude` knows every part's
  load — Jacobi rounds share it across the living bearers; `stuerze`
  blasts one wall and drops only the span above it, removes the stand
  and the progressive collapse walks floor over floor. Overload
  topples even without a blast. Honestly: no door, and fallen
  elements are state rather than rubble bodies.
- **Explosion is a door**: `re_physics::sprengung` carries the wave —
  impulse `wucht/(1+d)`, damage radius scaled per material, linear
  energy; `detoniere` counts the tanks' chain reaction, and the seam
  adapters ignite vehicle armor and blast building parts into their
  collapse. The editor door `sprengen.krater` digs its crater through
  the very carving machine the rivers use — undo-safe, blasting twice
  digs deeper.
- **Rubble knows its material**: `re_physics::truemmer` keeps the
  account of what stayed down — stones stack and settle exactly once
  (a coarse stage), splinters rot on a timer (glass 8 s, wood 40 s),
  metal lies where it came to rest, and anything below the waterline
  is handed to M25. Honestly: an account, not a pile of bodies — no
  contacts, no door.
- **The demolition stands proven**: `re-editor/tests/abriss_beweis.rs`
  chains the boxes by numbers alone — the tree falls toward the saw,
  the house walks down floor over floor, the tank chain goes off and
  dries up under the threshold, and a stone hands off at M25, where
  M14 answers with `FlachKarte::schlag`: a crater that springs back
  and rolls outward from the impact. Six gates, twin runs bit-equal,
  stamps pinned. Honestly: the windowed picture scene follows the
  picture step; the strike is a volume crater, not a splash of foam.
- **The substance table is a source**: `re_physics::substanz` keeps
  water, oil, paint, honey and sludge — each with viscosity, density,
  surface tension, stickiness, drying time and colour. In the editor
  the table lives as one cell behind two doors: `substanz.lesen`
  reports the whole set with a stamp, `substanz.setzen` corrects one
  field — junk, unknown substances and unknown fields refuse and
  leave the table untouched. Honestly: everyday approximations, no
  panel, and the shader drinks once the thin film arrives.
- **The thin film creeps instead of waving**: `re_physics::duennfilm`
  spreads a layer depth over flat ground — at most a quarter of the
  slope per seam, the fraction growing with the cube of the thickness
  and falling with viscosity. No crest rises above the highest
  before, roughness falls step by step, the amount stays bit-exact,
  twins are bit-identical, and viscosity orders the world:
  water > paint > honey. The substance table is the source
  (`Film::aus_substanz`). Honestly: floor only — wall, door and
  material tinting follow with the drops.
- **Drops creep down the wall**: `re_physics::tropfen` pushes a
  column of rows downward — by the cube of the thickness over
  viscosity, at most half per step. Trails stick: a tenth of the
  highest level ever carried, scaled by the table's stickiness,
  stays forever. The corner gathers and hands off to the floor film
  (`in_film`, like M25); rest writes skins — what is dry stops
  flowing and holds still what you touch until fresh supply softens
  it. Measured: water 35 s across 2.4 m of wall, oil 1618 s, honey
  hours, paint stalls on the way. Honestly: a single-lane column
  without a floor plan; splashes and material tinting follow with
  the door into the scene.
- **Two regimes, one border**: `re_editor::ufer` holds lake and film
  on the same footprint — a bucket into the lake is an impact with a
  wave (M14's strike), the same bucket onto the floor a film with a
  rim (box 2's creep). Trade runs only through two doors that know
  mass alone: the source door (`FlachKarte::giessen` — no pulse, no
  faces, only the level rises) and the sink door (`FlachKarte::zapfen`
  — the bed is never pierced); `Ufer::abfliessen` and
  `Ufer::schaepfen` run them, asking the receiver first. There is no
  shared wave stock: while the lake sloshes, the film still holds
  exactly the litres poured. New on the film side: `Film::leeren`.
  Honestly: the doors are explicit, no automatic flooding.
- **Materials**: `material.export {material, pfad}` writes one
  library material as engine JSON, `material.import {pfad}` adds a
  JSON back to the library with file-stamp dedup like `asset.lade` —
  importing the same file twice yields one copy, field for field.
  Meshes needed no new door: `asset.lade` from box 2 is the mesh
  import, and the settings window now exposes all three through one
  path field (load model / material in / material out).

## First world (M16 · File → New Project)

Starting a project is one call through one door, and the file menu
walks through the very same one (mouse == agent):

- **`project.start {ziel, name?, samen?}`** — a new sheet with the
  target's recipe (seed, half-stretch from the world budget, sea) and
  the curated starter ensemble: six engine primitives
  (`re_core::primitives`, hand-placed, never generated) baked onto
  the relief exactly like `scene.spawn` with `auf_boden` — plus the
  look from the west rim (`state.camera`, live from the next tick).
  The relief seed flips to the recipe's seed; a running window's
  already-baked height field keeps the boot's seed until the next
  boot.
- **`scene.neu`** — the empty map: nodes, library and recipe gone,
  name and target kept, inside the open project.

The file menu grew one `project.start` row per target (nine) plus
`Neue Scene`; the default boot stays the proven empty editor — the
idle stamp holds unmoved.

## The shelf since the media era

Four eras joined the registry after the basics above:

- **Procedural worlds (`pcg.*`)** — description-first generation:
  biome maps with density recipes and a machine-proven inpainting
  guarantee, runtime chunk generation behind the very same
  `CellSource` seam as file-backed cells, PCG graphs compiling into
  ECS schedules, hand edits as mergeable deltas, and chapter baking
  (`pcg.backe`) proven per cell: baked == streamed.
- **Water (`wasser.*`, `meer.*`, `schwimmen.*`, `gischt.*`)** — authored river
  centrelines that carve the live terrain, a deterministic FFT sea
  (storm parameter sets, the scrolling spectral patch with its
  on-device mirror, whitecaps folded from the crest trace, a
  shallow-water solver with coast mask and breaking ledger) and two
  tiers of physics coupling: bodies float on the tile, or displace
  the shallow-water sheet — with honest refusal where no solver
  stands behind. The consumer seam `gischt.*` picks up the two
  reading doors of box 5c: `gischt.stoss` hands the impact fold's
  spray to the M8 particle path (a live effect world whose bursts
  stack, age through `gischt.rollt`, and keep a book in
  `gischt.stand`), `gischt.wirkung` leads the reading door's
  wetness through the very core behind `meer.befeuchtung` —
  bit-identical parity, and a dry body stays untouched — and
  `gischt.schaum` scatters the reading door's foam value into the
  same world (`floor(foam · grains)` grains per call, the budget cap
  reporting `ueberlauf` honestly; a foam-free spot writes no burst). The
  collection is a handle on the editor context (`ctx.gischt`), and
  `gischt::tafeln` folds its live charge into camera-facing billboard
  batches the view draws — a burst shows up as foam puffs, an empty
  world (every reference pin) adds nothing.
  `meer.wetter*` drives the storm from a seeded
  synthetic pressure map — and with `meer.wetter_drift` it steers a
  floating body: wind read at the ship per interval, tile re-baked
  to match; give it a `segl` block and the ship sails on the wind
  itself (sail polar, no-go zone, keel and water drag) — and with an
  `autosteur` block a waypoint, so the course becomes state: the rudder
  beats to windward in legs and the report counts the tacks. With the
  `wind_wechsel` block the wind itself turns slowly with the world clock
  — slow enough to react — and freshens with height (ground layer up to
  the boundary height, plus veering); the pure door `meer.wetter_wind`
  is the anemometer, reporting wind, angle, factor and the height table
  before any chain runs. With an optional `welt` block the card reads its climate
  from the generated world's own feature rule instead of the seeded
  synth. `meer.brechung` looks under the water: screen-space
  refraction offset from the surface normal, Schlick Fresnel, and a
  per-channel depth fade where red dies first — optionally blending
  floor and reflection into the finished colour. And the sun dances
  on the floor: `meer.kaustik` gathers the curvature of the scrolling
  spectral sheet into a paraxial focus — crests throw bright veins,
  hollows tear the net open, and the very same Beer fade lets the
  pattern die with depth; kernel `re_render::kaustik`, its WGSL
  mirror and the door report curvature, raw focus, brightness and
  colour tap-identically — honestly a real-time approximation, not
  traced light. And deep down it grows dark: `meer.tiefenlicht`
  dampens the view ray to the floor and blues the world at camera
  depth — red leaves first, turbidity dims everything — and inside
  the Snell window about the vertical (cosine 0.75) it lays bare
  the bright surface skin, beyond it mirrored dark; kernel
  `re_render::tiefenlicht`, its WGSL mirror and the door report
  attenuation, ambient, window and skin tap-identically. And the water
  puts on its garment: `meer.truebung` reports clarity as a visibility
  depth per channel — the rational Beer form inverted exactly, red
  dying first, and at half clarity the columns halve bit-exactly;
  `meer.befeuchtung` darkens the dry ground, mixes in a cool puddle
  tint and lays a wet sheen on top — the core `re_render::benetzt`
  leaves the dry world bit-exactly unmoved at zero wetness, feeding
  M16's material era. And the wind shapes
  the clouds: `meer.wetter_wolken` drags the shell with the world
  clock, rolls fresh gales crosswind into streets and tears holes into
  the deck; a `wirbel` block winds it into a spiral-arm cyclone with a
  bare eye, and past a hard twist a tornado funnel stands in the
  core — kernel `re_render::wolkenform`, its WGSL mirror and the door
  all reporting field point, apertures and density tap-identically.
  And the sea runs: `meer.stroemung` reports the surface drift of wind
  and Stokes push, the seaward rip at the surf and a suction that
  grows with fetch — bit-exactly still in a calm world, honestly a
  first strike without consumers yet. And where a wave meets a wall it
  slams: `meer.anschlag` reports crest arrival, incidence, strike,
  run-up, hit and a foam number for the very mat the breaker foam
  falls onto — a flat sea bit-exactly never slams. And at the surf the
  tube stands: `meer.walze` reports the breaker type from relative
  depth — spuelend, rollend, stossend — along with curl and tube
  measure as authoring numbers for camera, silhouette and surfer
  station — a flat sea stands bit-exactly tubeless. And whatever the
  flow meets it carries: `meer.treiber` releases a piece of drift (a
  world position, a depth, a density), advects it through the very
  same current field as `meer.stroemung` and reports the new state,
  velocity, sink rate and status — a leaf skims and drifts away, a
  grain sinks and settles, a calm field at density 1 does not stir,
  bit-exactly. And whatever the surf kicks up over sand clouds the
  very same water: `meer.sediment` reports bed load, resuspension and
  deposition and from them the concentration — its clarity `1−konz`
  is the very number `meer.truebung` takes, one truth rather than two
  knobs; a flat sea and a rock floor stay bit-exactly clear. And the
  proof scenes reckon headless: `re_render::beweis` lets M14's slosh
  swim the striped pot floor through the water (still water shows it
  bit-exactly naked) and carries the sediment plume through time —
  flood clouds, ebb clears bit-exactly per step, the stamp chain stays
  identical from run to run.
  And in the path tracer core `re_render::pt` the glass refracts for
  real now: Snell, total internal reflection and Schlick Fresnel on an
  IOR table — without a table every diffuse path stays bit-exactly the
  old one, and a glass sphere gathers more than ten times the bare
  spot's light at its focus.
- **World clock (`weltuhr.*`)** — one deterministic time function for
  the whole world: world seconds bake the sun ray, the sky colour, the
  season's tent weights and a PCG colour dress on house trigonometry,
  stateless and bit-identical — the year rolls back onto itself, and
  the weather doors carry the clock through a full leap year. Opt-in
  through the project key `weltuhr.stellung`; without it the frame
  stays exactly as it was.
- **Fog stair (`nebel.*`)** — the volumetric stair on one answer:
  `nebel.stufe` codifies full grid on desktop, half grid with temporal
  accumulation in the browser, screen-space god rays as the floor;
  `nebel.strahl` and `nebel.schacht` march the CPU reference of the
  froxel grid (the mirror `cs_froxel` runs the same trace on the GPU)
  and report a light shaft's gain, borrowing the sun from the world
  clock when given world seconds; `nebel.godrays` runs the floor's
  radial march, which `cs_glow` mirrors tap-for-tap.
- **Screen-space glare (`glanz.*`)** — reflections, GI and the soft
  AO tier on one canonical scene: `glanz.stufe` codifies the stair
  (full march on desktop, SSGI + AO up to a browser megapixel, AO
  alone as the floor — it needs nothing but the depth buffer);
  `glanz.kabinett` echoes the reference scene (floor plus sphere,
  analytic in view coordinates); `glanz.spiegel` marches the
  reflection ray, `glanz.streu` the PCG-spread one-bounce GI and
  reports its energy ratio against the mirror, `glanz.dampf` taps
  the AO discs — all mirrored tap-for-tap by `cs_glantz` and
  `cs_daempfen`.
- **Clustered Forward+ (`cluster.*`)** — hundreds of dynamic lights
  through the production compute cull, shared honestly by both
  profile tiers: `cluster.stufe` reports the grid factors (tile 16 /
  slice 4 / cap 7 — equal for desktop and browser, and it says so
  via `geteilt`); `cluster.schwarm` echoes the canonical swarm of
  deterministic lights; `cluster.aufnahme` grades occupancy (belegt,
  voll, mittlere, höchste) and the raw sphere-test currency;
  `cluster.ueberlauf` logs what the seven-light cap cut — cut cells
  and dropped lights, in the open; `cluster.pixel` gives the
  per-pixel verdict (list, coverage, throttled) that `cs_cull`
  writes into the very same cells.
- **Virtual shadow maps (`vsm.*`)** — the cascade's successor,
  addressable: `vsm.stufe` reports the map's measures and the
  successor measure itself (constant texel/m² of per-object pages
  against the quadratically falling cascade); `vsm.einzug` drives
  the full page army through the LRU draw and reports every load
  and eviction openly; `vsm.sicht` answers the per-pixel verdict
  (placed or violated, which tile texel, how much visibility) —
  the very computation the `cs_vsm` GPU mirror writes into the same
  cells.
- **Probe volumes (`sonde.*`)** — baked indirect light, the
  runtime-cheap sibling of the offline path tracer: `sonde.feld`
  bakes the L1 probe field over the canonical hall (Fibonacci fans
  on the offline SDF ray) with energy statistics; `sonde.abfrage`
  answers the trilinearly weighted, directionally evaluated colour
  at a point — and says `innen: false` outside, never guessing.
- **Film kit (`film.*`)** — the look of the post chain, addressed
  by six stateless doors: `film.stufe` reports the honest tier
  ladder (desktop the full kit, the browser a narrow bloom plus an
  FXAA floor — one shared kernel, `geteilt` begets the lie);
  `film.bloom` walks the bright-pass tent cross on the canonical
  night ground with energy statistics; `film.schaerfe` rounds the
  depth ramp (the focal plane stays bit-identical); `film.zug`
  smears the shear field along the velocity; `film.korn` mixes
  vignette, the bijective grain word and chromatic fringing; and
  `film.fxaa` pronounces on the black-white staircase — where only
  black and white were, mid-tones appear, and smooth ground stays
  untouched. Each pass has a Zug-für-Zug WGSL mirror in
  `re-wgpu::FilmGpu`; the grain hash is word-exact on the GPU.
- **Decals (`belag.*`)** — blood, scorch and graffiti on the
  deferred wall: `belag.stufe` reports the honest tier ladder
  (texel-exact vs halved patterns, 64 vs 16 throws per wall — one
  shared kernel, the cap logged openly); `belag.kanne` projects a
  throw onto the canonical brick wall, depth-aware (mortar joints
  take measurably less colour) and box-local (nothing outside
  smears); `belag.abdruck` blends it onto the albedo with energy
  statistics; `belag.muster` proves the three arts strike
  differently; `belag.alter` ages the freshness and deletes
  expired throws honestly; and `belag.heilen` repairs the
  canonical nine-ring through a healing circle. Both core paths
  mirror in `re-wgpu::BelagGpu`, word-exact on the passthroughs.
 - **Wind fields (`feld.*`)** — the M17 flow kernel, open to the
   assistant and the developer through five stateless doors:
   `feld.stapel` builds a clipmap stack from its parameters (levels,
   cell, dt, wind, turbulence, vorticity, seed, camera), drops
   obstacles, vortices and impulses and ticks it, reporting the
   measures plus a bit-exact velocity trace; `feld.wirbel` and
   `feld.schub` show one actuation changing the trace (a vortex turns
   without inflating, a shove raises divergence); `feld.abfrage`
   samples velocity and solidity at world points; and `feld.paritaet`
   proves the serial and the pooled step agree bit-for-bit — the
   parity doctrine of `re-fields` as a callable capability. The same
   field sea, water and swimmers already tap.
- **HUD anchor layout (`hud.*`)** — the one headless read surface of
  `re-hud`, through two stateless doors: `hud.anker` places a fixed-size
  rect against one of nine screen anchors at a padding and reports
  x/y/width/height with the exact resolution-independent math a game
  uses to anchor its HUD (an anchor name is forgiving about case and
  underscores — `bottom_right` and `bottomright` are alike);
  `hud.anker_liste` names the nine anchors. Everything else in `re-hud`
  — progress bars, scrollable lists, per-frame drawing — is painting
  behind a font atlas and a window, not reading, so it stays out of the
  registry on purpose.
- **Room acoustics (`schall.*`)** — the math *under* the `re-audio`
  mixer, open through five stateless doors: `schall.ort` reports the
  pan, channel weights, listener-relative direction, distance and
  quadratic attenuation the live mixer applies to every voice
  (`spatial::pan_of`, `pan_weights`, `attenuate`); `schall.lage` bundles
  the `raumklang` shelf — reverb zones, wall occlusion, submerged mix —
  into one acoustic reading for a listener and a source; `schall.betten`
  names the four output beds (stereo, binaural, surround51, foa2d) and
  `schall.bett` splits a direction into a bed with the mixer's own laws
  (VBAP weights, FOA encode/decode, the binaural law); `schall.hall`
  lists the three EAX presets and shows which branch the reverb route
  takes (EAX sink vs. open chain). Pure reading throughout: no device
  opens, nothing plays, nothing mixes.
- **Netcode wire contract (`draht.*`)** — the machines of `re-net`
  that the dedicated server and the client both run, open through
  eight stateless doors: `draht.kodex` encodes and decodes the WBN1
  snapshot and WBD1 delta blocks byte-for-byte like the wire and
  drives the sync machine (`schnitt`: a snapshot plus a delta stream,
  tick by tick); `draht.varint` reads and writes the Go-compatible
  LEB128 leg; `draht.rahmen` knows the ten frame types, splits a big
  body MTU-friendly and replays a frame stream through the piece
  assembler (every gap reported, parity with Go's fixtures);
  `draht.sicht` applies the interest law — range, layer mask, team
  ghost-vision for the dead, the bandwidth corset — and answers which
  units a channel would see; `draht.rolle` runs prediction and
  rollback (late inputs rewind the replica, server confirms heal it)
  and its `zwilling` proves determinism by running one input stream
  punctual and late to the same state; `draht.nachspiel` bakes and
  reads RPL1 replay files; `draht.wartezimmer` pushes a command
  stream through the lobby (canonical order, so the same stream
  produces bit-identical traces as Go) and reports answers, event log
  and next sequence; `draht.stimme` frames PCM16 voice and rides the
  jitter buffer through a loss scenario (real frames vs. concealed
  fills, with the drop counters). Pure reading throughout: no socket
  opens, no datagram is sent, no device listens.
- **Cinema (`seq.*`, `cutscene.*`, `signal.*`)** — a sequence
  library, a runtime player that boots the project's intro,
  text→cutscene through the assistant door (`seq.ai.direct`),
  signal tracks handing chapter changes to gameplay (`signal.poll`
  consumes each event exactly once), a deterministic frame bake
  (`seq.bake` — the same door the `re-offline frames` CLI uses), and
  a camera layer over it: `spur <name> camera weich` rides a
  Catmull-Rom curve through the keys, keys hold `blick` (a look-at
  point) and `fov` (crash zoom, radians), and `cutscene.play` takes
  `bis` for a loop range plus `schwebe` to blend across a jump into
  the middle of a sequence.
- **Voice and hearing (`voice.convert`, `mikro.*`)** — AI voices on
  the mixer rail; microphone capture, WAV export and transcript,
  all behind doors.
- **Scripting and plugins (`script.*`, `plugin.*`)** — Lua through
  one seam door; the ADR-0007 tiers: static always, dynamic
  `.so`/`.dll` behind feature `dynamic`, a wasmtime sandbox behind
  `wasm` where guests compute but never speak.
- **API browser (`api.*`)** — the wiki's third layer inside the
  editor: `api.laden` lifts a rustdoc JSON dump (the docs workflow's
  nightly `rustdoc-json` artifact) into a catalog, `api.suche`
  searches names across all loaded crates (case-insensitive, kind
  and crate filters, sorted, capped; an empty text honestly matches
  all), `api.blatt` opens the full
  entry — docs, source, parent, children — and `api.leeren` starts
  from scratch. The API browser panel (ue5 preset, docked as a tab)
  speaks only through these four doors — it stores field texts and
  the selection, nothing else. Same files into a fresh world report
  bit-identical;
  the door answers or refuses, never trusts the file.

And a standing watch since the security phase (closed 2026-12-13):
the adversarial door fuzz battery (`tueren_fuzz`) hammers every
registered door with hostile arguments — thousands of calls on every
run. A door answers or refuses, never panics; findings live, with
their pinning regression tests, in
[`docs/bugs.md`](https://github.com/Isalla/rustengine/blob/main/docs/bugs.md).

Rustdoc: [`re_agent`](../../rustdoc/re_agent/index.html).
