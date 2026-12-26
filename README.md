# RE — Rust Engine

English | [Deutsch](README.de.md)

![RE — Rust Engine](media/hero.webp)

Open-source game engine: engine runtime and editor in Rust, services and
tools (servers, build farms, launchers) in Go. One codebase for PC and
web, with console backends that can be attached. Rendering runs on wgpu
from a single shader source (WGSL); every engine function is exposed as
a typed capability that scripts, editors and AI agents can call
directly.

RE grew out of a level editor called Worldbuilder and adopted its data
model: scene graph, meshes, materials with textures, animations and
skeletons, terrain and tilesets, plus a glTF 2.0 pipeline.

**The signature feature this architecture is built around:** seamless
switching between perspectives and genres — the camera drops from the
top-down strategy overview into a unit's first-person view with no
loading screen and no cut, handing over control on the way, and flies
back out again. The engine keeps world data, streaming and quality
tiers flowing across the transition; nothing reloads mid-flight. The
runtime itself carries no game rules, which is what lets the same
stack serve strategy, shooter and MMO. The first project putting it to
the test is a strategy game; a shooter and an MMO are the planned
follow-ups. Details: [docs/architecture.md](docs/architecture.md).

**Status:** Phase 2 — the content era (M16–M29) — is running. M16,
the starter kit, came through: template kit, world boot, import
doors, scene inputs, terrain splats, the material library,
anisotropic ground filtering, the prop kit and the quickstart course
all landed; M17 followed — the deterministic flow field with its
bit-identical WGSL mirror, Radiance Cascades and the four on-screen
coupling consumers. M18 came through too — the world clock,
froxel light shafts, screen-space glare, clustered Forward+ at scale,
virtual shadow maps, probe volumes, the film kit and the decals.
M19 came through too — the meshlet pipeline, the
visibility-buffer tier, two-path parity, per-pass GPU
timestamps and page-delivered texture streaming. M20 came
through as well — the deterministic task kernel with its
fixed join order and its first three consumers: the bake
farm, the field solvers and the KTX2 streaming
decompression, each byte-identical to its sequential path.
M21, the play-loop kit, is next. The machine
audit
stands at **361 registry tools / 18 panels / zero problems**, the
same report CI gates on. The previous era closed as **v0.3.0**
(2026-12-13); its full record — every milestone, the security phase,
the withdrawn M13 — lives in the [roadmap](docs/roadmap.md), not on
this page.

**Privacy:** no telemetry, no phone-home, no update checks. Engine
binaries only ever contact endpoints a human explicitly supplied, and
the word "telemetry" inside this repo means local performance counters
([ADR-0004](docs/adr/0004-no-telemetry-no-phone-home.md)).

## Stability

The project guards stability while it adds features — every push runs
the same gates:

- **Security & bug phase** (2026-12-11 → 12-13) closed the first era:
  14 logged findings, 13 fixed — each pinned by a regression test
  behind the door it touched — and 1 wontfix outside the supported
  matrix. The full hunt log: [docs/security.md](docs/security.md) ·
  [docs/bugs.md](docs/bugs.md).
- **Adversarial door fuzz** (`tueren_fuzz`): thousands of hostile
  calls per run keep every registry door answering or refusing —
  never panicking.
- **Registry audit as CI gate** (`editor.registry.audit`): 361 tools /
  18 panels / zero problems — every live panel has a callable door,
  every preset binds only existing capabilities.
- **Crash trail** (`absturz.*`): a rolling last-frame breadcrumb ring
  plus an opt-in panic hook that writes a readable fall report — the
  last frames say what the process was doing ([docs/crash.md](docs/crash.md)).
- **Profile matrix on x86** (`profile-tests`, `registry-audits`): the
  five feature profiles and the eight audit profiles — including the
  wasm sandbox guest — run as parallel GitHub jobs against a standing
  picture, the gates that used to cost 45-75 minutes of local chain
  time ([docs/ci.md](docs/ci.md)).
- **Lauf budgets** (`perf-budgets`): four CPU arenas — pcg field,
  relief, nav A*, cutscene interpreter — carry a calibration-ratio
  budget into every CI run, so a slow-down fails a gate instead of
  shipping ([docs/perf.md](docs/perf.md)).
- **RTS vertical slice** (`rts.*`): the playable spine of the
  signature — select, command, march, dive into a unit and back over
  the same world, byte-identical repeat runs, a scripted showcase
  (`rts.schau`) that plays the whole round trip itself, and mouse
  and hotkeys (`rts.klick` picks with a rubber-band, right-click
  commands, digits recall groups) through the editor viewport
  ([docs/rts.md](docs/rts.md)).
- **Golden stamps**: four render reference images and a nine-target
  console matrix must stay byte-identical under every change that can
  touch the picture.
- **Strict hygiene**: clippy without warnings, rustdoc with
  `-D warnings`, the whole workspace test suite — on every push.

## Crates

The workspace map lives on its own page:
[docs/crates.md](docs/crates.md) — the 18 Rust crates under `crates/`
grouped by layer with honest per-crate state, the binaries at a
glance, and the Go services under `services/`.

## Quick start

```sh
cargo build --workspace
cargo test --workspace
```

Headless builds without window libraries:
`cargo build -p re-wgpu --no-default-features`.

Want a playable scene in five minutes? The handbook's Quickstart
chapter walks the path — boot a world, place your own props — through
the same doors the mouse and the agent share:
<https://isalla.github.io/rustengine/handbook/en/quickstart.html>.

## Documentation

