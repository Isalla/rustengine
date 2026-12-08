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

**Status:** early development. The core data model, import/export, the
first backend, the window layer, ECS and the world-streaming core are
working — including async file IO, the GPU handoff, far-field HLOD, IO
telemetry and the mid-flight strategy↔first-person control handoff,
demonstrated end-to-end by the `stream-demo` fly-over. The editor (M4)
is complete: dockable panels, live inspector, import pipelines and a
capability console, headless-testable to the pixel. The render pipeline
V2 (M5) is complete: deferred HDR, shadows 2.0, upscaling through the
temporal path, and GPU-driven draws. Dynamic GI and reflections (M6)
are complete: a Lumen-style software ray-tracing path with a world
distance field and surface cache, plus hardware ray tracing as an
optional quality switch. Path tracing (M7) is complete: a
progressive path tracer, the ray-reconstruction denoiser, and the
offline and bake modes (CPU reference cores plus tap-for-tap WGSL
mirrors, CLI `re-offline`). The media stack (M8: audio, VFX,
physics, animation), the online side (M9: the Go netcode service and
its Rust mirror speaking over a real UDP line, the headless dedicated
server, the build farm, and the WEBGPU web build with a CI pixel
proof) and the shipping tooling (M10: package filesystem, sealed
release staging, certification helpers) are landed. The AI-native
editor (M11) is nearly through: editor-breadth panels ship as tier-1
plug-ins behind one capability registry — currently 208 registry
tools and 17 panels, machine-audited so mouse and agent always walk
the same door (`re-editor --registry-audit`) — plus a three-mode
assistant panel (passive, live, chat) and a Lua scripting layer on
the very same seam (`re-script`: vendored Lua 5.4, one door
`editor.call`, budgeted runs); native dynamic plugin loading landed
as opt-in tier 2 of the seam (feature `dynamic`, doors
`plugin.load`/`plugin.list`) and AI voices ship as `re-voice-editor`
(offline reference core, opt-in TTS endpoint, dialogue behind a JSON
contract, lipsync baked into animation clips); the sandboxed Wasm
tier and microphone operation are its open
boxes. Cutscenes and intros (M15) are through: the
sequence library, a runtime player on its own clock with
clock-coupled cues, a boot-time intro, an assistant door that turns
one sentence into a reviewed, undo-safe sequence, the action &
signal track (crossed keys reach gameplay through one signal box,
`signal.poll`) and a deterministic frame bake (`seq.bake`,
`re-offline frames`) are landed. M12
(procedural worlds) has started with its seed-derivation and
generator core (`pcg.*`): worlds as content addresses, per-layer
streams, numbered variations, and deterministic chunk generation
with a content stamp — the description travels, not the geometry;
the streamer hookup and control-bitmap masks are still open. M14 (water) is
planned but not yet started;
M13 (device profiles) closes the roadmap; behind the ladder sits one
honour box: a demo tour that walks the whole engine once the
milestones are through (see the roadmap). See the milestone list
below. The NDA-bound console SDK backends stay in private repos
(Consoles).

**Privacy:** no telemetry, no phone-home, no update checks. Engine
binaries only ever contact endpoints a human explicitly supplied, and
the word "telemetry" inside this repo means local performance counters
([ADR-0004](docs/adr/0004-no-telemetry-no-phone-home.md)).

## Crates

