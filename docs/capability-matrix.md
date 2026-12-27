# Capability matrix — what a modern game carries, and what RE already has

*Survey of 2026-12-10, requested by the author; refreshed 2026-12-16
after M16 closed and the chapter-by-chapter gap audit against Game
Engine Architecture (4th ed.) was made. The water rows report M14 as
landed and the starter kit as shipped, and every gap the audit found
now names the milestone that carries it — the author's course of
2026-12-16, mirrored in the roadmap. Inventory from the roadmap cards
and the crate sources — every ✅ names where it lives.*

Legend: ✅ present (proven) · 🟡 partial · ⬜ missing · 🔜 already
scheduled on the roadmap · 🅿️ parked / rejected deliberately.

## A. Image and rendering

| Capability | Status | Where / note |
|---|---|---|
| Deferred pipeline (G-buffer) | ✅ | `re-render` V2 chain, pixel-diff vs CPU reference |
| Clustered lights + GPU light culling (hundreds shared by both tiers, cap 7/cluster) | ✅ | `re-render::cluster`, `clustered`, `gdr` |
| Cascaded shadows; clustered point-light shadows | ✅ | Shadow 2.0, mirrored passes |
| HDR + tone mapping | ✅ | `re-render::hdr` |
| Upscaling: spatial (FSR1) + temporal (FSR2-style) | ✅ | `re-render::fsr`, `tupscale` |
| GPU-driven draws, frustum + Hi-Z occlusion culling | ✅ | `re-render::gdr`, `cull` |
| Software ray tracing (Lumen-style SDF), hardware RT optional | ✅ | `re-render::sdf`, `pt`; `re-native` (ash) |
| Volumetric fog + light shafts (froxels), tier stair + god-ray web floor | ✅ | `re-render::froxel`, `godrays` |
| Traversable volumetric clouds | ✅ | `re-render::clouds` |
| GI tiers: SDFGI, radiance cascades, baked irradiance | ✅ | `gi`, `rr`, `bake` |
| Path tracer + ray reconstruction | ✅ | M7 |
| Screen-space reflections, SSGI, soft SSAO tier (with a browser stair) | ✅ | `re-render::glanz`; doors `glanz.*` |
| Virtual shadow maps | ✅ | `re-render::vsm`; GPU mirror `cs_vsm`; doors `vsm.*` |
| Probe volumes for baked indirect light | ✅ | `re-render::sonde` (offline sibling); doors `sonde.*` |
| **Bloom** | ✅ | `re-render::film`; GPU mirror `cs_bloomh`/`cs_bloomv`; doors `film.*` |
| **Depth of field** | ✅ | `re-render::film`; GPU mirror `cs_schaerfe`; doors `film.*` |
| **Motion blur** | ✅ | `re-render::film`; GPU mirror `cs_zug`; doors `film.*` |
| **Vignette / grain / chromatic aberration** | ✅ | `re-render::film`; GPU mirror `cs_korn`; doors `film.*` |
| Cheap web-tier AA (FXAA-class) | ✅ | `re-render::film`; GPU mirror `cs_fxaa`; doors `film.fxaa` |
| Decals (screen/world space) | ✅ | `re-render::belag`; GPU mirror `cs_deckung`/`cs_abzug`; doors `belag.*` |
| Texture streaming / virtual texturing | ✅ | `re-render::kachelstrom` plus page-delivered maps on the deferred path (desktop tier) |
| Meshlet path (cluster, GPU culling, indirect draw) | ✅ | `re-render::meshlet`, `d-msl` / `cs_msl` (desktop tier) |
| Visibility-buffer path | ✅ | `re-render::sichtpuffer`, `d-vis` / `cs_vis`; palette array + material plate (desktop tier) |

## B. World and environment

| Capability | Status | Where / note |
|---|---|---|
| Clipmap streaming, quality tiers T0..T4, async VRAM handoff | ✅ | `re-world`, `handoff` |
| Terrain relief + clipmap | ✅ | `terrain` |
| Contours: curves, ribbons, carving, PCG drains | ✅ | M14 boxes 1–3 |
| FFT ocean, breaking waves, water physics (buoyancy, swimmers, boats) | ✅ | M14 boxes 4–5, closed 2026-12-13 |
| Weather doors on the registry; map→ship drift chain | 🟡 | M14's own follow-ups ride on its card |
| Deterministic PCG worlds, author deltas | ✅ | M12 |
| Day/night cycle + seasons (world clock) | ✅ | M18 box 1, closed 2026-12-17 |
| Vegetation wind (field) | ✅ | `re-fields`; doors `feld.*` (M17 kernel) |
| Starter content (props, grass, trees, materials) | ✅ | M16, complete 2026-12-16 |
| Seamless surface↔orbit flight | 🅿️ | giants list (anchoring rework) |

## C. Motion and physics