Published from this repo on every push (GitHub Pages):

- **User handbook:** <https://isalla.github.io/rustengine/handbook/en/> —
  [Deutsch](https://isalla.github.io/rustengine/handbook/de/)
- **API reference (rustdoc):** <https://isalla.github.io/rustengine/rustdoc/>
- **Landing page:** <https://isalla.github.io/rustengine/>

Sources: handbook markdown in `docs/handbook/{en,de}`, API docs from the
crate comments themselves (`cargo doc --workspace`).

## Architecture principles

- **Desktop hardware tier.** Designed and gated for x86-64 desktops
  with a dedicated GPU — 8–16 GB VRAM, NVIDIA Ampere, AMD RDNA2 or
  Intel Arc and newer
  ([ADR-0005](docs/adr/0005-primary-target-desktop.md)). The browser
  build and the loader-free console ports attach at the same traits.

- **One shader source.** All pipeline variants run on WGSL through wgpu;
  Linux/Vulkan is the primary target, DirectX and WebGPU follow from the
  backend.
- **One capability layer.** Editor tools, console commands and AI calls
  share the same registry with JSON schemas and a permission hook:
  [docs/ki-integration.md](docs/ki-integration.md). On the RosS OS the
  engine docks to the system AI service (`ai.inference`) as the default
  `system` provider — capabilities, not model names, inference only:
  [docs/ross-docking.md](docs/ross-docking.md).
- **One process, one VRAM budget.** Content generation runs as a module
  of the engine, not as a second program competing for video memory:
  [docs/vram.md](docs/vram.md).
- **Interfaces, not spaghetti.** Backends (graphics, platform, audio)
  implement public traits; platform-specific code is attached in a
  swappable way.

## Milestones

The living checklist with every sub-item: [docs/roadmap.md](docs/roadmap.md).
Systematic hunting grounds — threat model, audit passes and findings
log: [docs/security.md](docs/security.md) · [docs/bugs.md](docs/bugs.md).

**Phase 1 — the engine era (M1–M15) — closed ✅** and shipped as
**v0.3.0** (2026-12-13): data model, rendering, editor, simulation,
media, online side, AI-native doors, procedural worlds, water and
cinema, hardened by the security & bug phase. The record of every
milestone lives in the [roadmap](docs/roadmap.md) under *Phase 1*.

**Phase 2 — the content era (M16–M29) — running** (🟡 in progress;
working order per the author's decision of 2026-12-13: one card after
the other in number order, M16 → M28, no jumps):

- **M16** — starter kit ✅ — content a developer can feel
      (template kit, world boot, import doors, scene inputs, terrain
      splats, the material library, anisotropic ground filtering, the
      prop kit and the quickstart course all landed)
- **M17** — simulation fields ✅ — wind that eddies, light
      that bleeds
- **M18** — light & atmosphere ✅ — the world keeps time
      (world clock, froxel shafts, screen-space glare, clustered
      Forward+, virtual shadow maps, probe volumes, the film kit
      and the decals all landed)
- **M19** — heavy geometry ✅ — meshlets, GPU-drawn (the meshlet
      pipeline, the visibility-buffer tier with its material
      plate, palette array and node-graph lookups, the two-path
      parity proof, per-pass GPU milliseconds and page-delivered
      texture streaming all landed)
- **M20** — deterministic threads ✅ — the task model with
      fixed join order, no float regrouping (the re-tasks
      kernel and its first consumers — the bake farm, the
      field solvers and the KTX2 streaming decompression —
      all landed, each byte-identical to its sequential
      path on every machine)
- **M21** — play-loop kit ⬜ — games you can hold
- **M22** — physics stage II ⬜ — joints, movers, wheels
- **M23** — realities ⬜ — VR and XR
- **M24** — patch & update chain ⬜ — keep games current without
      re-downloading the world
- **M25** — water world ⬜ — everything beneath the surface
- **M26** — destruction of all kinds ⬜ — things that fall apart well
- **M27** — slow and sticky ⬜ — fluids that refuse to splash
- **M28** — final: the demo tour ⬜ — "a day in the port": one
      interactive showcase walking nearly every system end to end;
      what the mouse shows, an agent rebuilds door by door. Built
      once the engine is through — the era's closing show, not
      raw-build work
- **M29** — online build-out ⬜ — prediction and rollback, lobbies,
      gameplay replays, VoIP: what competitive play needs on top of
      M9's proven wire (joined the era 2026-12-16)
- **M30+** — reserved for the giants — parked ideas waiting for
      their number ([roadmap](docs/roadmap.md))

## Consoles

Open homebrew targets (Nintendo Switch homebrew and the like) are
tracked entirely in this repo. For devkit targets the usual industry
pattern applies: this repo only defines the backend traits; the
SDK-dependent implementation stays in the private repo of the
respective NDA holder and is built against them — docking follows the
[port contract](docs/console-porting.md).

## Contributing

Issues and discussions are welcome before larger changes. Keep commits
small; `cargo test --workspace` must stay green.

## License

MIT — Copyright (c) 2026 Waldemar Friesen. Anyone redistributing this
project or parts of it (including modified versions) must carry the
copyright notice and the license text unchanged; see
[LICENSE](LICENSE). Ported third-party code and bundled assets carry
their own notices; see [THIRD_PARTY_NOTICES](THIRD_PARTY_NOTICES.md).

A friendly request — entirely voluntary and not a condition: if a game
or tool is built with this engine, I would be glad about a credit
(„Powered by the RE Rust Engine“ in the credits, a link to this
repository, or a star on it).
