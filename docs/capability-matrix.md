# Capability matrix — what a modern game carries, and what RE already has

*Survey of 2026-12-10, requested by the author: walk through the feature
set a shipped game is expected to have today and mark honestly what
exists, what is partial, what is missing and what was parked on
purpose. Inventory from the roadmap card and the crate sources — every
✅ names where it lives. Status marks only; retrofits enter the roadmap
only through the author's decisions (see the closing section).*

Legend: ✅ present (proven) · 🟡 partial · ⬜ missing · 🔜 already
scheduled on the roadmap · 🅿️ parked / rejected deliberately.

## A. Image and rendering

| Capability | Status | Where / note |
|---|---|---|
| Deferred pipeline (G-buffer) | ✅ | `re-render` V2 chain, pixel-diff vs CPU reference |
| Clustered lights + GPU light culling | ✅ | `re-render::cluster`, `gdr` |
| Cascaded shadows; clustered point-light shadows | ✅ | Shadow 2.0, mirrored passes |
| HDR + tone mapping | ✅ | `re-render::hdr` |
| Upscaling: spatial (FSR1) + temporal (FSR2-style) | ✅ | `re-render::fsr`, `tupscale` |
| GPU-driven draws, frustum + Hi-Z occlusion culling | ✅ | `re-render::gdr`, `cull` |
| Software ray tracing (Lumen-style SDF), hardware RT optional | ✅ | `re-render::sdf`, `pt`; `re-native` (ash) |
| Volumetric fog + light shafts (froxels) | ✅ | `re-render::froxel` |
| Traversable volumetric clouds | ✅ | `re-render::clouds` |
| GI tiers: SDFGI, radiance cascades, baked irradiance | ✅ | `gi`, `rr`, `bake` |
| Path tracer + ray reconstruction | ✅ | M7 |
| Screen-space reflections, SSAO tier, virtual shadow maps | 🔜 | M19 posts |
| **Bloom** | ⬜ | no pass anywhere — the single most visible gap |
| **Depth of field** | ⬜ | absent |
| **Motion blur** | ⬜ | absent |
| **Vignette / grain / chromatic aberration** | ⬜ | the "film look" kit, absent |
| Cheap web-tier AA (FXAA-class) | ⬜ | temporal upscale covers desktop tier only |
| Decals (screen/world space) | ⬜ | blood, scorch, graffiti class of features |
| Texture streaming / virtual texturing | ⬜ | cell streaming exists; texture virtualisation not |
| Meshlet / visibility-buffer path | 🔜 | M20 (desktop tier) |

## B. World and environment

| Capability | Status | Where / note |
|---|---|---|
| Clipmap streaming, quality tiers T0..T4, async VRAM handoff | ✅ | `re-world`, `handoff` |
| Terrain relief + clipmap | ✅ | `terrain` |
| Contours: curves, ribbons, carving, PCG drains | ✅ | M14 boxes 1–3 |
| FFT ocean, surf, water physics, weather | 🔜 | M14 boxes 4–5 |
| Deterministic PCG worlds, author deltas | ✅ | M12 |
| Day/night cycle + seasons (world clock) | 🔜 | M19 |
| Vegetation wind (field) | 🔜 | M18 |
| Starter content (props, grass, trees, materials) | 🔜 | M17 |
| Seamless surface↔orbit flight | 🅿️ | giants list (anchoring rework) |

## C. Motion and physics

| Capability | Status | Where / note |
|---|---|---|
| Deterministic rigid bodies (spheres, cuboids, planes) | ✅ | `re-physics` box A, twin-run proof |
| Buoyancy, flow forces, swimmers/boats | 🔜 | M14 post 4 |
| **Joint articulation (ragdolls, doors, hinges)** | ⬜ | bodies exist, joints do not |
| **Character controller (capsule, slopes, steps)** | ⬜ | the standard third/first-person mover |
| **Vehicles (wheels, raycast car)** | ⬜ | absent |
| Cloth / soft bodies | ⬜ | absent |
| Destruction / fracture | 🅿️ | giants list |

## D. Characters and animation

| Capability | Status | Where / note |
|---|---|---|
| Clip→pose sampling, blending, joint-mask layers | ✅ | `re-core::anim`, CCD IK included |
| Skeletal skinning (deferred + viewport) | ✅ | M8 box B |
| Sequencer: camera/property/anim/VFX/audio/action tracks | ✅ | M15, text→cutscene, frame bake |
| Lip-sync curves written back to clips | ✅ | `voice` |
| **Root motion** | ⬜ | playback only; gameplay movement missing |
| Additive layers, procedural aim/foot placement | ⬜ | absent |
| Motion matching | 🅿️ | not scheduled |

## E. Audio

