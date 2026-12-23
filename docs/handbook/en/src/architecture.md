# Architecture Tour

## Crates and their jobs

| Crate | Job |
|---|---|
| `re-core` | Data model: scene graph, meshes, materials, animations, terrain, tilesets |
| `re-io` | Scene file I/O: glTF 2.0/GLB, OBJ+MTL, binary FBX (≥ 7.4) and the USD ASCII subset; texture loading with mip chains, incl. native DDS (BC1–BC5, BC7), KTX2 containers (uncompressed + BC, ETC2/EAC, ASTC, Basis UASTC and ETC1S) and OpenEXR |
| `re-ecs` | Entity-component-system: world, sparse-set storage, schedule |
| `re-world` | World partition: grid, clipmap, tiers, streaming, HLOD, telemetry, ego handoff |
| `re-render` | Backend-neutral render layer: `GfxBackend` trait, camera, draw batches — plus the CPU reference pipeline, GI cores and the deterministic ocean core |
| `re-wgpu` | The wgpu backend (Vulkan/Metal/WebGPU), offscreen and windowed; ships `re-demo`, `stream-demo`, `web-demo` |
| `re-native` | Native Vulkan path (ash): hardware ray tracing as an optional quality switch |
| `re-platform` | Windows, input, event loop (`App` trait), time |
| `re-audio` | Dependency-free mixer: buses, effects, spatial layouts, voice rail; device output behind a feature |
| `re-physics` | Rigid bodies and cloth: two-pass solver, joints, stepper, Verlet nets — bit-exact replay |
| `re-vfx` | Deterministic particles and effect graphs — CPU core with a pixel-exact GPU mirror |
| `re-script` | Lua seam (ADR-0008): one door, vendored interpreter |
| `re-plugin` | Plugin seam (ADR-0007): static / dynamic / Wasm tiers, all opt-in |
| `re-agent` | Capability registry, AI providers, agent-facing world tools |
| `re-editor` | Editor frontend: all panels, the water/cinema/terrain/PCG doors, the assistant — audited 306 tools / 17 panels |
| `re-net` | Netcode mirror of the Go `netd`, byte-identical; headless dedicated server |
| `re-pack` | Package filesystem `RPAK1`, sealed releases, certification helpers |

The full map with honest per-crate state:
[`docs/crates.md`](https://github.com/Isalla/rustengine/blob/main/docs/crates.md).

Dependencies point one way: `re-world` knows nothing about rendering,
`re-render` knows nothing about windows, and `re-core` knows nothing
about any of it. The binaries in `re-wgpu` (`re-demo`, `stream-demo`)
are where the layers meet.

## The data flow of one frame

```text
re-platform (events, dt)
   └─ re-world   WorldPartition::update(camera, dt)
        ├─ clipmap follows the camera → cell demand
        ├─ streamer loads/evicts within budget (async IO threads)
        ├─ tiers re-grade instances (T0..T4)
        └─ HLOD takes over at the clipmap rim
   └─ re-world   CellHandoff: triple-buffered upload, byte quota/frame
        └─ re-render  DrawBatch list → GfxBackend::render
             └─ re-wgpu  WGSL pipelines, present
```

## Three doctrines

**Headless, deterministic core.** `re-world` contains no threads except
the swappable IO source, and no GPU types at all. Given the same `dt`
sequence and the same camera path, `WorldPartition::update` replays
identically — which is why the streaming core is testable headless
before any graphics exist.

**Interfaces, not spaghetti.** Every seam is a trait: `CellSource`
(where cells come from), `GpuUpload` (how they reach the GPU),
`GfxBackend` (what renders), `App` (who drives the loop). Backends and
console SDKs attach at these traits — the full seam inventory is the
[port contract](https://github.com/Isalla/rustengine/blob/main/docs/console-porting.md)
— nothing forks internally.

**One capability layer.** Editor tools and AI tools read the same
`CapabilityRegistry` — see [Capabilities & AI](./capabilities.md).

## Where to read the code

Start at `crates/re-world/src/partition.rs` — `WorldPartition` composes
every streaming subsystem and its module docs state the ordering
guarantees. Then follow `stream.rs` (budget) and `handoff.rs` (GPU
pipeline). The rustdoc for all of this is
[here](../../rustdoc/re_world/index.html).
