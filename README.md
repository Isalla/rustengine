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

**Status:** early development, but already broad: M1–M10 are done — core data model, import/export, first backend, window layer, ECS and world streaming ✅, editor ✅ (M4), render pipeline V2 ✅ (M5), dynamic GI and reflections ✅ (M6), path tracing ✅ (M7), media stack ✅ (M8), online side (Go netcode, dedicated server, build farm, WebGPU web build) ✅ (M9) and shipping tooling ✅ (M10). Under construction:

- **M11** — AI-native editor ✅: 252 registry tools and 17 panels behind one capability registry, machine-audited via `re-editor --registry-audit`; plugin architecture landed through all three tiers (static, native dynamic, Wasm sandbox)
- **M12** — procedural worlds (`pcg.*`) ✅: description-first generation, biome maps, inpainting, runtime chunk streaming, PCG graph schedules and the generate→author hand-edit/bake flow — every box landed
- **M15** — cutscenes and intros ✅

Details in the milestone list below and in [docs/roadmap.md](docs/roadmap.md); M14 (water) is underway — its river core (`wasser.*`): centrelines, band geometry, live-terrain carving and the generative handshake with the PCG scatter — has landed, and so has its sea core (`meer.*`): deterministic FFT tiles, surface normals, storm parameters, the scrollable spectral patch with its on-device mirror and the Jacobian whitecap sheet with its foam net, joined by the shallow-water solver with its coast mask and breaking ledger (`meer.flachwasser`, `meer.kueste`, `meer.brandung`), and the physics-coupling box (`schwimmen.*`) that binds bodies to both seas — the read tier floats them on the scrolling FFT tile (buoyancy from submersion, wind drift, never written back to the spectral field), the coupling tier sets them into the shallow-water sheet as displacement-capable bodies with capped source energy: a ship's bow wave provably reaches the shore while a wading body only makes ripples), and the weather bridge (`meer.wetter*`): a seeded synthetic pressure map drives the storm solver in closed form through three doors — the M12 map itself stays open); M13 (device profiles) was withdrawn together with the Pi target (2026-12-09) — and one honour box behind the ladder: a demo tour of the whole engine. The NDA-bound console SDK backends stay in private repos (Consoles).

**Privacy:** no telemetry, no phone-home, no update checks. Engine
binaries only ever contact endpoints a human explicitly supplied, and
the word "telemetry" inside this repo means local performance counters
([ADR-0004](docs/adr/0004-no-telemetry-no-phone-home.md)).

## Crates

| Crate | Purpose | Status |
|---|---|---|
| `re-core` | Data model: scene, mesh, material, animation & skeleton, terrain, project; plus the pose kernel | done |
| `re-io` | Import/export: glTF 2.0, OBJ, FBX, USD; textures PNG/JPEG/TGA/BMP/QOI/DDS/KTX2/EXR | done |
| `re-ecs` | Entity-component-system: world, sparse-set storage, schedule | done |
| `re-world` | World partition: grid cells, clipmap streaming, quality tiers, HLOD, ego handoff | done |
| `re-render` | Backend-neutral render layer: deferred pipeline CPU reference, render graph, UI toolkit, GI cores | in progress |
| `re-wgpu` | wgpu backend (Vulkan/Metal/WebGPU), pixel-verified against the CPU reference; ships `re-demo`, `stream-demo`, `web-demo` | in progress |
| `re-native` | Native Vulkan path (ash): hardware ray tracing as an optional quality switch; planned: DLSS upscaler | in progress |
| `re-platform` | Windows, input, event loop, time (winit; headless for tests) | done |
| `re-audio` | Dependency-free runtime mixer: buses, sidechain, reverb, 3D pan, WAV/FLAC, spatial layouts (stereo → 5.1/FOA), AI-voice streaming rail; cpal device output behind feature `device` | in progress |
| `re-physics` | Rigid-body physics: two-pass solver, sleeping — bit-exact replay | in progress |
| `re-vfx` | Deterministic particle simulation & effect-graph documents — CPU core + pixel-exact GPU mirror | in progress |
| `re-script` | Lua scripting layer (ADR-0008): vendored Lua 5.4 behind one seam door | done (M11) |
| `re-plugin` | Plugin seam (ADR-0007): tier-1 static plugins; dynamic `.so`/`.dll` loading behind feature `dynamic` (example: `re-plugin-hello`); third-party Wasm sandbox behind feature `wasm` | done (all three tiers) |
| `re-agent` | Capability registry + AI provider bindings over std-only HTTP (Ollama, llama.cpp, OpenAI-compatible) + assistant loop + budget | in progress |
| `re-editor` | Editor: all panels (level, sequencer, audio, behavior, nav, terrain, profiler, material, voice …) plus the voice and microphone doors as registry capabilities — audited 252 tools / 17 panels | done (M4); breadth grows (M8/M11) |
| `re-net` | Netcode mirror of `services/netd`: byte-identical via cross-language golden tests; ships the headless dedicated server | done (M9) |
| `re-pack` | Package filesystem `RPAK1` (seek table, per-block zstd, patch overlays) + sealed releases & certification helpers | done (M10) |

