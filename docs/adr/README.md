# Architecture Decision Records (ADRs)

English | [Deutsch](README.de.md)

Short records of the base decisions that shape the engine. One file per
decision, numbered `NNNN-title.md` (with a `NNNN-title.de.md` German twin).
An ADR states the context, the decision, and its consequences — it is the
durable "why", alongside the "how" in the [architecture paper](../architecture.md).

| # | Title | Status |
|---|---|---|
| [0001](0001-modular-editor-frontend.md) | Modular, preset-driven editor frontend | Accepted |
| [0002](0002-authoring-surfaces-and-ai-assistant.md) | Authoring surfaces and the AI assistant panel | Accepted |
| [0003](0003-gbuffer-first-visibility-buffer.md) | G-buffer first, visibility buffer as second surface source | Accepted |
| [0004](0004-no-telemetry-no-phone-home.md) | No telemetry, no phone-home | Accepted |
| [0005](0005-primary-target-desktop.md) | Primary target platform — modern desktop PCs (8–16 GB VRAM) | Accepted |
| [0006](0006-m9-netcode-transport-stdlib-only.md) | M9 game transport — stdlib sockets only (amends ADR-0004 rule 5) | Accepted |
| [0007](0007-plugin-architecture.md) | Plugin architecture — engine and editor features are extensions over one stable seam | Accepted |
| [0008](0008-scripting-layer.md) | Scripting layer — Lua on the capability seam, never beside it | Accepted |