| Crate | Purpose | Status |
|---|---|---|
| `re-core` | Data model: scene, mesh, material, animation & skeleton, terrain & tilesets, worldbuilder project; plus the runtime pose kernel (`anim`): clip→pose evaluation, blends, masked layers, fixed-step animator, CCD IK | done |
| `re-io` | Import/export: glTF 2.0, OBJ/MTL, FBX, USD (ASCII); textures PNG/JPEG/TGA/BMP/QOI/DDS/KTX2/EXR | done |
| `re-ecs` | Entity-component-system: world, sparse-set storage, schedule | done |
| `re-world` | World partition: grid cells, clipmap streaming, quality tiers T0..T4, streaming budget, HLOD, IO telemetry, ego handoff, ECS pose system (`PoseRig`/`PoseSystem` → bone matrices with tier-shared state machine) | done |
| `re-render` | Backend-neutral render layer (`GfxBackend`): camera, billboards + the deferred pipeline's CPU reference (G-buffer, clustered lighting, cascaded shadows, HDR, FSR1), render graph, UI toolkit, GI cores (radiance cascades, SDF, mesh-DF, clipmap + surface cache) | in progress |
| `re-wgpu` | wgpu backend: Vulkan/Metal/WebGPU (DirectX via wgpu); runs the deferred chain on the GPU, pixel-verified against the CPU reference; linear blend skinning (JOINTS/WEIGHTS slots, 64-bone blocks) on the forward and deferred geometry/shadow paths; ships `re-demo`, `stream-demo` and `web-demo` (browser runtime on wasm32 via the `web` feature, see `docs/web.md`) | in progress |
| `re-native` | Native Vulkan path (ash, runtime-loaded `libvulkan`): hardware ray tracing as an optional quality switch — `VK_KHR_ray_query` compute kernels, BLAS/TLAS, gates vs `re_render::meshdf` (feature `rt`, default off) | in progress (RT switch landed, M6) |
| `re-platform` | Windows, input, event loop, time (winit; headless for tests) | done |
| `re-audio` | Rust runtime mixer (M8): buses + sends, sidechain ducking, Schroeder reverb zones, 3D pan & attenuation, sample playback, SFX events, WAV codec, spatial output layouts (stereo, binaural ILD/ITD/head-shadow, 5.1 VBAP bed, 2D FOA ambisonics), the AI-voice streaming rail (`VoiceStream` ring + `VoiceEngine` contract) and the immersive seam (`ObjectTap` dry-object recording, open REOF object-stream format, `SinkCaps`/`EaxPreset` capability routing, BWF carrier embedding REOF as a `reof` chunk) — dependency-free core with a silent backend; cpal device output behind feature `device`, lossless FLAC delivery rail behind feature `flac` | in progress (mixer, SFX, WAV, spatial output, AI-voice rail, immersive seam & interchange carrier landed, M8) |
| `re-physics` | Rigid-body physics (M8): spheres, cuboids & planes, two-pass sequential-impulse solver (warm-started contacts, friction cones, Baumgarte position pass), sleeping — bit-exact replay on identical builds (glam-only dependency) | in progress (core landed; ECS docking & broadphase scaling next, M8) |
| `re-vfx` | Effect chains & particle sim (M8): deterministic CPU core — SoA pools per play, emitters with rate/burst & spread cone, gravity/drag/swirl modules, life gradients, splitmix64 spawn noise, hard particle budget; splat raster core mirrors pixel-exact on the GPU (`re_wgpu::fx`); effect graphs as Serde documents with a chain compiler, curve gradients | CPU core, GPU docking, graph/curve documents & editor panel landed (M8) |
| `re-agent` | Capability registry + AI provider bindings with a std-only HTTP transport (Ollama, llama.cpp, OpenAI-compatible) + agent-facing world tools + `agent.run` in-process assistant loop + per-run usage ledger (cost/latency caps, honest refusal) | in progress |
| `re-editor` | Editor: scene view, undo/redo, outliner & live inspector, docking UI, import pipelines, project loader, capability console + RPC bridge, VFX graph panel (`vfx` preset), animation timeline & curve panel (`anim` preset), scene viewport rendering the loaded project (meshes, tilemaps) with glTF skin playback driven by the timeline (`--scene`); editor-breadth panels ship as tier-1 plug-ins (level with `PickBox` selection and click-through move/rotate/scale gizmos, sequencer with a sequence library of named workspace files (`seq.lib.*`) and a runtime player on its own clock (`cutscene.*` — play/stop/skip/status, camera blends, input takeover and UI hiding are the player's duty; on each tick, crossed audio, effect and signal keys fire exactly once as clock-coupled cues (signal messages land in one box that `signal.poll` reports and clears for gameplay); a project sheet's `intro` field names a boot sequence that plays at scene load, skippable with Esc through the same door; the assistant door `seq.ai.direct` turns one sentence into a storyboard plus recipe, validated and applied undo-safe on the same path as `seq.from_text`), audio over `re-audio`, behavior graphs, nav grid with A*, 3D obstacle volumes and jump links, terrain heightfield with a deterministic noise kernel, landscape paint layers and seeded scatter rules meshed into the viewport, rolling profiler panel with frame-time and GPU pass telemetry, material node graph with a CPU interpreter, deterministic WGSL codegen, viewport pipeline variants and texture-input nodes), and two central settings windows — one for the engine (engine file persistence plus the one provider setting), one for the project (fields travelling in the `.wbproj`) — all as capabilities | done (M4); VFX & animation editing, the scene viewport and the level/sequencer/audio/behavior/nav/terrain/profiler/material plug-in panels landed (M8/M11) |
| `re-net` | Netcode mirror of `services/netd` (M9): varint, `WBN1`/`WBD1` wire codec, UDP frame layer, interest law, client view and hub host — std-only, byte-identical via cross-language goldens; ships the headless `re-dedicated` server | landed (M9) |
| `re-pack` | Package filesystem (M10): mountable compressed game-data archives (`RPAK1`, MPQE/.pak style) — seek table with per-file SHA-256, per-block zstd, range reads that decompress only touched blocks, patches as overlay archives; certification helpers: sealed packages (buildkit-conform sidecars), `release.toml` staging with Semver gates, `doctor` audit; ships the `re-pack` tool | landed (M10) |

