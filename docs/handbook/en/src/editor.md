# The Editor

The editor is not a second application bolted beside the engine. It is one
more consumer of the same [`CapabilityRegistry`](./capabilities.md) the AI
agent uses — the rule of double addressability made concrete. Everything
the window will do with a button click is already callable by name today,
and vice versa.

## The composition root

`re_editor::EditorContext` owns every shared handle the editor needs and
wires them into a single registry:

| Handle | Holds | Addressed by |
|---|---|---|
| `state` | camera, selection, view mode, frame count | `editor.*` |
| `undo` | the `CommandStack<EditorState>` | `editor.undo` / `.redo` / `.history` |
| `project` | a `ProjectDoc` (project + path + dirty flag) | `project.*`, `import.*` |
| `world` | the ECS `World` | `ecs.*` |
| `registry` | which components are inspectable | `ecs.entity.*`, `ecs.query`, `ecs.component.*` |

```rust
use glam::Vec3;
use re_editor::EditorContext;
use serde_json::json;

let ctx = EditorContext::new(Vec3::new(0.0, 80.0, 0.0));

// The camera, through the same door the GUI will use.
ctx.call("editor.camera.set", json!({ "x": 12.0, "yaw": 0.4 })).unwrap();

// A project, saved and reloaded by path.
ctx.call("project.new", json!({ "name": "MyScene" })).unwrap();
ctx.call("project.save", json!({ "path": "myscene.wbproj" })).unwrap();
```

## Undo / redo as reversible systems

Every editor action is a `Command`: `apply` runs it, `undo` reverses it.
The `CommandStack` keeps a cursor over the history; a new action after an
undo drops the redo branch (standard semantics). Commands are generic over
their target, so the same stack drives the editor state, a scene, or a
world handle.

```rust
use re_editor::{CommandStack, EditorState, SetCameraCommand};
use glam::Vec3;

let mut state = EditorState::new(Vec3::ZERO);
let mut stack = CommandStack::new(128);
let old = state.camera.clone();
stack
    .execute(
        Box::new(SetCameraCommand { old, new: re_editor::EditorCamera::new(Vec3::X) }),
        &mut state,
    )
    .unwrap();
stack.undo(&mut state).unwrap(); // back to the origin
```

The camera fly-through itself is deliberately *not* undoable — undo is for
scene and document edits, not for moving your own viewpoint.

## Outliner & inspector over the ECS

`re_ecs::World` stores components type-erased, so the inspector needs a
`ComponentRegistry` that knows how to serialize each type it should show.
Register a type once and it becomes readable and writable through the
capability channel:

```rust
use re_editor::ComponentRegistry;

let mut reg = ComponentRegistry::new();
reg.register::<re_core::transform::Transform>("Transform");
```

| Tool | What it does |
|---|---|
| `ecs.entities` | list every live entity |
| `ecs.entity.components` | which component types an entity carries |
| `ecs.entity.get` | read one component as JSON |
| `ecs.entity.set` | write component fields from JSON |
| `ecs.query` | every entity that carries a given component type |
| `ecs.component.add` | attach a component to an entity using its registered default |
| `ecs.component.remove` | detach a component from an entity (errors if it wasn't there) |

`ecs.component.add` only works for types registered with a default
(`register_standard`); a type without one answers by pointing at
`ecs.entity.set`, which takes a full JSON value.

## Import and project files

`re_editor::import` wraps `re_io`'s model readers (glTF/GLB, OBJ with
MTL materials — the extension picks the format) behind three tools:
`import.preview` reports mesh/material/node/animation counts without
touching the open document; `import.gltf` and `import.obj` load the
file as the current project and mark it dirty. `re_editor::project`
keeps the document (`ProjectDoc`) with its path and dirty flag, so save/load round-trips are
addressable too.

## Where it stands

Today the editor ships the scene view — a free-fly camera into the
streaming world, with a headless smoke path for CI — and a full
on-screen frontend: a `default` preset with menu bar, toolbar, outliner,
inspector and console over the docking layout, resizable by grabbing
splitters and redockable by dragging tabs. Every panel is data-driven
(ADR-0001) and talks to the engine only through `EditorContext::call`,
so an agent can do exactly what the mouse can — including the
inspector's direct value editing: click a number field to type, or drag
the property name to scrub a value live (horizontal drag, UE5-style:
Shift speeds up ×10, Ctrl refines ×10; the cell keeps its old value and
the live number rides in a box under the row; every write still goes
through `ecs.entity.set`).