| Capability | Status | Where / note |
|---|---|---|
| Deterministic rigid bodies (spheres, cuboids, planes) | ✅ | `re-physics` box A, twin-run proof |
| Buoyancy, flow forces, swimmers/boats | ✅ | M14 post 4 |
| **Joint articulation (ragdolls, doors, hinges)** | 🔜 | M22 stage II |
| **Character controller (capsule, slopes, steps)** | 🔜 | M22 stage II |
| **Vehicles (wheels, raycast car)** | 🔜 | M22 stage II; boats couple to M14 |
| Cloth / soft bodies | 🔜 | M22's later box — slotted 2026-12-16 |
| Destruction / fracture | 🔜 | M26 — booked 2026-12-12, retired from the giants |

## D. Characters and animation

| Capability | Status | Where / note |
|---|---|---|
| Clip→pose sampling, blending, joint-mask layers | ✅ | `re-core::anim`, CCD IK included |
| Skeletal skinning (deferred + viewport) | ✅ | M8 box B |
| Sequencer: camera/property/anim/VFX/audio/action tracks | ✅ | M15, text→cutscene, frame bake |
| Lip-sync curves written back to clips | ✅ | `voice` |
| **Root motion** | ✅ | M21-9: `re-core::anim` — `root_delta`/`RootTracker` (body-frame drift, global turn, loop seams walked lap by lap, telescoping `then`) |
| Additive layers, procedural aim/foot placement | ✅ | M21-9: `AdditiveLayer` (deviation vs reference) + `Pose::aim`/`Pose::plant`, riding `Animator::additive` on top |
| Motion matching | 🅿️ | not scheduled |

## E. Audio

| Capability | Status | Where / note |
|---|---|---|
| Mixer core: buses, ducking, effects seam | ✅ | `re-audio`; the spatial/acoustic math underneath is a shared read door `schall.*` (`schall.ort`, `schall.lage`, `schall.betten`, `schall.bett`, `schall.hall` — box F) |
| SFX event system, spatial output (multi-layout) | ✅ | M8 |
| AI-voice streaming source; microphone capture | ✅ | `VoiceStream`, `mikro` |
| **Reverb / occlusion zones** | 🔜 | M25 — room and submerged mix; `route_reverb` (M8) is the seam |
| Adaptive music (layers, re-sequencing) | 🔜 | M28 — the tour's score — slotted 2026-12-16 |
| VoIP | 🟡 | M29, the online build-out — capture already lives in `mikro`; the PCM16 framing and jitter buffer of `re-net` are read doors under `draht.stimme` (box G) — transport and devices still await |

## F. UI and text

| Capability | Status | Where / note |
|---|---|---|
| Font glyph raster + atlas | ✅ | `re-render::ui` (ab_glyph) |
| Editor panels, inspector, node graphs | ✅ | `re-editor` |
| **Game HUD / widget kit (buttons, lists, drag)** | ✅ | M21-7: `re-hud` — platform events (mouse, touch, gamepad) fed to the editor's own `Ui`; anchors, progress bars, scrollable lists; D-pad/stick walk the tab ring, South activates; the anchor layout math is a shared read door `hud.*` (`hud.anker`, `hud.anker_liste` — box E) |
| **Localisation tables, RTL/CJK shaping** | 🟡 | M21-8: `re-platform::l10n` (CLDR plurals, region chains, glyph inventory) + `ui::script` bidi & wrapping stand; OpenType Arabic contextual shaping awaits its tables |
| Rich text layout | 🟡 | runs exist for panels; the wrapping/bidi kit shipped with M21-8 (`re-render::ui::script`) |

## G. The play loop

| Capability | Status | Where / note |
|---|---|---|
| Keyboard input, layout-independent | ✅ | `re-platform::input` |
| **Gamepad, touch, key remapping, haptics** | 🟡 | M21-1/2: action seam (`re-platform::actions`) + Linux evdev gamepad, touch and rumble (`re-platform::haptics`) stand; console dialects await their SDKs |
| **Save games: slots, autosave, versioning** | 🟡 | M21-3: `re-platform::saves` — RSAV1 envelope, atomic slots, autosave ring, twin byte-equal in CI; web/console roots await their backends |
| Pause / time scaling | ✅ | M21-4: `re-platform::pace` — picture-freeze + Zeitlupe on the Tick `dt`; the fixed-step core stays untouched |
| In-game options menu | ✅ | M21-5 + M21-7: `re-platform::options` reads/writes the editor's own engine.json, typed gfx/audio/controls view, residue-preserving; the menu widgets themselves ride in `re-hud` |
| Split-screen | ✅ | M21-10: `re-render::camera` (`Viewport`, `split_views`, `view_at`) + `re-wgpu::WgpuBackend::render_splits` (per-view camera slots, forward path; deferred stays full-frame) |
| Screenshot / photo mode | 🟡 | M21-6: `re-platform::photo` + `WgpuBackend::shoot_png` — real PNG capture proven on the software GPU in CI; web/console targets await their backends |
| Achievements, statistics | ✅ | M21-6: `re-platform::achievements` — one-shot unlock events, stats-fed bars, deterministic RACH/RSTA state; console SDK adapters are the neighbours' own door |
| Loading screens | 🟡 | async streaming shrinks the need; none exists |