Planned: DLSS upscalers in `re-native` (M7). Landed under
`services/` (M9): `netd`, the Go netcode service — server-side
interest law, snapshot/delta wire contract, JSONL control plane and
a UDP frame plane (hello/snapshot/delta), stdlib-only
(ADR-0006, docs/netcode.md). `crates/re-net` mirrors that contract on
the Rust side and end-to-end gates prove both halves speak it over a
real UDP line. `services/buildkit` adds the build-farm and launcher
file tools (M9): deterministic manifest/plan/verify/diff JSONL — same
tree, same bytes, offline (docs/buildfarm.md). The runtime also runs
in the browser: the `web` feature builds `web-demo` to
wasm32-unknown-unknown with WEBGPU and an honest WebGL2 fallback, and
the CI job `web-pixel-proof` proves a headless browser really paints
the scene (docs/web.md). `crates/re-pack` is
the package filesystem (M10): mountable compressed game-data archives
(`RPAK1`) with a seek table, per-block zstd and patch overlays —
random reads without unpacking (docs/packagefs.md).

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

- **M0** — repo, workspace, core data model and glTF pipeline ✅
- **M1** — `re-render` + `re-wgpu`: render scenes with glTF textures (offscreen) ✅
- **M2** — `re-platform`: windows, input, delta time, surface rendering ✅
- **M3** — ECS + world streaming ✅ (`re-ecs` + `re-world`: grid, clipmap, tiers, async IO pipeline, GPU handoff, HLOD, IO telemetry, first-person handoff, agent world tools)
- **Wiki** — documentation in three layers 🟡: rustdoc on GitHub Pages ✅, user handbook EN/DE as mdBook ✅, API browser inside the editor (open)
- **M4** — editor ✅: scene view, outliner & live inspector, docking UI, import pipelines (glTF/OBJ/FBX/USD), undo/redo, project loader, capability console + RPC bridge, optional `ue5` preset
- **M5** — render pipeline V2 ✅: deferred HDR ✅, shadows 2.0 cascaded ✅, clustered point-light shadows ✅, upscaling adapters FSR1 ✅, temporal upscaler (in-house, FSR2-style) ✅, GPU-driven draws ✅ ([docs/rendering.md](docs/rendering.md))
- **M6** — dynamic GI and reflections ✅: Lumen-style software ray-tracing path (analytic SDF, baked mesh distance fields, radiance cascades, world clipmap + surface cache), hardware RT as an optional quality switch
- **M7** — path tracing and ray reconstruction ✅: progressive path tracer, à-Trous ray reconstruction, and offline & bake modes (CPU reference cores + tap-for-tap WGSL mirrors over the shared SDF core, deterministic CLI `re-offline`)
- **M8** — media stack ✅: audio (spatial output, AI-voice rail, immersive seam & BWF/FLAC interchange), VFX (GPU particles, effect graph documents + panel), physics, animation (CPU pose kernel, GPU skinning incl. skinned shadows, timeline & curve panel, scene-viewport skin playback)
- **M9** — online: the Go side ✅: netcode service `netd` + Rust mirror `re-net` over a live UDP line, headless dedicated server, build farm & launcher tools, WebGPU web build with a browser pixel proof in CI ([docs/netcode.md](docs/netcode.md), [docs/buildfarm.md](docs/buildfarm.md), [docs/web.md](docs/web.md))
- **M10** — consoles & shipping 🟡: package filesystem `RPAK1` ✅, sealed releases + certification helpers ✅ (sidecars `buildkit verify` accepts, [docs/packagefs.md](docs/packagefs.md)); the NDA-bound console SDK backends stay in private repos by design (Consoles)
- **M11** — AI-native editor 🟡: one assistant panel (passive/live/chat) ✅, every editor capability a registry tool for humans and agents alike ✅ — machine-checked by the audit door (208 tools, 17 panels as of December 2026); the Lua scripting layer (ADR-0008) ships as `re-script` ✅ — vendored Lua 5.4 behind the seam with `script.run`, `script.run_file` and the `script` panel; native dynamic plugin loading (ADR-0007 stage 2) ships behind opt-in feature `dynamic` ✅ — loader with version handshake, tier guard and the doors `plugin.load`/`plugin.list` (`--plugin` on the audit channel, example cdylib `re-plugin-hello`); AI voices ship as `re-voice-editor` ✅ — `voice.say` streams through the M8 `VoiceStream` rail, `voice.dialogue` lets the model write the line behind a JSON contract (budget, control-char filter), `voice.lipsync`/`voice.bake` put the mouth curve straight into animation clips ([docs/ki-integration.md](docs/ki-integration.md), ADR-0002); the sound box brings real listening behind opt-in feature `sound` ✅ — doors `audio.geraet.an`/`audio.geraet.aus` put the shared mixer on the device (cpal), the device living on its own audio thread so every door stays `Send`; open: Wasm third-party tier, voice operation (microphone — recording-to-recording conversion docks on the same kernel seam)
- **M12** — procedural worlds 🟡: the seed-derivation kernel has landed
      (`re_editor::pcg`) — worlds are content addresses (FNV-1a over the
      canonical, key-sorted parameter document), each layer draws its own
      random stream from its own text so editing one layer re-rolls only
      that layer, variations are numbered suffixes („ten more like this“),
      the stream is SplitMix64 (same seed, same sequence on every
      machine); on top sits the deterministic generator core — `pcg.feld`
      samples the shared terrain noise field at world coordinates on a
      layer's derived seed, `pcg.chip` runs density rules as budgeted
      rejection sampling with a quarter-millimetre quantised point list
      and a content stamp (same description, same stamp on every
      machine — a golden stamp test pins it across platforms), so
      multiplayer can ship the description instead of geometry; five
      registry doors (`pcg.describe`, `pcg.strom`, `pcg.variation`,
      `pcg.feld`, `pcg.chip`) guard form and caps before any work;
      still open: chunk generation wired into the streamer's
      `CellSource`, control bitmaps as
      inpainting masks, PCG graphs as ECS schedules, generate → author
      deltas