As of the UE-UI series the preset row also carries `ue5` — the Unreal
look as pure data (manifest + theme, no code). Its menu bar mirrors the
UE ten-fold (File … Help), reaches two levels deep through hover
flyouts, and prints a right-aligned shortcut column beside the entries
that have a binding in the manifest. Menu items, toolbar buttons and
keys all address the same capability doors, and the Window menu drives
the dock through `editor.tab.aktivieren`, so an agent can bring a tab
group forward just like the mouse. The outliner follows the UE model
too: a live search field filters the rows by name, and an eye per row
toggles the `Visible` component through the same `ecs.*` doors — a
hidden entity drops out of the pick pass (`level.pick`) just like it
dims in the list. The inspector now reads like the UE Details view: an
entity header with the component count, vector rows with colour-coded
X/Y/Z axis letters, and a reset arrow on every number that deviates
from its type default — the arrow writes the default back through the
same `ecs.entity.set` door, and the default itself comes from the new
`ecs.component.default`, so an agent can read and restore exactly what
the mouse shows. The bottom strip carries the last two UE staples: a
Place Actors palette — a searchable list of the primitive classes that
spawns through `scene.grundform` — and a Content Browser reading the
open sheet's library through `asset.liste`, where clicking a model
spawns it via `scene.spawn`; both reuse existing doors, so the mouse
and the agent stay side by side. The toolbar finally carries a
transport group — play, stop, jump-to-end, followed by the live
sequence clock read from `cutscene.status` — and the bottom line
reports the camera position beside the project and selection state,
again through existing doors only. The last box brought menu status
marks — entries bind to a reporting door (`level.snap.get` shows the
radio dot on the active grid step, `editor.panels` the check marks of
the dock compass) — and the window menu can now hide and recall every
core panel through `editor.panels.sicht`, with the frame applying the
wish on its next pass. A final parity pass made the two presets equal
in reach: the `default` menu bar gained the same View, Create, Actor,
Tools and Window menus (in its own plain wording) and the same
transport toolbar group, and both presets' Window menu now lists every
panel in the catalog with a live check mark — so mouse and agent meet
the same 33 chrome doors in either look. A guard test
(`presets_binden_die_gleiche_funktionsflaeche`) keeps the two manifests
bound to exactly one capability set; appearance and layout remain the
only legitimate difference.

A follow-up pass (Kiste UE8) asked whether the presets expose *every*
engine feature, and the honest answer shaped the work. Most of the
"look" families — `film.*`, `nebel.*`, `vsm.*`, `glanz.*`, `meer.*` —
are stateless reference mirrors: they compute a CPU echo of a shader to
prove it bit-for-bit, but store no current setting and never touch the
viewport, so sliders over them would be a facade. The one look control
that genuinely moves the picture is the **world clock**
(`weltuhr.stellung`): the host reads it every few frames and drives the
sun direction and sky color from it. The new **World & Light** panel
(`weltuhr`) puts a face on exactly that lever — six number fields (day
length, days per year, latitude, tilt, start time, time factor), a live
sun/sky preview through `weltuhr.abfrage`, and Apply / Defaults / Clock
off buttons that write and clear the setting through the same
`project.cfg.*` doors the agent uses. No new door was added; the panel
reuses the live path only, so the audit stays honest and the idle image
pins are untouched.

A later box (Kiste UE9) turned the **Terrain** panel from a viewer into
a workshop bench. The height brush and the paint brush now accept an
optional `bereich` mask — a rectangle (`von`/`bis`) or a free polygon
(from three support points up) — so one stroke only lifts the marked
area, and without a mask it keeps computing bit-for-bit. The panel
shows the whole toolset: a mode row (raise / lower / smooth) with
number fields, a paint target layer, one row per layer with a visibility
check mark, Clear and Remove buttons (clicking the name sets the paint
target) and the mask picker — rectangle corners and polygon points are
placed by clicking the minimap, which draws the area as an overlay.
Every deed still goes through an existing `terrain.*` door; the mask
travels as a computed value in each call rather than as editor state,
so no new door appeared and the registry stays at 398 tools.