On the Go side under `services/` (M9): `netd`, the netcode
service — `re-net` mirrors its contract over a real UDP line — and
`buildkit`, build-farm & launcher tools with byte-identical
manifests. The `web` feature builds the browser demo (WEBGPU,
honest WebGL2 fallback) whose painting is pixel-proven in CI
([docs/netcode.md](docs/netcode.md), [docs/buildfarm.md](docs/buildfarm.md), [docs/web.md](docs/web.md)).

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

- **M0** — repo, workspace, core data model, glTF pipeline ✅
- **M1** — offscreen glTF scene rendering (`re-render` + `re-wgpu`) ✅
- **M2** — platform layer: window, input, delta time (`re-platform`) ✅
- **M3** — ECS & world streaming ✅ — grid, clipmap, tiers, async IO, GPU handoff, HLOD, ego handoff mid-flight
- **Wiki** — docs in three layers 🟡 — rustdoc ✅, user handbook EN/DE ✅, API browser in the editor (open)
- **M4** — editor ✅ — dockable panels, live inspector, import pipelines, undo/redo, capability console + RPC bridge
- **M5** — render pipeline V2 ✅ — deferred HDR, cascaded shadows, temporal upscaling, GPU-driven draws ([docs/rendering.md](docs/rendering.md))
- **M6** — dynamic GI & reflections ✅ — Lumen-style software ray tracing, hardware RT as an optional quality switch
- **M7** — path tracing & ray reconstruction ✅ — progressive tracer, denoiser, offline and bake modes (`re-offline`)
- **M8** — media stack ✅ — audio (spatial output, AI-voice rail), VFX, physics, animation
- **M9** — online side ✅ — Go netcode `netd` + Rust mirror `re-net` over a live UDP line, dedicated server, build farm, WebGPU web build with CI pixel proof ([docs/netcode.md](docs/netcode.md), [docs/web.md](docs/web.md))
- **M10** — consoles & shipping 🟡 — package filesystem `RPAK1` ✅, sealed releases + certification ✅; NDA-bound console SDK backends stay in private repos ([docs/packagefs.md](docs/packagefs.md))
- **M11** — AI-native editor ✅ — assistant panel (passive/live/chat) ✅, every capability one registry tool for mouse and agent alike ✅ — audited: 252 tools, 17 panels (`re-editor --registry-audit`); Lua scripting ✅, dynamic plugins ✅, AI voices ✅, sound on the device ✅, microphone capture & hearing ✅ (record → WAV → transcript through `mikro.*` and `voice.convert`), Wasm sandbox ✅ (opt-in feature `wasm`: wasmtime cage with fuel and memory ceilings, guests compute but never speak — `--wasm-plugin` proves it on the audit channel) ([docs/ki-integration.md](docs/ki-integration.md))
- **M12** — procedural worlds ✅ — seed-derivation & generator core `pcg.*` landed: the description travels, not the geometry; control bitmaps (biome maps) with density recipes and a machine-proven inpainting guarantee (`pcg.karte`/`pcg.wert`/`pcg.inpaint`); runtime chunk generation — generated cells stream through the same `CellSource` seam, budget, priority and LRU rules as file-backed ones (`pcg.zelle`/`pcg.stream`, repeat-leg proof `wiederholung_gleich`); PCG graphs as ECS schedules — node chains (root key `graphen`) compile into a real `re_ecs::Schedule`, one system per node: scatter ≡ `pcg.chip` (word-identical), biome filter and naming, WFC-style tile collapse with honest contradiction report (`pcg.graph`/`pcg.erzeuge`, same repeat-leg proof); and generate→author — hand edits as deltas (root key `uebermalt`, world coordinates) merge behind `pcg.chip` so streamer cells and scatter graphs inherit them while every seed rests (`pcg.ueber`), `pcg.backe` freezes chapters into static cells, proven per cell: baked == streamed (`stromgleich`)
- **M15** — cutscenes & intros ✅ — sequence library, runtime player, boot intro, text → cutscene, signal track, deterministic frame bake ([docs/cinema.md](docs/cinema.md))
- **M14** — water 🟡 in progress — spline rivers, FFT ocean, two-tier physics coupling ([docs/rendering.md](docs/rendering.md) §7); first box landed: authored river centrelines as control data (`wasser.*`) — Catmull-Rom with staked corners, arc-length resampling, exact-distance carve profile, conservative streaming cell index, deterministic under M12's rules; second box landed: band geometry (`wasser.band`) — two rails at half bank width with flow-direction UVs — and carving into the live terrain (`wasser.carve`) — the etch profile applied through the undo history, the very route the terrain brush takes, dig-deeper parity with `wasser.tief` measured; third box landed: the generative handshake — every water body in a document drains scatter chips out of its channel inside the one scatter kernel (`pcg.chip`), so streamed cells, baked chapters and graph scatter agree with the carve measure and the stromgleich proof (baked == streamed) keeps holding with rivers in the document; fourth box landed: the sea becomes addressable — five registry doors (`meer.*`) over the deterministic core: spectral height tiles with stamp and `Hs`, wrapped surface normals, the storm parameter set (target `Hs` → Phillips strength in closed form, measured back after the second bake) and the scrolling patch sampler in world coordinates, whose lattice points return the baked value bit-exactly (baked == sampled, no tolerance); the f32 sampler lives in `re_render::ocean` alone and is mirrored on the device by `re_wgpu::MeerGpu` — the parity gate `re-wgpu/tests/meer.rs` proves it tap for tap (headless llvmpipe, browser-capable); the closing box landed: `--meer [strength] [--meer-height m]` binds the sheet into the streamed and windowed picture — opt-in, so the untouched default stays proven (without the flag the headless proof picture is bit-identical) — and the sixth door `meer.flaeche` bakes the visible surface as a mesh whose lattice points equal the patch values bit-for-bit; the whitecap box landed next: the trace of the displacement Jacobian folds crests into a foam sheet riding the same scrolling tile (`meer.brecher` reports field and fold bounds, `meer.schaum` samples it with its on-grid proof, `meer.schaumnetz` bakes the marching-squares net) — the f32 foam sampler runs through the very same device kernel as the height (parity tap for tap) and `--meer-schaum [threshold]` binds the net into the picture as its own white mesh, opt-in like its siblings: every untouched proof picture stays bit-identical; the shore-break box landed next — as a data box, honestly without a picture: a linear long-wave solver on a staggered grid (`meer.flachwasser`, leapfrog steps, CFL-chosen timestep with refusal above the limit), the resting coast mask of its ramp beach (`meer.kueste`) and the breaking ledger (`meer.brandung`: cells ever breaking under depth < 0.78·crest, the first breaker's time, depth and crest provably satisfying the condition); deterministic f64 with pinned gold stamps from the first real run, the terrain-linked coastline and the picture ride with M26; the coupling box landed next — physics bodies meet both seas through four doors (`schwimmen.*`) outside `World::step`, re-physics itself untouched: the read tier floats a body on the scrolling FFT tile — linear draft-law buoyancy settling exactly at the waterline for half-water density, wind drift at its documented factor, the spectral field never written back (`schwimmen.auftrieb`); the coupling tier sets bodies into the 5b shallow-water sheet where their displacement feeds back as a capped eta source (0.5 m³/step, facet take-along capped at 0.25 m/s, overages report `cap_aktiv`) — a ship's bow wave reaches the shore with tenfold the ramp's own settling amplitude (0.32 m vs 0.031 m for a wading body, measured by `ufer_max`, since arrival time alone would credit even the calm sheet), a splash splits its fall energy into an energy-conserving eta crater up to the 2 kJ cap with the remainder counted as spray particles (`schwimmen.aufschlag`), and `schwimmen.naesse` reads wetness and foam for M8; no solver means honest refusal — the sea stays rigid rather than faking a plash; honest limits: the read tier rides the FFT tile (the analytic Gerstner downgrade is not yet drafted), the shore proof is amplitude at the shore rows — breaking a ship wave in the breaker ledger rides with M26's coastline, and the wading doctrine compares amounts, not binary detection, because the flat ramp sends every run a shared initial settling; the weather bridge landed next — a seeded synthetic pressure map (two-octave value noise, drifting in −x) whose geostrophic short-form wind drives the storm solver in closed form through three doors: `meer.wetterkarte` reports pressure, wind, target `Hs` and the storm set at one world spot (with field `Hs` bounds and a card stamp over the sampled grid), `meer.wetter_koppel` bakes the parameter history over a day with a strictly monotone strength law (calibrated at the reference wind, one re-bake at the last spot) and `meer.wetter_sturm` authors a Gaussian low whose amplitude solves the gradient chain against the ambient wind in closed form (quadratic root, no iteration) — refusing honestly where the ambient wind already overshoots the target; honestly a bridge, not the box: no M12 weather map exists yet, and the atlas as world description plus the map→ship drift chain ride as registered follow-up boxes
- **M13** — device profiles & auto-downgrade 🚫 withdrawn — Pi target retired 2026-12-09; the engine ships for the desktop tier ([ADR-0005](docs/adr/0005-primary-target-desktop.md))
- **Signature feature** — strategy ↔ first-person: camera flight into the unit with no loading screen; the handoff itself already works mid-flight ([docs/cinema.md](docs/cinema.md))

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