- **M14** — water ⬜ (not started): rivers as flowing splines (curve, not cell path), FFT ocean with storms and breaking crests (whitecaps + shore break), two-tier physics coupling (a ship's wake breaks at the bank, a wader only ripples) ([docs/rendering.md](docs/rendering.md) §7) — lands before M13 so the engine can be explored early
- **M15** — cutscenes & intros ✅: sequence library on disk (`sequenzen/*.seq.json`, `seq.lib.*`) ✅, management panel ✅, runtime player on the sequence's own clock (`cutscene.*` — camera blends, input takeover, UI hiding; crossed audio/effect keys fire exactly once as cues) ✅, project intro that plays at boot and skips with Esc through the same door ✅, text → cutscene (`seq.ai.direct`: one sentence → storyboard + recipe, validated and applied undo-safe; the panel's Regie row clicks the same door) ✅, action & signal track (`signal` keys, `sende <name>` in the recipe grammar, optional `daten` payload; edges only fire while playing, scrub and skip stay level) ✅, frame bake (`re_editor::bake::frames` as the one kernel behind the `seq.bake` door and `re-offline frames --dok` — CPU reference core, byte-identical reruns, location-neutral manifest) ✅ ([docs/cinema.md](docs/cinema.md))
- **M13** — device profiles & auto-downgrade ⬜ (not started, last): profiles as data (Pi 3/4/5 → desktop), profile checker, reversible downgrade tool chain (mip caps, LODs, sprite-bake, forward fallback) ([docs/roadmap.md](docs/roadmap.md)) — the last milestone, measured against the complete feature set
- **Signature feature** — strategy↔first-person: camera flight into the unit with no loading screen; the control handoff itself already works mid-flight (M3e), the full flight choreography comes with [docs/cinema.md](docs/cinema.md)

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