Kiste UE10 added the right-click **context menu**. `UiInput` gained a
`right` flag (a right-click never claims input, so widgets stay
untouched) and the window loop forwards the right-button edge, except
on the viewport where the command right-click still rules. Each surface
answers a right-click with its own menu: an outliner row offers
select, deselect, hide/show (the eye's `Visible` path) and *edit in
inspector*; a content-browser mesh offers *place in scene* through
`scene.spawn`, a source file offers *load* through `asset.lade`; the
terrain minimap offers rectangle corner and polygon point at the
clicked support point, plus *end masking*, and a layer row offers
paint target, visibility, clear and remove. The menu draws last, above
every panel, and while it is open the panels go silent — a press
inside an entry fires on release, a press anywhere else merely closes
it. Every entry is either an existing door call or a plain panel
state change the left-click path already performs, so the box added
neither a door nor a panel.

Kiste UE11 closed the biggest gap between doors and screen: the sea.
The `meer.*` family — 28 doors for the wave sheet, the rollers, the
foam, the optics and the weather — was the engine's largest capability
group without a single widget. The new **Sea panel** is a workbench,
not a power: its layout is built from the doors' own schemas while it
draws — a heading per section, one field per schema key, a toggle per
boolean, one button per door — so no second list can ever rot, and a
parity test holds table and registry together. Field text becomes an
argument honestly: an empty field is never sent (the door keeps its
default), numbers stay numbers (`0` included), seed words stay words,
vector fields arrive as number lists, and unreadable text reports
itself instead of vanishing; the nested sail, autopilot, wind-change
and world blocks stay agent-only. A click runs its door through the
core and the answer lands in the panel's report line. The panel
announces itself with five representative capabilities and hides by
default, so every image pin stayed bit-identical; the registry now
counts 398 tools and 23 panels — one face, no new door.

Kiste UE12 gave the generative kernel its own face. The fourteen
`pcg.*` doors — world id, layer streams, chapter scatter, clipmap
cells, streamer marches, maps, inpaint, bake, graphs and hand-edit
authorisation — had one thing in common: none had a widget, yet every
one read from the same parameters document. The new **Procedural
panel** is a workbench on exactly that document: its text field is
the single entrance, a template button hands the kernel a two-layer
starter document, and the plan — headings, one field per schema key,
a toggle for the boolean, one button per door — is again built from
the doors' own schemas, so it cannot rot. Compound shapes are split
honestly: coordinate pairs become two number fields (both or a
report), node chains and edit lists become JSON text fields, and
whole numbers leave as integers because several doors demand them.
A door that answers with a `dokument_neu` — the graph build, the
paint set — holds it ready to adopt, and the workbench keeps working
on the returned world. Empty fields are never sent; the door keeps
its default and its refusal of a missing one stays an honest report
line. The panel announces itself through five representative doors
and hides by default, so every image pin stayed bit-identical; the
registry now counts 398 tools and 24 panels — one face, no new door.

Kiste UE13 put the mixing desk on the screen. The Audio panel had a
face already — demo, mix, stop, a played event, a baked effect — but it
went only ten of the family's twenty-four `audio.*` doors; twelve had no
widget at all: the bus list, its gain, its sidechain, the event table's
two remaining verbs, the document's load and save, the WAV export, the
tempo, the sample stock and the device. The panel grew a desk under the
workbench: a tempo row that steps five beats either way through
`audio.tempo.set`, a file row whose path field feeds `audio.load`,
`audio.save` and `audio.wav`, a bus row that opens a named bus through
`audio.bus.add` and asks the box's own stock through `audio.sfx.list`,
a device row (`audio.geraet.an`, `audio.geraet.aus`) that reports an
honest refusal when no sound box was built, and a bus strip whose rows
step gain by a quarter through `audio.bus.gain.set` and switch the
sidechain with `D` through `audio.bus.duck.set` — `master` as key, an
empty one to switch off. Event rows carry two small buttons now: `S`
toggles the loop through `audio.event.set`, `x` removes through
`audio.event.remove`, and the werkbank row gained a second button that
feeds the same name into `audio.event.add`. There is no slider widget in
the toolkit, so every step is a door call rather than a drag — one truth
per press, and no state that a pin could drift on. The panel's catalogue
entry now binds exactly the twenty-three doors it drives, and a coverage
test holds that table, the registry and the catalogue together; the one
remaining `audio.*` door, `audio.tick`, is the editor's own clock and
stays out of the panel's reach. Labels went into the ue5 theme only —
the fallback shows a raw id, which is the existing convention for the
plain preset. Since the default preset places no audio panel, every
image pin stayed bit-identical; the registry still counts 398 tools and
24 panels, and the doors without a widget dropped from 228 to 216 — one
face, no new door.

Kiste UE14 put the sound desk on the screen. The recording family
(`mikro.*`, five doors) and the acoustics family (`schall.*`, five
doors) shared one fate: registered in every profile, seen by no face
at all. Now one panel covers both — the recording holds the recorder
and the room reads ride the same cap — so the desk carries the ten
doors under id `klang`: a scrolling row of fields per schema, one
button per door, and a report slot that takes the result or the
refusal. Composite shapes get composite widgets: a source, listener,
view or right pair opens two number fields and sends only when both
are filled, and the zone and wall lists take JSON in one line. Empty
fields are never sent and whole numbers stay whole — `mikro.start`
counts devices in integers, not in floats. The five acoustics doors
read pure numbers, so even a headless run reports pans, beds and
reverbs; `mikro.status` answers without a sound box too — it names the
blend `gebaut:false` — and the recording doors say their piece
honestly. The catalogue binds exactly those ten doors, a coverage test
holds buttons, registry and catalogue together and a driving test
presses every one of them. The registration lives in the microphone
plugin and the desk hides by default, so every image pin stayed
bit-identical; the registry now counts 398 tools and 25 panels, and
the doors without a widget dropped from 216 to 206 — one face, no new
door.

Kiste UE15 handed the terrain paperwork to the relief panel. Nine
`terrain.*` doors — create, save, load, height, blend, validate, the
meshing proof and the two scatter caretakers — had been registered
since the panel's first box yet never met a mouse. They did not need a
new face: the terrain panel already owns the family, so a document
deck slotted between its status line and its brushes. Five rows: a
path field with create, load and save beside it; five number fields
for the relief's blueprint (sides, mesh size, seed, octaves, height);
a measure row that reads the height at a world point and the blended
colour at a support-point index; a check row with validate, the
meshing proof and clear-scatter; and a rule name with its remove
button. Like the sound desk, the raw door ids are the button labels,
so the audit sees exactly what the mouse presses. Empty number fields
fall back to their defaults and empty musters (a path, a rule name)
say so plainly instead of dragging a door through a hollow argument.
Three tests hold the box: the table against the registry, full
arguments well-formed against every door, and a driving test that
presses all nine through a real workspace file. No panel was added, so
the registry still counts 398 tools and 25 panels — the doors without
a widget dropped from 206 to 197, one face serving nine more doors.

Kiste UE16 handed the behavior paperwork to the behavior panel. Ten
`behavior.*` document doors — add and remove a state, add and erase a
transition, hang an entry effect, declare a blackboard variable, run
ticks, save, load and the demo — had been registered since the panel's
first box, and nine of them had never met a mouse. The panel already
existed; its start and tick buttons have long driven the simulator.
The deck slotted five rows under the state list instead of adding a
new face: a name field with `behavior.state.add` and
`behavior.state.remove` beside it; a guard row where from, to,
variable, operator and value become an edge ("Kante+") or are erased
again ("Kante-"); an effect row whose action decides whether the last
two fields mean variable plus value or delta, or a token ("Wirkung+");
a blackboard row with name, value, tick count and their doors; and a
file row that saves, loads and fetches the demo. Where a door wants a
guard and the field stands empty, the deck steps in with honest
defaults — alarm greater than 1, emit with token "gesehen" — while a
missing must-have (a name, a path) fails openly into the console.
Three tests hold the box: the table of ten doors against the registry,
full arguments well-formed against every door, and a driving test that
presses the whole deck through a real workspace file. No panel was
added, so the registry still counts 398 tools and 25 panels — the
doors without a widget dropped from 197 to 188.

Kiste UE17 gave the system's own doors a face. Fourteen doors —
seven `editor.*` (camera get and set, history, undo, redo, the panel
compass and its visibility switch) and seven `plugin.*` (the five wasm
sandbox doors plus the native loader's list and load) — had never met
a mouse, and none of them belongs to a panel that owns its family. So
the box added a twenty-sixth face rather than borrow one: a System
panel, never visible by default and reachable through the Window menu
or through `editor.panels.sicht` itself. Its rows follow the doors:
five number fields with fetch and set for the camera — empty fields
are never sent, so a set moves only what was asked — a history row, a
dock row whose name field drives show, hide and toggle, and the
plugin rows: sandbox status and module list, a workspace path into
the sandbox, module, function and argument fields with call and
unload, and — in builds with the `dynamic` feature — a native row
that lists the loaded plugins and pulls a `.so` from the workspace.
The two loader doors stay out of the panel's catalogue entry, since
the audit wants every advertised capability live in every build.
Three tests hold the box: the table against the registry, full
arguments well-formed against every door, and a driving test that
presses the deck — with the `wasm` feature it walks a real guest
module through load, call and unload. The panel hides at boot, so
every image pin stayed bit-identical; the registry now counts 398
tools and 26 panels in every profile, and the doors without a widget
dropped from 188 to 174 — one face, no new door.

Kiste UE18 handed the material panel its remaining document doors.
Eight of the thirteen `material.*` doors had never met a mouse: create
an empty graph and compile it to WGSL, remove a node and rewrite a
constant one, chain an input onto a source, bind a channel output and
loosen it again, and save and load through the workspace. The panel
already owned the family and its five reading doors, so a document
deck slotted between the colour flecks and the node list instead of
adding a face: a path row with save, load and new; a node-id row with
remove and the WGSL compile; a value row that writes a number into the
constant node; a chain row where input name and source id become an
edge (an empty source falls back to the input's default); and an
output row with channel, node id, bind and loosen. Raw door ids are
the button keys again, so the audit sees exactly what the mouse
presses, and a missing must-have (a path, a node, a channel) fails
openly into the console. Three tests hold the box: the table against
the registry, full arguments well-formed against every door, and a
driving test that builds a real graph — chains, writes, removes,
binds, compiles and saves it to a workspace file, deletes it and
loads it back. No panel was added, so the registry still counts 398
tools and 26 panels — the doors without a widget dropped from 174 to
166.

Kiste UE19 handed the navigation panel its document deck. Eight
`nav.*` doors had never met a mouse: lay a fresh grid from columns,
rows and cell size and prove it sound, block and loosen a rectangle of
cells, take away an obstacle volume and a jump link, and save and load
through the workspace. The panel owned the family and its live buttons
— demo, build, path, volume, link, clear — long ago, so a document deck
slotted between the status row and the map instead of adding a face: a
grid row that builds (`nav.new`) and audits (`nav.validate`); a block
row where two integer pairs "x,y" wall cells off or free them again;
an obstacle row that names a volume and erases it; a link row that
pairs two world coordinates and removes the edge between them; and a
file row saving and loading by path. Raw door ids are the button keys
again, so the audit sees exactly what the mouse presses, and an empty
must-have field papers over nothing — an honest default would lie
here, so it fails openly into the log. Three tests hold the box: the
table against the registry, full arguments well-formed against every
door (only `nav.validate` is honestly empty), and a driving test that
lays a real grid on the sea world, walls a rectangle off and lets the
validator report it, saves the grid to a workspace file and loads it
back, and frees the wall again until the path runs open. No panel was
added, so the registry still counts 398 tools and 26 panels, all image
pins stayed bit-identical, and the doors without a widget dropped from
166 to 158.

Kiste UE20 handed the sequencer panel its document deck. Seven `seq.*`
doors — add and remove a track, set and remove a key, sample a track at
a time, adopt a whole text recipe, bake frames to images — had never
met a mouse. The panel already owned the family and its live buttons
(track, key, sample, bake, transport), so the deck slotted in between
the title and the track list rather than adding a face: a track row
that names a track and its kind and both creates and erases it; a key
row where a time and a value (JSON, or plain text as a value) set,
measure and remove a key; a recipe row that swaps the whole document
for one typed in as lines joined by literal `\n`; and a bake row that
renders the sequence into a folder of the workspace, frames per second
optional. Raw door ids are the button keys again, so the audit sees
exactly what the mouse presses, and a missing must-have fails openly
into the log instead of papering over with a default. Three tests hold
the box: the table against the registry, full arguments well-formed
against every door, and a driving test that builds a real sequence on
the sea world — a camera track, keys, a measurement between them, the
text recipe adopted whole, frames baked into a workspace folder and the
track erased again — plus the honest refusals: an empty must-have, a
crooked time, a crooked frame rate. No panel was added, so the registry
still counts 398 tools and 26 panels, all image pins stayed
bit-identical, and the doors without a widget dropped from 158 to 151.

Kiste UE21 handed the RTS-schau panel its document deck. Seven `rts.*` doors
of the strategy board — select, halt, march order, tick the clock, spin the
handoff thread, dive into a unit, return to the overview — had never met a
mouse. The panel already owned the family and its live buttons (transport,
tempo, roster), so the deck slotted in between the status line and the roster
rather than adding a face: a select row that takes a list of ids, a point or a
group number beside a halt button — the rectangle and the radius stay gifts
for the script, as the mouse already drags its selection box in the viewport;
a march row that sends the current selection to a goal — optionally over a
semicolon-separated list of waypoints and with a formation flag; a time row
where one tempo field (0..2 seconds) drives both clock doors, the plain tick
and the handoff thread; and a camera row that dives into a unit and returns to
the overview, the blend itself spun out one button away on the time row. Raw
door ids are the button keys again, so the audit sees exactly what the mouse
presses, and a missing must-have or a crooked number fails openly into the log
instead of papering over with a default. Three tests hold the box: the table
against the registry, full arguments well-formed against every door, and a
driving test on the muster board — units selected, marching across the field
and halted mid-path, the camera diving into a unit, settling the handoff and
returning to the overview — plus the honest refusals: an empty selection, a
crooked tempo, a unit id off the roster. No panel was added, so the registry
still counts 398 tools and 26 panels, all image pins stayed bit-identical, and
the doors without a widget dropped from 151 to 144.

Kiste UE22 handed the audio panel its voice deck. Seven `voice.*` doors
of the speech track — report the voice core, set base url, model and
target voice, synthesize a text and speak it, win a lip-opening curve,
bake it into an animation clip as jaw rotation, let the agent's
language model write an NPC line, convert recorded waves to the target
voice — had never seen a mouse. The panel already owned the live mixer
every voice listens through, so the deck hung under the bus strip
rather than adding a face: a core row that reports the running kernel
and sets basis, model and voice — an empty basis honestly means local;
a speech row that sends the text through the live mixer, optionally
with a play word and a tempo; a sync row whose `zeit,offnung; …`
pair-list the lipsync door saves as JSON while one button over the
bake door writes the same curve into the active clip; and a sentence
row that generates the NPC line and converts the spoken file — both
refusing openly when no language model is configured. Raw door ids are
the button keys again, so the audit sees exactly what the mouse
presses, and a missing must-have or a crooked number fails openly into
the log instead of papering over with a default. Three tests hold the
box: the table against the registry, full arguments well-formed
against every door, and a driving test on the real track — kernel
reported, target voice set, text spoken silently, curve won and baked
into a fresh clip — plus the honest refusals: no provider behind the
sentence, an empty wave path, a crooked yes/no. No panel was added, so
the registry still counts 398 tools and 26 panels, all image pins
stayed bit-identical, and the doors without a widget dropped from 144
to 137.

Kiste UE23 hung the spray deck under the sea workbench. Five `gischt.*`
doors of the wetness feed — let the impact hand over its spray, age
the particles, read the book, settle wetness onto the garment, scatter
foam into grains — had never met a mouse. The sea panel already owned
the workbench every drop runs through, so the deck joined its scroll
rather than adding a face: an impact row with mesh, run-up and mass
beside the splash button, a wetness row of strength, length and push,
a foam row placing grains at a world spot, and a clock row where one
pair of beat fields drives both the aging door and the book. Every
gift is a number field, and an empty field honestly means the door
keeps its own default. Raw door ids are the button keys again, so the
audit sees exactly what the mouse presses, and a crooked number fails
openly in the log before a gift ever reaches a door. Three tests hold
the box: the table against the registry, full arguments well-formed
against every door, and a driving test on the real feed — book read,
default impact feeding live particles, aging, the book testifying the
one impact, wetness and foam on defaults — plus the honest refusal of
a crooked mass. The `meer` and `schaum` pins render the scene
headless, never this panel, so all four image pins stayed
bit-identical, the registry still counts 398 tools and 26 panels, and
the doors without a widget dropped from 137 to 132.

Kiste UE24 hung the score deck under the sound desk. Five `partitur.*`
doors of the responsive score — lay out the layers, start one voice,
turn the mood on a gameplay signal, read the honest state, export the
score into the project sheet — had never met a mouse. The panel already
owned the live mixer the score lays over, so the deck joined its
scroll rather than adding a face: a layers row whose `name=…,ereignis=…;…`
pair-list the deck parses into the layer objects the door wants, a
start row with the layer name and a soft-start word, a signal row that
turns the mood and reads the state side by side, and a sheet row that
exports into the loaded project — refusing openly while no project is
open. Raw door ids are the button keys again, so the audit sees exactly
what the mouse presses, and an empty must-have list, a crooked number
or a crooked yes/no fails openly in the log before a gift ever reaches
a door. Three tests hold the box: the table against the registry, full
arguments well-formed against every door, and a driving test on the
real score — two events into the audio document, layers laid out, the
hard start run, the mood turned over its bound signal, the state
read, the sheet exported into a fresh project — plus the honest
refusals: an empty layer list, a crooked gain, a crooked yes/no. No
panel was added, so the registry still counts 398 tools and 26 panels,
all image pins stayed bit-identical, and the doors without a widget
dropped from 132 to 127.

Kiste UE25 bolted the streaming world onto the PCG workbench. The
twelve `world.*` doors of the agent streaming world (M3) had existed
all along — `re_agent` registers them for any host owning a
`WorldSession` — yet only the agent test rig had ever called them.
This box mounts them: the editor boots a real world session
(`crate::welt_strom`) and registers the doors through that existing
registration, inventing not a single new one. The session streams the
same ground the viewport terrain draws: every cell's payload carries
the height from `re_world::relief` at its centre, so a project that
turns the world-chord seed turns the streamed cells with it. A
three-level clipmap (64 m cells, radius two) with an 8 MiB budget
loads cells deterministically and instantly — the streamer's budget,
priority and LRU rules untouched — and the HLOD list honestly reports
zero clusters until a bake fills them. The deck hangs under the workbench
plan in four rows: a camera row (world x/z) that sets the anchor and
ticks the world, a tempo row (dt) reading relief height and the cell
under a point, a cell-address row (level, cell x/z) listing resident
cells and one cell's streaming state, and an instance row spawning,
moving, listing and removing instances beside the cluster and
overview reads. Raw door ids are the button keys again; a missing
must-have gift fails at the door with its own open message, a crooked
number or whole number fails in the deck before a gift reaches a
door. Three tests hold the box: the twelve-door table against the
registry, full gifts well-formed against every door, and a driving
test on the real world — camera to 400/0, two ticks make a cell
resident in state `ready`, height and cell read back, an instance
born, moved, listed and buried, plus the honest refusals: a missing
x, a crooked x, a negative tick, a crooked level. Twelve doors moved
into the registry (398 → 410 tools, 26 panels unchanged), every image
pin stayed bit-identical, and the doors without a widget dropped from
127 to 115.

Kiste UE26 hung the wire deck under the RTS panel. The eight `draht.*`
doors of the netcode wire contract (box G) — codex, varint, frames,
interest, rollback, replay, lobby, voice — are pure computing doors
and none had ever worn a face. The deck hangs right under the
multiplayer roster whose wire it probes. Every button builds its
arguments from its row's fields and pushes them through the existing
door: an empty field leaves the door its own duty (what may not be a
must-have, the door reports openly), a crooked number or JSON fails
in the deck before a door hears anything. The pairing is the core of
this box: whatever a door reports as `hex` the deck lays into the
shared `bytes` field, so the next read button (`knoten_lesen`, `lies`,
`schnitt`) hands that very block back into the same door — the wire
answers from one truth. Templates make every row useful at a glance:
a two-unit seed for the codex snapshot and the interest list, a
gapless three-frame stream for the assembler, a predict/gift/seal
script for the rollback run, a full create/join/reject/list lap for
the waiting room. Three tests hold the box: the eight-door table
against the registry, full gifts forming well-formed arguments for
every door, and a driving test through the real registry — write
ops echo their hex into the bytes field and read ops return it (the
WBN1 block comes back as 2 units, 300 encodes to `AC02` and reads
back as "300", the twin proves the doctrine, the replay stream
starts with its RPL1 marker), plus the honest refusals: a door that
misses its must-have value says so openly (its duty), a crooked
whole number and crooked JSON fail in the deck (its duty). The tool
count stays 410 and
the panel count 26, every image pin stayed bit-identical, and the
doors without a widget dropped from 115 to 107.

Kiste UE27 hung the belag deck under the material panel. The six
`belag.*` doors of the decal box (M18 box 7) — ladder, projector,
imprint, pattern, age, healing — are stateless computing doors and
none had ever worn a face. They fit the material panel because every
throw rubs on the wall's albedo, the very ground the panel edits.
Behind every field stands its door's default: what is left empty
stays the door's own choice; non-numeric text fails in the deck
before a door hears anything (unlike the wire contract, the belag
doors never confuse a crooked number with a missing one and say
openly what is crooked). The pairing here is the stamp: every door
answers with a `stempel` over its result numbers and the deck lays
it into the shared `stempel` field — the same button, pressed
again, must hand back the same stamp, stateless means bit-identical,
and the mouse can check it. Three tests hold the box: the
six-door table against the live registry, empty and full gifts
well-formed against every door, and a driving test through the real
registry — the ladder's stamp repeats, the projector's coverage
never seeps outside its box, strength 0 leaves every texel holy,
age past lifetime honestly means gone, the healing circle takes
five throws and spares the four corners — plus the honest refusals:
a half browser and an out-of-range x are the doors' open words,
`abc` in a number field is the deck's. The tool count stays 410
and the panel count 26, every image pin stayed bit-identical, and
the doors without a widget dropped from 107 to 101.

Kiste UE28 hung the film deck under the world clock. The six
`film.*` doors of the post kit (M18 box 6) — the ladder's rungs,
bloom, depth of field, motion blur, grain and the FXAA floor — are
stateless computing doors and none had ever worn a face. They fit the
clock because every pass rubs on the night ground, the very night sky
whose colour the clock shows in its swatch. As with the belag deck,
behind every field stands the door's own default and non-numeric text
fails in the deck before a door hears anything, while crooked or
out-of-range integers are the doors' own open words. One naming
honesty: the grain-strength field is called `koernung`, so its frame
key never impersonates the door `film.korn`. The pairing is again the
stamp — every door answers with a `stempel` and the deck lays it into
the shared field, same button twice, same stamp. Three tests hold the
box: the six-door table against the live registry, empty and full
gifts well-formed, and a driving test through the real registry — the
desktop ladder runs the full kit without FXAA and the browser rung
honestly shifts the stamp, bloom only grows (grown plus holy texels
make the picture whole), strength 0 and a closed disc rub nothing,
without disturbance no tone brightens and the same seed writes the
same grain word, the blur measurably softens its shear axis, and
smooth regions pass through the FXAA floor untouched. The tool count
stays 410 and the panel count 26, every image pin stayed
bit-identical, and the doors without a widget dropped from 101 to 95.

Kiste UE29 hung the cluster deck under the level panel. The five
`cluster.*` doors of the lighting kit (M18 box 4) — ladder, swarm,
intake, overflow, pixel — are stateless computing doors and none had
ever worn a face. They fit the level panel because that panel counts
scene objects and lays out the grid while the kit counts which of
hundreds of lights actually hit the screen. This deck carries the
series' first logical gift: `browser` is a ja/nein field (the shared
`voice_janein` words), and anything else is refused by the deck before
a door hears it — ranges and integrality remain the doors' own open
words. The honest core facts made it into the driving test: both build
stages report the very same ladder stamp, only the name flips between
`voll` and `halb` — one kernel, shared rather than hidden; the swarm's
middle pressure sits above the cap; the intake never lists more than
the cap per cluster; the overflow openly reports what the cap threw
away instead of swallowing it; and at the centre pixel the cap
visibly trims (coverage far above what survives). The pairing is again
the shared stamp field. Three tests hold the box: the five-door table
against the live registry, empty and full gifts well-formed, and the
driving test with its honest refusals (`vielleicht` in the ja/nein
field is the deck's, `16` for the screen width and `1.5` for the light
count are the doors'). The tool count stays 410 and the panel count
26, every image pin stayed bit-identical, and the doors without a
widget dropped from 95 to 90.

Kiste UE30 hung the field deck under the sea workbench. The five
`feld.*` doors of the flow-field core (M17 box A) — the clipmap stack,
vortex, impulse, query and the serial-against-pool parity — are
stateless computing doors and none had ever worn a face. They fit the
sea workbench because the sea, water and swimming all tap the very same
wind field whose soul these doors compute. The deck brings the series'
first structured gifts besides the plain numbers: pairs (`wind`,
`kamera`) read as `x,z`, and tuple lists read as `a,b,c` rows split by
`;` — vortexes (`x,z,gamma`), impulses (`x,z,sx,sz`), points (`x,z`)
and obstacles (`x0,z0,x1,z1`); a row with too few or too many numbers
and any non-numeric text fail in the deck before a door hears anything,
while integrality and out-of-range values remain the doors' own open
words. One naming honesty: the vortex-list field is called
`wirbel_liste` so its frame key never impersonates the door
`feld.wirbel`. The pairing is again the shared stamp field. Three
tests hold the box: the five-door table against the live registry,
empty and full gifts well-formed (with empty fields the stack and
parity answer with their defaults while vortex, impulse and query
openly ask for their mandatory list), and a driving test through the
real registry — the parity runs serial and pooled bit-identically and
carries the stack's very spur and stamp for the same gifts (one
kernel, shared rather than hidden), a vortex turns the spur without
inflating (its divergence falls), an impulse inflates (the divergence
rises measurably), the query reads the ground wind and an obstacle
makes the point solid, and the honest refusals — crooked `1.5` for the
level count, `0` for the cell width, an odd pair, a short tuple row
and non-numeric text in the list are caught in the deck or by the
doors. The tool count stays 410 and the panel count 26, every image
pin stayed bit-identical, and the doors without a widget dropped from
90 to 85.

Kiste UE31 hung the water deck under the terrain panel. The five
`wasser.*` doors of the water box (M14) — curve, depth, cells, band
and carve — compute and carve at the relief the panel shows:
`wasser.carve` lowers the very same live relief over the very same
etch profile through the very same history as the panel's own brush.
The doors take their water inline as a document, and the deck builds
that document from its fields — support points as `x,z;…` rows, width,
depth, and only for an authorship the finery flow, tension and
direction; the kernel is taken whole or not at all, so a half
authorship and finery without a body fail in the deck before a door
hears anything, while empty fields stay the door's own defaults. One
naming honesty: the toggles write into the same field map, so their
frame keys read `wasser/schalter.<gift>` — no deck field ever
impersonates a door. The pairing is again the shared stamp field.
Three tests hold the box: the five-door table against the live
registry, empty and full gifts well-formed (without a name nothing is
built at all, the carve door refuses openly where no relief lives,
and text in the numeric fields, odd pairs and crooked support-point
rows fail in the deck), and a driving test through the real registry —
the curve authors and reports 41 samples and a quarter-millimeter
quant length for a 400 m creek, the depth door measures the exact
distance to the polyline (wet on the full sole mid-channel, bone dry
5 m out), the cells index the wet clipmap cells along the 64 m edge,
the band returns its gold stamp with 82 crests and 80 triangles, and
two carves dig the relief deeper only for two undos to lift it back
to the untouched ground — the very way of the panel's brush. The tool
count stays 410 and the panel count 26, every image pin stayed
bit-identical, and the doors without a widget dropped from 85 to 80.

Since M4 the shelf grew around the same root: panels for level,
terrain, sequencer, audio, behavior, navigation, material, VFX,
profiler, voice, the assistant and the system — every button a door,
every door auditable (`editor.registry.audit`: 410 tools / 26 panels /
zero problems, January 2027). The editor even boots its own intro: when
the project's sequence library names a sequence, the cutscene player
drives the first frames — and stays silent when none is set.

Rustdoc: [`re_editor`](../../rustdoc/re_editor/index.html).
