# ADR-0008: Scripting layer — Lua on the capability seam, never beside it

- Status: Accepted
- Date: 2026-12-05
- Related: [ADR-0001](0001-modular-editor-frontend.md),
  [ADR-0007](0007-plugin-architecture.md)

## Context

M11 promised a scripting layer "for game logic and editor automation,
also exposed as tools". Since ADR-0007 the editor has one extension
seam, and since the audit gate the rule of double addressability is
machine-checked. A scripting layer now has exactly one honest place to
sit: **on top of the capability registry**, the same door the UI, the
agent and MCP use. Anything that bypassed the registry — a second API
surface, direct world access, "convenience" globals — would recreate
the drift that ADR-0001 and ADR-0007 removed.

Open questions the layer must answer:

1. Language: Lua (proven in engines), a Rust-native embed (e.g. rhai),
   or JavaScript — with MIT-clean licensing and a headless-buildable
   implementation (the headless CI has no display).
2. Reach: what may a script touch, and who trusts it?
3. Termination: a panel must never hang the editor.
4. Relationship to plugins (ADR-0007): are scripts plugins?

## Decision

1. **Lua via `mlua` (vendored Lua 5.4).** Mature, tiny, MIT, and the
   industry-proven editor-automation language. `mlua` builds from
   source headlessly (C VM, no system packages), so the headless CI gates
   keep working. Rust hot-loading stays exactly where ADR-0007 put it:
   Tier-2 dynamic plugins, not a scripting language. JavaScript is
   rejected for now — heavier, and it would tempt web-runtime scope
   creep before the web milestone needs it.

2. **Scripts are not plugins.** A plugin extends the engine (docks,
   descriptors, tier rules); a script is *content that uses* the
   engine — an editor macro today, later game logic. The scripting
   feature ships **as a Tier-1 plugin** (`re-script`, prefix `script.`)
   over the existing seam, so it is subject to the same audit as
   every panel and tool.

3. **The one door: `editor.call`.** The VM exposes no engine internals.
   A script gets a single handle — `editor.call(tool, table)` proxies
   `CapabilityRegistry::call` (JSON in, JSON out), plus `editor.log`
   and read-only metadata (`editor.tools()`). Batch undo, agent
   equivalence and the audit hold for scripts for free, because there
   is nothing else to call.

4. **Trusted author, bounded run.** Editor scripts are user content
   (like scene files), not hostile third-party code — but every run
   still ends: Lua's debug hook kills scripts past a step budget
   (timeouts, runaway loops), and the opened libraries are a trimmed
   base (no `os`, no `io`, no loading of C modules). The hostile-sandbox
   question stays with ADR-0007's dynamic tier (Wasm), where third-party
   code actually arrives.

5. **Two tools, no more.** `script.run` (inline code, immediate
   feedback for console and agent) and `script.run_file` (path relative
   to the project workspace — scripts are project files, versioned by
   the user, replayable by the agent). Both registered through the
   seam like every other capability.

6. **Game logic later, same VM.** Runtime scripting (entity behaviours
   in shipped games) reuses the `re-script` crate behind a runtime
   host implementation; it is a milestone of its own and needs no
   second language decision.

## Consequences

* One dependency grows: `mlua` (vendored Lua 5.4, MIT). No system Lua,
  no package installs — the VM compiles in-tree.
* `re-script` depends on `re-agent` (registry types) only; the editor
  implements a small host trait. The crate stays testable headless.
* The audit already covers the new tools: a `script.`-prefixed panel
  or tool without a door cannot land.
* Agent-authored automation and human-authored macros converge: both
  send the same capability calls, so the agent can read, repair and
  replay a user's script file.
* Web builds are untouched — `re-script` is editor-side, no wasm target.

## Phasing

Box L lands `re-script` (VM, host trait, step budget, trimmed libs)
with `script.run` / `script.run_file` as a Tier-1 seam plugin, plus
unit gates: capability round-trip through `editor.call`, loop kill,
missing `os`/`io`, duplicate registration. A console convenience
(re-run last file) and the game-logic runtime host are explicitly
later milestones.