| Capability | Status | Where / note |
|---|---|---|
| Mixer core: buses, ducking, effects seam | ✅ | `re-audio` |
| SFX event system, spatial output (multi-layout) | ✅ | M8 |
| AI-voice streaming source; microphone capture | ✅ | `VoiceStream`, `mikro` |
| **Reverb / occlusion zones** | ⬜ | cave vs field sound is authoring luck today |
| Adaptive music (layers, re-sequencing) | ⬜ | absent |
| VoIP | ⬜ | not scheduled; pairs with the netcode follow-up |

## F. UI and text

| Capability | Status | Where / note |
|---|---|---|
| Font glyph raster + atlas | ✅ | `re-render::ui` (ab_glyph) |
| Editor panels, inspector, node graphs | ✅ | `re-editor` |
| **Game HUD / widget kit (buttons, lists, drag)** | ⬜ | editor UI is not a player UI |
| **Localisation tables, RTL/CJK shaping** | ⬜ | no translation facility at all |
| Rich text layout | 🟡 | runs exist for panels; no wrapping/bidi kit |

## G. The play loop

| Capability | Status | Where / note |
|---|---|---|
| Keyboard input, layout-independent | ✅ | `re-platform::input` |
| **Gamepad, touch, key remapping, haptics** | ⬜ | the largest single hole for a shipped game |
| **Save games: slots, autosave, versioning** | ⬜ | editor saves projects; a *player* cannot save |
| Pause / time scaling | 🟡 | fixed-step core exists; no player-facing pause seam |
| In-game options menu | ⬜ | settings live in the editor only |
| Split-screen | ⬜ | absent |
| Screenshot / photo mode | 🟡 | web-demo tool; no in-game facility |
| Achievements, statistics | ⬜ | cert-relevant (M10 neighbours it) |
| Loading screens | 🟡 | async streaming shrinks the need; none exists |

## H. Online

| Capability | Status | Where / note |
|---|---|---|
| Go netcode service + interest management | ✅ | M9, `services` |
| Dedicated-server wire codec mirror, UDP | ✅ | `re-net` |
| Build farm + launcher tooling; web build + CI pixel proof | ✅ | `buildkit`, web feature |
| Client prediction / rollback | ⬜ | absent |
| Matchmaking / lobbies; session encryption | ⬜ | absent |
| Replay/demo recording of gameplay | ⬜ | frame bake covers cinematics only |
| Cloud saves | 🅿️ | platform work, not scheduled |

## I. Scripting and modding

| Capability | Status | Where / note |
|---|---|---|
| Lua on the capability seam (parity: same doors as the mouse) | ✅ | `re-script`, M11 |
| Native + wasm plugins, hot reload, agent tooling | ✅ | `dynplugin`, `wasmplug`, `re-agent` |
| Mountable compressed archives | ✅ | M10 |
| Mod distribution format (metadata, dependencies) | 🟡 | archives mount; no manifest/dependency story |

## J. Tooling and operations

| Capability | Status | Where / note |
|---|---|---|
| Render graph, profiler panel, frame budget | ✅ | M4/M5 |
| GPU timestamps per pass | 🔜 | M20 |
| Crash reporting / minidumps | ⬜ | absent |
| Telemetry / analytics | ⬜ | absent — and privacy doctrine must be settled first |
| Cert helpers, packaging pipeline | ✅ | `re-pack` |
| Benchmark scene / automated perf runs | 🟡 | demo scenes exist; no perf-regression gate |

## K. Platforms

| Capability | Status | Where / note |
|---|---|---|
| Linux x86 first-class; WebGPU browser build | ✅ | CI proven |
| Windows desktop | 🟡 | winit path exists; not CI-gated yet |
| Consoles (NDA SDKs) | 🟡 | private repos, docked traits |
| Mobile (Android/iOS): touch input, battery tier | ⬜ | blocked upstream by touch input |
| VR / XR (OpenXR) | ⬜ | no milestone; needs a decision |

## Retrofit candidates — grouped for the author's decision

1. **Play-loop kit** (gamepad/touch/remap/haptics, save slots, pause
   seam, options menu, screenshot) — one coherent milestone makes the
   engine demonstrably *playable*; strongest candidate.
2. **Post chain** (bloom first, then DOF + motion blur + film kit,
   FXAA-class web floor) — pairs naturally with M19's light work.
3. **Language and HUD** (localisation tables, widget kit) — fits the
   M17 era, since starter content wants to ship talkable.
4. **Physics tier II** (joints → character controller → vehicles;
   cloth later) — after M14 water physics proves the solver seam.
5. **Netcode follow-up** (prediction/rollback, lobbies, VoIP, replays)
   — its own milestone when the content era has multiplayer demand.
6. **VR/XR** — milestone with a date, or onto the giants list; needs
   an explicit verdict.

*No numbering set yet — retrofits land on the card through the author's
course decisions, per update discipline.*
