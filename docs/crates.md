# Crates — the workspace map

[English](crates.md) | [Deutsch](crates.de.md)

The Rust workspace under `crates/` holds one engine. The table groups
the crates by layer; the arrows follow the dependency direction —
`re-core` at the bottom, the editor at the top. State reads honestly:
*done* means the crate delivers its contract and is test-covered, not
that it never receives another feature.

## Data & assets

| Crate | What it carries | State |
|---|---|---|
| `re-core` | The data model: scene, mesh, material, animation & skeleton, terrain, project; plus the pose kernel | done |
| `re-io` | Import/export: glTF 2.0, OBJ, FBX, USD; textures PNG/JPEG/TGA/BMP/QOI/DDS/KTX2/EXR — decoders hardened against lying headers (sizes are checked against the file before anything allocates) | done |

## Runtime world

| Crate | What it carries | State |
|---|---|---|
| `re-ecs` | Entity-component-system: world, sparse-set storage, schedule | done |
| `re-world` | World partition: grid cells, clipmap streaming, quality tiers, HLOD, ego handoff | done |
| `re-physics` | Rigid-body physics: two-pass solver, sleeping — bit-exact replay; joints and movers ride with M22 | active |
| `re-fields` | Deterministic simulation fields (M17): Euler wind grid with vorticity confinement — one shared field for vegetation, VFX, water eddies and audio | active |
| `re-tasks` | Deterministic task model (M20): work splits across cores, results merge in fixed join order — no float regrouping, machine-independent by twin runs and byte compare; the bake farm, field solvers and KTX2 streaming decompression run on it | active |
| `re-audio` | Dependency-free runtime mixer: buses, sidechain, reverb, 3D pan, WAV/FLAC, spatial layouts (stereo → 5.1/FOA), AI-voice streaming rail; cpal device output behind feature `device` | active |
| `re-vfx` | Deterministic particle simulation & effect-graph documents — CPU core + pixel-exact GPU mirror | done (core) |
| `re-script` | Lua scripting layer (ADR-0008): vendored Lua 5.4 behind one seam door | done |

## Rendering

| Crate | What it carries | State |
|---|---|---|
| `re-render` | Backend-neutral render layer: deferred pipeline CPU reference, render graph, UI toolkit, GI cores, the deterministic ocean core (spectral tiles, foam sampler, shallow-water solver), the fog and light-shaft cores (froxel grid, screen-space god rays), the screen-space glare cores (reflections, one-bounce SSGI, soft AO), offline stills | active |
| `re-wgpu` | wgpu backend (Vulkan/Metal/WebGPU), pixel-verified against the CPU reference; the on-device sea mirror (`MeerGpu`); ships `re-demo`, `stream-demo`, `web-demo` | active |
| `re-native` | Native Vulkan path (ash): hardware ray tracing as an optional quality switch; planned: DLSS upscaler | active |

## Platform & interface

| Crate | What it carries | State |
|---|---|---|
| `re-platform` | Windows, input (keyboard/mouse/gamepad/touch → action seam), event loop, time (winit + Linux evdev; headless for tests) | done |
| `re-agent` | Capability registry + AI provider bindings over std-only HTTP (Ollama, llama.cpp, OpenAI-compatible) + assistant loop + budget | active |
| `re-plugin` | Plugin seam (ADR-0007): tier-1 static plugins; dynamic `.so`/`.dll` loading behind feature `dynamic` (example: `re-plugin-hello`); third-party Wasm sandbox behind feature `wasm` | done (all three tiers) |
| `re-editor` | The editor: all panels (level, sequencer, audio, behavior, nav, terrain, profiler, material, voice, the RTS showcase …), the water doors (`wasser.*`, `meer.*`, `schwimmen.*`), the world clock doors (`weltuhr.*`), the fog-tier doors (`nebel.*`), the screen-space glare doors (`glanz.*`), the clustered-light doors (`cluster.*`), the virtual-shadow-map doors (`vsm.*`), the probe-volume doors (`sonde.*`), the film-kit doors (`film.*`), the decal doors (`belag.*`), the cutscene & signal doors, the crash-trail doors (`absturz.*`), the RTS vertical-slice doors (`rts.*`), the API-catalog doors (`api.*`) with their browser panel, deterministic frame bake — audited 362 tools / 19 panels (`re-editor --registry-audit`); the adversarial door fuzz battery (`tueren_fuzz`) keeps every door answering or refusing, never panicking | done (M4); breadth grows |

## Online & shipping

| Crate | What it carries | State |
|---|---|---|
| `re-net` | Netcode mirror of `services/netd`: byte-identical via cross-language golden tests; ships the headless dedicated server (`re-dedicated`) | done (M9) |
| `re-pack` | Package filesystem `RPAK1` (seek table, per-block zstd, patch overlays) + sealed releases & certification helpers; the reader mirrors the writer's rules (name locks, size gates) | done (M10) |

## Binaries at a glance

| Binary | Crate | Purpose |
|---|---|---|
| `re-demo`, `stream-demo`, `web-demo` | `re-wgpu` | offscreen scene, streaming fly-over, browser build |
| `re-editor` | `re-editor` | the editor; `--registry-audit` audits the whole door shelf |
| `re-offline` | `re-editor` | CPU reference: `still`, `bake`, `frames` (byte-deterministic) |
| `re-dedicated` | `re-net` | headless dedicated server (operator interface) |
| `re-pack` | `re-pack` | archive tool: `create`, `list`, `extract`, `verify`, `patch` |

## The Go side

Under `services/` (M9): `netd`, the netcode service — `re-net`
mirrors its contract over a real UDP line — and `buildkit`, build-farm
& launcher tools with byte-identical manifests. The `web` feature
builds the browser demo (WebGPU, honest WebGL2 fallback) whose
painting is pixel-proven in CI
([netcode](netcode.md) · [buildfarm](buildfarm.md) · [web](web.md)).

Background on how the layers fit together:
[architecture](architecture.md).
