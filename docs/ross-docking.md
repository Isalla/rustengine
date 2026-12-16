# Ross docking — memo for the engine & the engine's AI

Status: **design advance, no implementation yet.** Ross (the OS,
`/home/artak/Projekt/os/ross`, spec v14 section 22) will provide a system AI
service (`ai.inference`) with two docking shapes. This document tells the
RustEngine (and any AI working on it) what that means **for the code today**
so the coupling works later without rework. German version: `ross-docking.de.md`.

## The contract in brief

1. **One contract, two shapes.** Ross' `ai.inference` will offer:
   - an **OpenAI-compatible loopback endpoint** (like `llama-server` today), and
   - a **Ross-native broker socket** (peer identity, quota, log).
   Existing `re-agent` code speaks OpenAI-compatible semantics anyway.
2. **Default = `system`.** An engine game on Ross uses the user's model out
   of the box — no model management, no API keys, no downloads. Running an
   own backend is allowed but must be configured explicitly and runs on its
   own quota.
3. **Docking != rights.** Only inference flows over the endpoint. No
   filesystem, network or system rights are "borrowed" — the broker decides
   per identity which capability applies.

## What the engine ALREADY does right (don't change)

- The provider trait in `re-agent` (`Ollama` / `LlamaCpp` / `OpenAiCompatible`
  / `Anthropic`): exactly this abstraction is the docking point. Future
  backends appear here, not in the agent loop.
- Keys only as **env var names** in `ProviderConfig` — on Ross there simply
  will be **no key**; the provider is named "system" and discovers its own
  endpoint.
- The `re-agent` `mcp_bridge` stays as the emergency path; the Ross coupling
  does not replace it, it complements it.

## What the engine must OBSERVE when writing AI code

- **Capabilities, not model names.** Game and engine code asks for
  "small/local/tts/embedding"-style capabilities (trait semantics), never
  "model XY v3". The user switching models must break nothing.
- **AI response = data, never command.** Like textures/network bytes: content
  is not executed; tools are only invoked through the shared capability
  registry.
- **Plan latency realistically.** Until Ross reaches M5 (`gpu.compute`) the
  system endpoint is CPU-only: fine for dialogue/assistant, not for
  per-frame real-time streaming. Keep engine APIs for inference asynchronous
  and abortable (good practice today — make it a rule).
- **No model files inside games.** Games reference capabilities; the system
  loads. A GGUF inside a game package would be an anti-pattern on Ross
  (doubled RAM/VRAM, no central update).

## The later docking mechanism (target, still open)

- Auto-discovery: env var (e.g. `ROSS_AI_BASE_URL`) or broker query; a
  `ProviderKind` extension named `System` in `re-agent` (~20 lines).
- Unchanged on Linux: `LlamaCpp`/`Ollama` point at localhost services. The
  same game code runs on both systems.

## Voice & screen reader (same rail, Ross spec section 22.3)

- **Voice commands map to the capability registry.** The engine's action
  space already exists as `ToolSpec` names — a voice layer only needs
  "heard phrase -> tool + args". Do not build a second command table; the
  registry stays the single source (mouse/keyboard/voice/controller hit the
  same actions).
- **STT/TTS come from the system later** (dock), so no model ships inside
  games. Keep the voice pipeline behind an async, abortable interface.
- **A11y tree: publish it once, harvest twice.** Integrating AccessKit in
  `re-editor` makes the editor readable by **Orca on Linux today** — and on
  Ross the same tree feeds the system screen reader. Custom-rendered UIs do
  not expose a tree automatically; this is the prerequisite for "free"
  screen reading, not a nice-to-have.

Reference: Ross spec `os/ross/docs/00-zielbild-en.md` section 22 (and `-de`);
repo: https://github.com/Isalla/RosS
