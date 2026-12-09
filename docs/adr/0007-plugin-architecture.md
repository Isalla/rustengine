# ADR-0007: Plugin architecture — engine and editor features are extensions over one stable seam

English | [Deutsch](0007-plugin-architecture.de.md)

- **Status:** Accepted
- **Date:** 2026-12-05
- **Deciders:** Waldemar Friesen (product), RE engine team
- **Relates to:** [architecture.md](../architecture.md),
  [ki-integration.md](../ki-integration.md) (rule of double
  addressability), [ADR-0001](0001-modular-editor-frontend.md) (modular
  frontend), roadmap M11

## Context

M11 targets the functional breadth of a UE5-class editor — landscape,
sequencer, VFX, audio, visual scripting, profiling — shipped as
*plugins* over one capability registry, so every window a human can
open is also a tool an agent can call. Today features are compiled
straight into their crates: `register_editor_tools` inserts closures
into the `CapabilityRegistry`, panels live in `re-editor`, and the
layout presets (`LayoutManifest`) already bind panels to capability
names and can validate those bindings (`validate_against`). The open
question: how do features ship as plugins without weakening the
double-addressability rule — and without freezing an unstable ABI
before the breadth even exists?

## Decision

1. **One seam: `re-plugin`.** A small, dependency-light crate defines
   the extension API: a `PluginDescriptor` (id, version, minimum API
   version, declared tool prefix) and a registration context
   (`PluginHost`) that exposes five docks — capability registry, panel
   registry, ECS schedule, importers, render passes. Each dock is a
   trait object behind the seam. The existing registration functions
   migrate into plugins one by one with behavior and wire formats
   untouched.
2. **The API is versioned as a contract.** A constant
   `PLUGIN_API_VERSION` plus a declared minimum per plugin; the host
   rejects a major mismatch at boot with an actionable error and warns
   on minor skew. Engine-internal crates may churn freely; the seam
   follows semver discipline.
3. **Static first, dynamic later — two tiers.** Tier 1 (default):
   plugins are Rust crates statically linked into the editor/engine
   and registered through an explicit plugin list — zero ABI risk,
   works wherever the engine works, wasm included. Tier 2 (opt-in):
   dynamic loading — native `.so`/`.dll` behind feature `dynamic` for
   first-party hot iteration, and Wasm for third-party sandboxing;
   a dynamic plugin receives only the `PluginHost`, never engine
   internals.
4. **Double addressability becomes a machine-checked gate.** Every
   panel a plugin contributes must bind at least one capability name
   in the layout manifest. A registry audit (`editor.registry.audit`,
   plus a CI gate) walks the panel registry and every preset and
   fails when a panel has no callable door or a manifest references an
   unknown capability. The engine's own panels pass the same audit —
   no exemptions.
5. **Permissions stay unchanged.** Plugin tools run through the same
   permission hook as built-ins. A plugin registers tools under its
   own prefix (`<plugin-id>.*`); reserved namespaces (`editor.*`,
   `world.*`) require Tier 1 in-tree code.

## Consequences

- (+) Each M11 breadth item lands as an additive plugin crate; the
  editor core stops growing with every feature.
- (+) The audit gate turns the repo's central doctrine into a test
  instead of prose.
- (−) The seam is now maintenance surface: new docks and schema
  changes need review and a version bump.
- (−) Native dynamic plugins are inherently unsafe; hence opt-in and
  documented as first-party tooling. Third-party sandboxing is Wasm
  only, and Tier 2 is unavailable in web builds (no dlopen).

## Phasing

Box J lands the `re-plugin` crate (seam, descriptor, host docks),
migrates the VFX and animation panels as Tier-1 reference plugins and
ships `editor.registry.audit` as a tool. Box K lands the CI gate over
the audit and closes the "no panel without a door" rule. The scripting
layer is decided separately in [ADR-0008](0008-scripting-layer.md).

## Landed (2026-12-09)

- Tier 1 shipped with Boxes J/K (seam, in-tree plugins, audit, CI gate).
- Tier 2 shipped as opt-in feature `dynamic`: the `re-plugin::dynamic`
  loader (integer version handshake first, host-stamped tier, resident
  half-loaded libraries), editor doors `plugin.load` / `plugin.list`,
  the `--plugin` audit channel and the example cdylib
  `re-plugin-hello`.
- Tier 3 — the third-party sandbox — shipped as opt-in feature `wasm`
  over the same seam: `re_plugin::wasm` runs guest modules on a
  wasmtime engine with a per-call fuel budget, hard ceilings for
  module size and linear memory, and exactly one host bridge (a log
  the host reads back) — no filesystem, no network, no clock. Guests
  are **computations, not voices**: they register no registry doors;
  the only voice is the host's always-registered door set
  `plugin.wasm.status/list/load/call/unload` (parity doctrine: without
  the feature they decline honestly). Paths pass the workspace gate
  like `plugin.load`; `--wasm-plugin` feeds the audit channel. The
  guest contract is deliberately tiny: export `memory`, `re_alloc` and
  `re_run`, and answer `re_run("__info__", …)` with a self-description
  that must satisfy the descriptor naming rules — a guest that cannot
  name itself honestly does not get in.
