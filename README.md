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

**Status:** Phase 1 — the engine era — is closed and shipped as
**v0.3.0** (2026-12-13): the tool shelf runs end to end — core data
model, import/export, render pipeline V2, dynamic GI and path tracing,
the media stack, the online side, shipping tooling with a port
contract for console backends, the AI-native editor (259 registry
tools / 17 panels, machine-audited), procedural worlds, water (spline
rivers, deterministic FFT sea, breaking waves, floating bodies,
weather bridge) and cutscenes — and a full security & bug phase
hardened it: 14 logged findings, every fix pinned by a regression
test, and an adversarial fuzz battery keeps all registry doors
answering or refusing, never panicking. M13 (device profiles) was
withdrawn together with the Pi target (2026-12-09,
[ADR-0005](docs/adr/0005-primary-target-desktop.md)); the NDA-bound
console SDK backends stay in private repos, docking per
[port contract](docs/console-porting.md) (see Consoles). **Phase 2 —
the content era (M16–M30)** opens with the starter kit and closes
with the demo tour, booked as the Final (M28).

**Privacy:** no telemetry, no phone-home, no update checks. Engine
binaries only ever contact endpoints a human explicitly supplied, and
the word "telemetry" inside this repo means local performance counters
([ADR-0004](docs/adr/0004-no-telemetry-no-phone-home.md)).

## Crates

The workspace map lives on its own page:
[docs/crates.md](docs/crates.md) — the 17 Rust crates under `crates/`
grouped by layer with honest per-crate state, the binaries at a
glance, and the Go services under `services/`.

## Quick start

```sh
cargo build --workspace
cargo test --workspace
```

Headless builds without window libraries:
`cargo build -p re-wgpu --no-default-features`.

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
  [docs/ki-integration.md](docs/ki-integration.md).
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

**Phase 1 — the engine era (M1–M15) — closed ✅.** Data model,
rendering, editor, simulation, media, online side, AI-native doors,
procedural worlds, water and cinema — hardened by the security & bug
phase (2026-12-13) and shipped as **v0.3.0**. The full record of
every milestone lives in the [roadmap](docs/roadmap.md) under
*Phase 1*.

**Phase 2 — the content era (M16–M30) — running** (🟡 in progress;
working order per the author's decision of 2026-12-13: one card after
the other in number order, M16 → M28, no jumps):

- **M16** — starter kit 🟡 *running* — content a developer can feel
      (template kit, world boot, import doors, scene inputs, terrain
      splats and the material library landed)
- **M17** — simulation fields ⬜ — wind that eddies, light that bleeds
- **M18** — light & atmosphere ⬜ — the world keeps time
- **M19** — heavy geometry ⬜ — meshlets, GPU-drawn
- **M20** — deterministic threads ⬜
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
- **M29+** — reserved for the giants — parked ideas waiting for
      their number ([roadmap](docs/roadmap.md))

## Consoles

Open homebrew targets (Nintendo Switch homebrew and the like) are
tracked entirely in this repo. For devkit targets the usual industry
pattern applies: this repo only defines the backend traits; the
SDK-dependent implementation stays in the private repo of the
respective NDA holder and is built against them.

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