## H. Online

| Capability | Status | Where / note |
|---|---|---|
| Go netcode service + interest management | ✅ | M9, `services` |
| Dedicated-server wire codec mirror, UDP | ✅ | `re-net`; the whole wire contract reads through doors: `draht.kodex` (WBN1/WBD1 + the sync machine), `draht.varint`, `draht.rahmen`, `draht.sicht` (box G) |
| Build farm + launcher tooling; web build + CI pixel proof | ✅ | `buildkit`, web feature |
| Client prediction / rollback | ✅ | M29, `re-net`; the replica machine and the twin determinism proof read through `draht.rolle` (box G) |
| Matchmaking / lobbies; session encryption | 🟡 | M29 — the lobby's command stream reads through `draht.wartezimmer` (box G); session encryption still awaits |
| Replay/demo recording of gameplay | ✅ | M29 — RPL1 capture in `re-net`, read through `draht.nachspiel` (box G); frame bake covers cinematics too |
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
| GPU timestamps per pass | ✅ | `re-wgpu::passclock` — named milliseconds per pass, panel and agent read the same numbers |
| Deterministic parallel task system | ✅ | `re-tasks` (M20) — fixed join order; bake farm, field solvers and KTX2 streaming decompression byte-identical to their sequential paths |
| Crash reporting / minidumps | 🔜 | Werkbank — slotted 2026-12-16 |
| Telemetry / analytics | ⬜ | absent — and privacy doctrine must be settled first |
| Cert helpers, packaging pipeline | ✅ | `re-pack`; shared read doors `db.*` (asset store) and `paket.*` (release.toml, sealed-package check, tree doctor, `.rex` inspection) — M10 Kiste D |
| Ross export `.rpp` + `.rex` (target OS from tag 1) | ✅ | `re-pack::ross` (RPP1 mirror of `rossmod::container`, strict manifest) + `re-pack::rex` (ELF64 gate + `REX1` signature trailer, §17) — CLI `ross`/`ross-check`/`rex` — docs/ross-export.md |
| Benchmark scene / automated perf runs | 🟡 | demo scenes exist; the perf-regression gate rides the Werkbank |

## K. Platforms

| Capability | Status | Where / note |
|---|---|---|
| Linux x86 first-class; WebGPU browser build | ✅ | CI proven |
| Windows desktop | 🟡 | winit path exists; a standing CI gate rides the Werkbank |
| Consoles (NDA SDKs) | 🟡 | private repos, docked traits |
| Mobile (Android/iOS): touch input, battery tier | ⬜ | touch seam runs since M21-1; the backends remain absent |
| VR / XR (OpenXR) | 🔜 | M23 — the last in the 2026-12-10 verdict; M24–M29 fell behind it since |

## Retrofit candidates — the author's verdict of 2026-12-10

1. **Play-loop kit** (gamepad/touch/remap/haptics, save slots, pause
   seam, options menu, screenshot) — one coherent milestone makes the
   engine demonstrably *playable*; strongest candidate.
2. **Post chain** (bloom first, then DOF + motion blur + film kit,
   FXAA-class web floor) — pairs naturally with M18's light work.
3. **Language and HUD** (localisation tables, widget kit) — fits the
   M16 era, since starter content wants to ship talkable.
4. **Physics tier II** (joints → character controller → vehicles;
   cloth later) — after M14 water physics proves the solver seam.
5. **Netcode follow-up** (prediction/rollback, lobbies, VoIP, replays)
   — its own milestone when the content era has multiplayer demand.
6. **VR/XR** — milestone with a date, or onto the giants list; needs
   an explicit verdict.

*Verdict 2026-12-10: 1 → **M21** (play-loop kit, runs after M16);
2 → **M18** (film-kit posten in the light era); 4 → **M22** (physics
stage II, after M21); 6 → **M23** (VR/XR). Verdict 2026-12-16 (the
gap audit against Game Engine Architecture): the rest found homes —
3 → **M21** (HUD, widget kit, localisation, root motion, additive
layers, split-screen); decals → **M18**; texture streaming and
virtual texturing → **M19**; room acoustics (reverb, occlusion,
submerged mix) → **M25**; adaptive music → **M28** (the tour's
score); 5 → **M29** (the online build-out, the era's new tail);
crash reporting, the perf-regression gate and the Windows CI gate →
the **Werkbank**; cloth rides M22's later-box post. Only telemetry
stays slot-free until the privacy doctrine is settled; cloud saves
and motion matching remain parked on purpose.*
