# Introduction

RE is an open-source game engine: the runtime and editor are written in
Rust, services and tooling (servers, build farms, launchers) in Go. One
codebase targets PC and web, with console backends that can be attached
privately. Rendering runs on [wgpu](https://wgpu.rs) from a single WGSL
shader source.

## State of the engine

**Phase 1 — the engine era (M1–M15) — closed in December 2026:**
data model, streaming, render pipeline V2, GI and path tracing, the
media stack, the online side, the AI-native editor, procedural
worlds, water (rivers, FFT sea, breaking waves, floating bodies) and
cinema. A full security & bug sweep closed the era — 14 logged
findings, 13 fixed with regression tests, 1 outside the supported
matrix — and the water stack with the hardening shipped as tag
**v0.3.0**. **Phase 2 — the content era (M16–M30)** opens with the
starter kit and closes with the demo tour, booked as the Final (M28);
the living checklist is the
[roadmap](https://github.com/Isalla/rustengine/blob/main/docs/roadmap.md).

## The signature feature

Everything in this engine is built around one demo: **the camera drops
from the top-down strategy overview into a unit's first-person view —
mid-flight, with no loading screen and no cut — and hands over control
on the way.** The same stack then serves a shooter or an MMO, because
the runtime carries no game rules.

That goal shapes the design: world data streams continuously (no scene
rebuilds), quality tiers adapt per instance, and the control handoff is
a numeric blend, not a level transition.

## Three layers of documentation

| Layer | Audience | Where |
|---|---|---|
| **This handbook** | learning the engine end to end | here |
| **rustdoc** | exact API of every crate | [`/rustdoc/`](../../rustdoc/) on this site |
| **API browser in the editor** | browsing while working | still open — the Wiki milestone's last yellow dot |

The source of truth for both generated layers is the crate
documentation itself — every public item carries rustdoc, and the
handbook chapters link into it.

## Where to go next

- New to the project? [Getting Started](./getting-started.md) builds and
  runs the streaming fly-over demo in a few minutes.
- Evaluating the design? [Architecture Tour](./architecture.md).
- Writing game or tool code? [Using the Engine from
  Rust](./rust-api.md).

The living plan with every checklist item is
[docs/roadmap.md](https://github.com/Isalla/rustengine/blob/main/docs/roadmap.md).
