# Backlog — parked ideas

Ideas that are wanted but not scheduled. Each entry records the thought
while it is fresh; scheduling happens when a milestone has room for it.
Nothing here is a promise — parked means parked.

## B-1: Snapping that adapts shape (editor)

**Wish (user, 26.11.2026):** when assets snap to each other in the
editor, the engine should deform them far enough that they actually fit
together — no manual adjustment of either asset afterwards.

**Examples:**

- A wall segment stretches/miters its end so it meets the next segment
  exactly, at any angle.
- Pipes, cables or rails auto-connect to the port they snap to.
- Stairs meet a floor without a gap; terrain tiles blend at seams.
- 2D-style equivalent (our MMO case): autotiling — a piece reshapes its
  edges based on which neighbours are present.

**Design constraints (why this fits the engine doctrine):**

- **Rule of double addressability (M11):** snap-and-adapt is a registry
  tool operation. Human and AI must be able to invoke the exact same
  adaptation through the same tools.
- **Non-destructive:** the adaptation is a computed parameter (snap
  constraint + generated variant), never an edit of the source asset.
  The original mesh stays intact and the result is reversible.
- **Deterministic:** same inputs (asset, neighbour, snap point) → same
  output mesh, so it works in procedural worlds and replays too.

**Known relatives (for later research):** 2D autotiling / Wang tiles,
mesh bridging/stitching, parametric assets (shape grammars, CityEngine
style), UE snap-to-surface + procedural mesh components.

**Status:** parked — build after the editor's basic framework stands.

## B-2: Blackwell tech demo (neural tier, vendor sidecar)

**Wish (user, 26.11.2026):** once the engine is done, stand up a tech
demo that addresses the RTX 5000 (Blackwell) architecture — its new
low-precision tensor formats (FP4/MX block-scaled, FP8; note: BF16 is
Ampere-era, int8 older) — to test what the engine can do at the
high end and what genuinely cool gaming features those units enable.

**Honest constraint:** wgpu exposes no tensor cores / FP4 /
cooperative-matrix extensions. These need raw Vulkan
(`VK_NV_cooperative_vector`, `VK_KHR_cooperative_matrix`) or D3D12 —
so the demo must be a **vendor sidecar** (native module or inference
runtime feeding textures/results back into the pipeline), never a
requirement. A future device-profile box could gain an optional
*neural tier*; the portable pipeline stays untouched by it.

**Demo candidates (ranked by MMO payoff):**

1. Neural texture compression — decode via FP4 inference; several
   times more world per VRAM byte (pairs with the compression
   doctrine in rendering.md).
2. Radiance caches — bake GI by training, sample it nearly free.
3. Self-built ML upscaling / frame generation as a learning project
   around DLSS-style pipelines.
4. Local NPC inference — small models in FP4 on the consumer card.

**Status:** parked — after the engine core is feature-complete and a
Blackwell card is actually on the bench.

## B-3: Field consumers on screen (rendering, M17 follow-up)

**Wish (user conversation, 2026-12-16):** the coupling modules of M17
box 3 compute real state — `felsfeuchte`'s wetness mat, `duenst`'s
foam field — but nothing on screen reads them yet. The original image
was the M16 material node `schicht`: rain writes a wetness sheet, the
node lays a water layer over the base where the sheet is wet, and
field wind dries it back. `SzenenWind::wirbel`/`schub` plus `sample`
already prove the racing-slipstream and wake-turbulence cases.

**Shape when scheduled:**

- Tap the wetness mat like the relief sheet: one `Feuchte` scene
  input, CPU template and WGSL mirror on the same integer rule
  (nearest texel, edge-clamped); the viewport uploads the mat as a
  float sheet.
- Hillside drainage: wetness flows down the relief gradient instead
  of only drying — a few exact steps on the same grid.
- Foam readout at the shore: `duenst`'s foam field as a mask source
  for the same `schicht` node.

**Why parked:** every coupling door named in M17 is delivered and
gated; this is the display side, and it cuts into the GPU binding
path — a verified increment of its own.

**Status: done (2026-12-17)** — built in three increments on the
user's order: 85aa2f3 GPU plumbing (feuchte/schaum uniforms, R32Float
sheets, shared nearest-texel tap), d097851 the `feuchte` and `schaum`
scene inputs with `Wertblatt` — CPU probe and GPU tap bit-identical,
gated in `tests/material_feuchte_gpu.rs` — and b13777e
`felsfeuchte::entwaessern` (head-driven four-neighbour drainage,
delta buffer, inert when idle, mass-holding). The consumer is the
scene inputs themselves: `band` + `mischung` (or a future `schicht`
variant) read wetness and foam straight from the graph, and the
viewport uploads the mats through `bind_feuchte`/`bind_schaum`.

## B-4: AccessKit a11y tree (platform, decision 2026-12-16)

**Wish (user, 2026-12-16):** once the widget tree is published
through AccessKit, Orca reads the editor "for free" on Linux — and
the same tree feeds RosS' accessibility bus (spec §21). One
investment, two harvests.

**Shape when scheduled (three increments):**

1. Plumbing: `accesskit` + `accesskit_winit` behind re-platform's
   `window` feature (~60–100 lines in the ApplicationHandler);
   headless and CI stay untouched. Pulling the crates from the
   registry needs the user's explicit go-ahead first.
2. Semantic pass: the immediate-mode widget doors in
   `re-render::ui::widgets` already carry id, text, rect and focus —
   `Ui` collects a per-frame node list (role/name/value/rect) and it
   is published as the AccessKit tree. Orca can read from here on.
3. Keyboard traversal: focus is mouse-driven today; Tab order and
   focus events are their own follow-up increment.

**Why parked:** the user chose to close M17 first (2026-12-16); this
starts as a milestone box of its own afterwards.

**Status: done (2026-12-17)** — built in three increments on user
order: a79bc30 the plumbing (`accesskit` 0.25 + `accesskit_winit`
0.34 behind the `window` feature, an adapter on the window, a full
`TreeUpdate` per frame, headless and CI untouched), e3bdfc6 the
semantic pass (`Ui` collects a `SemNode` at each widget door —
buttons, boxes, tabs, rows, headers, text fields; with no reader
attached the pass stays shut, one branch into the void) and 875f843
keyboard traversal (Tab/Shift-Tab ring the focus through the
frame's door ring, Enter/Space fires the focused door, and reader
actions are mapped back through the node list onto exactly the door
the reader announces). Orca reads the editor from here on — and the
same tree stands open for RosS' accessibility bus.
