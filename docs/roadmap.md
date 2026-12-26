# Milestone roadmap

[English](roadmap.md) | [Deutsch](roadmap.de.md)

The full checklist between „clone the repo“ and „ship the game“, with
honest state of repair. ✅ done and test-covered · 🟡 partially built ·
⬜ not started · 🚫 withdrawn. Background on any block:
[architecture](architecture.md) · [cinema](cinema.md) ·
[rendering](rendering.md) · [vram](vram.md) ·
[ki-integration](ki-integration.md) · [ross-docking](ross-docking.md).

## What runs today

* glTF scenes load and render offscreen (`re-demo`, `re-wgpu`)
* window + input + event loop (`re-platform`, tested headless)
* ECS with generation-checked handles (`re-ecs`)
* world partition: clipmap streaming, quality tiers T0..T4, byte
  budget, pooling — deterministically testable without a GPU
  (`re-world`, incl. async IO worker pool reading cell files)
* cells move into VRAM asynchronously and are released after a grace
  period — the `stream-demo` fly-over exercises the whole chain
  (`re-world::handoff`, `re-wgpu`)
* deferred render pipeline V2: G-buffer → clustered lighting → HDR +
  tone map → cascaded shadows → FSR1, driven by a declared render
  graph, every stage pixel-diff verified against its CPU reference
  (`re-render`, `re-wgpu/tests/deferred.rs`)
* GPU-driven draws: compute culling (frustum + Hi-Z) fills indirect
  args on the GPU, one multi-draw per mesh batch — the CPU core
  `re_render::gdr` is the verified mirror (`re-wgpu/tests/gdr.rs`)
* editor frontend with dockable panels, live inspector and value
  scrubbing over the ECS, project load/save, glTF/OBJ/USD import —
  windowed and as a headless `--ui-png` CPU frame (`re-editor`)

## Phase 1 — the engine era: M1–M15 ✅

*The first era built the tool shelf: data model, rendering, editor,
simulation, media, online side, AI-native doors, procedural worlds
and cinema — closed by the security & bug phase (2026-12-13) and
shipped as **v0.3.0**, at 259 audited registry tools / 17 panels;
the count runs on, box by box, in the Phase 2 sections below (348 as
this line is written). The detailed history of
every box stays in the milestone sections below; M0 (repo bootstrap)
belongs to this phase as well.*

- **M0** — repo, workspace, core data model, glTF pipeline ✅
- **M1** — offscreen glTF scene rendering (`re-render` + `re-wgpu`) ✅
- **M2** — platform layer: window, input, delta time (`re-platform`) ✅
- **M3** — ECS & world streaming ✅ — grid, clipmap, tiers, async IO,
  GPU handoff, HLOD, ego handoff mid-flight
- **M4** — editor ✅ — dockable panels, live inspector, import
  pipelines, undo/redo, capability console + RPC bridge
- **M5** — render pipeline V2 ✅ — deferred HDR, cascaded shadows,
  temporal upscaling, GPU-driven draws ([rendering](rendering.md))
- **M6** — dynamic GI & reflections ✅ — Lumen-style software ray
  tracing, hardware RT as an optional quality switch
- **M7** — path tracing & ray reconstruction ✅ — progressive tracer,
  denoiser, offline and bake modes (`re-offline`)
- **M8** — media stack ✅ — audio (spatial output, AI-voice rail),
  VFX, physics, animation
- **M9** — online side ✅ — Go netcode `netd` + Rust mirror `re-net`
  over a live UDP line, dedicated server, build farm, WebGPU web build
  with CI pixel proof ([netcode](netcode.md) · [web](web.md))
- **M10** — consoles & shipping ✅ — package filesystem `RPAK1`,
  sealed releases + certification, and the port contract that names
  every seam a console SDK docks to
  ([packagefs](packagefs.md) · [console-porting](console-porting.md))
- **M11** — AI-native editor ✅ — assistant panel (passive/live/chat),
  every capability one registry tool for mouse and agent alike,
  audited at 252 tools / 17 panels; Lua scripting, dynamic plugins,
  AI voices, device sound, microphone capture & hearing, Wasm sandbox
  ([ki-integration](ki-integration.md))
- **M12** — procedural worlds ✅ — `pcg.*`: description-first
  generation, biome maps with inpainting guarantees, runtime chunk
  streaming through the `CellSource` seam, PCG graph schedules, and
  the generate→author/bake flow — proven per cell: baked == streamed
- **M13** — device profiles & auto-downgrade 🚫 withdrawn — Pi target
  retired 2026-12-09; the engine ships for the desktop tier
  ([ADR-0005](adr/0005-primary-target-desktop.md))
- **M14** — water ✅ — spline rivers with live carving (`wasser.*`),
  the deterministic FFT sea with its on-device mirror, Jacobian
  whitecaps, shallow-water solver with coast mask and breaking ledger
  (`meer.*`), two-tier physics coupling (`schwimmen.*`) and the
  seeded weather bridge (`meer.wetter*`); follow-up boxes registered
  at the end of the M14 section ([rendering](rendering.md) §7)
- **M15** — cutscenes & intros ✅ — sequence library, runtime player,
  boot intro, text → cutscene, signal track, deterministic frame bake
  ([cinema](cinema.md))
- **Wiki** — docs in three layers 🟡 — rustdoc ✅, user handbook
  EN/DE ✅, API browser in the editor landed — the phase's last
  yellow dot stays until the dump's artifact job rides a push
- **Signature feature** — strategy ↔ first-person 🟡 — the handoff
  itself already works mid-flight ([cinema](cinema.md))

## M0 — Repo & core data model ✅

- [x] MIT-licensed workspace, crate layout, bilingual docs
- [x] Scene graph, meshes, materials + textures (`re-core`)
- [x] Animations & skeletons, terrain & tilesets (`re-core`)
- [x] glTF 2.0 import/export incl. texture embedding (`re-io`)

## M1 — First pixels ✅

- [x] Backend-neutral render layer: `GfxBackend`, camera, billboard
      batches (`re-render`)
- [x] wgpu backend: Vulkan/Metal/WebGPU, DirectX via wgpu; offscreen
      and windowed (`re-wgpu`)
- [x] Demo binary renders a glTF scene with textures (`re-demo`)

## M2 — Platform layer ✅

- [x] Windows, input, event loop, delta time (`re-platform`/winit)
- [x] Headless mode — every layer testable without a display

## M3 — ECS & world streaming ✅

- [x] **M3a** Entity-component-system: generation handles, sparse-set
      storage, system schedule (`re-ecs`)
- [x] **M3b** Grid & clipmap: anchor-quantized active cell set, hole-free
      coverage, ≤2× overlap at band borders (`re-world::grid/clipmap`)
- [x] **M3b** Quality tiers T0..T4 with hysteresis and dwell time —
      minimap marker to cinematic mesh as one continuous function
      (`re-world::tier`)
- [x] **M3b** Streamer: byte budget, deterministic priority, eviction
      coarse-first then LRU, pooling instead of unloading
      (`re-world::stream`)
- [x] **M3c** Async IO pipeline: worker-thread pool behind `CellSource`,
      file-backed block store, cancel-safe, never blocks the caller
      (`re-world::io`)
- [x] **M3c** GPU handoff: triple-buffered `CellHandoff` with per-frame
      byte quota, retire grace, deferred release; `upload_cell`/
      `release_cell` in the backend traits, cell residency in `re-wgpu`
      — demonstrated end-to-end by `stream-demo` (fly-over of a
      formula world streamed through the real GPU pipeline)
- [x] **M3d** HLOD: baked far-field summary meshes at the clipmap rim
      (`re-world::hlod` — cluster registration, take-over zone with
      hysteresis, fade-out; demonstrated by `stream-demo`)
- [x] **M3e** First-person handoff: control transfer mid-flight without
      scene rebuild (`re-world::ego` — smoothed camera blend, input
      ownership, world streaming untouched; demonstrated by `stream-demo`)
- [x] IO telemetry: measured load latency/throughput drives tier
      hysteresis and dwell adaptively (slow disk → degrade earlier)
- [x] MCP tools: agent-facing capability bindings for streaming and
      scene queries (`re-agent::world` — world/cell/instance tools on the
      shared `WorldPartition`, same registry the editor uses)

## M4 — Editor ✅

- [x] Scene view with live camera into the streaming world
      (`re-editor` — free-fly camera, streaming world follows the
      viewpoint; windowed + headless smoke path)
- [x] Outliner & inspector over the ECS (`re-editor::outliner` — `ComponentRegistry` with type-erased JSON access, `Outliner`, `ecs.entities/entity.components/entity.get/entity.set` capabilities; `re-ecs` `World` made `Send`)
- [x] Import pipeline wrapping `re-io` (`re-editor::import` — `import_gltf`, `import.preview`/`import.gltf` capabilities, Roundtrip-Test)
- [x] Undo/redo as reversible systems (`re-editor::undo` — `Command<T>` trait, `CommandStack` with cursor, built-in commands for camera/selection/view-mode, `editor.undo/redo/history` capabilities)
- [x] Worldbuilder project loader (`re-editor::project` — `ProjectDoc` mit Pfad/Dirty, `project.new/load/save/close/info` capabilities, Roundtrip-Test)
- [x] Editor frontend P1: widget toolkit (draw list, text atlas, input
      routing, docking manifest, theme) + the `default` preset with the
      engine's own identity (`re-render::ui` widgets, `re-editor::layout`
      manifest + `presets/default` data, `re-editor::panels` over
      `EditorContext::call`; windowed overlay via `render_with_ui` +
      `--ui-png` CPU proof; data-driven per ADR-0001
- [x] The `ue5` preset (P2) — the optional Unreal look as pure data:
      ten German menu titles, UE5 panel dock and measured Slate colors
      (near-black cool grays, blue accent) in `presets/ue5`, selected
      via `--preset ue5` (`--ui-png` proves it CPU-side like the
      default preset); menu titles now measure their visible label,
      which re-times the default chrome's menu slots to their true
      widths (idle PNG baseline refreshed with this fix)
- [x] Docking interaction on the default layout (grab splitters to
      resize panels, grab tabs to redock with edge/center drop zones —
      `dock_splitters`/`dock_set_ratio`/`dock_take`/`dock_put` in
      `re-render::ui`, `drop_zones` + drag ghost in `re-editor::panels`;
      OS-level floating windows deferred)
- [x] Direct value editing in the inspector (click a number field to
      type, drag the property name to scrub — horizontal only,
      Shift ×10 fast, Ctrl ×10 fine, live value in a box under the
      frozen cell like the UE5 reference;
      `Ui::drag`/`Ui::scrub` in `re-render::ui`, editable number leaves
      in `re-editor::panels`; every write stays on the
      `ecs.entity.set` capability path)
- [x] More file formats (breadth over single-tool migration):
      OBJ (+MTL) reader/writer on top of the existing glTF path,
      extension dispatch in `re_io::import/export`; unified texture
      loading (`re_io::tex`) for PNG/JPEG/TGA/BMP/QOI plus native DDS
      — uncompressed bit-mask formats, BC1–BC5 (DXT1/3/5/ATI1/ATI2)
      and BC7 (own decoder, bit-exact per spec), DX10 header included.
      KTX2 containers decode natively too (uncompressed and BC
      payloads, bit-identical to DDS). Mip chains arrive with the
      file (DDS/KTX2) or are computed (`build_mip_chain`); re-wgpu
      uploads the full chain and samples it trilinearly. OpenEXR
      decodes through the pure-Rust `exr` crate (linear float
      clamped and sRGB-encoded into RGBA8). ETC2/EAC — the mobile
      target format — decodes natively too (RGB8, RGB8A1, RGBA8, EAC R11/RG11
      via own CPU decoder); signed EAC answers back cleanly. ASTC decodes
      natively as well: all fourteen 2D block sizes, UNORM and SRGB,
      void-extent and dual-plane included; per-block output is
      fuzz-validated bit-exact against two independent reference decoders
      (details in `THIRD_PARTY_NOTICES.md`).
      Binary FBX ≥ 7.4 imports meshes, materials, skins and animation
      takes through the pure-Rust `fbxcel` crate (import only; ASCII,
      pre-7.4 and fully compressed FBX answer back cleanly).
      Open standards only; content from other
      engines arrives through their official exporters (UE/Unity export
      FBX/USD/glTF themselves).
- [x] Format backlog: USD (ASCII subset) as a further importer —
      `.usda`/`.usd` through the own reader: prim tree, xformOps,
      meshes (polygon fan, handedness fix), UsdShade preview materials
      with inherited bindings, Z-up fix-up root; references, variants
      and binary `.usdc` answer back cleanly.
      Proprietary scene formats
      (`.uasset`/`.umap`, `.unity`) stay unsupported — parked as an
      idea until the vendors publish open formats; game code never
      migrates anyway
- [x] Texture backlog, open remainder: ETC1S inside KTX2 now decodes
      too — the own `etc1s` module unfolds the Huffman tables and the
      endpoint/selector codebooks, rebuilds the EAC-A8 plus ETC1 block
      vectors from the slice bit streams, and the fuzz-verified `etc2`
      path computes the pixels; verified byte-exact against Binomial's
      reference transcoder on eight sample files (RGBA with an
      11-level mip chain included). UASTC and Zstd-supercompressed
      levels (`ruzstd`, pure Rust) already worked — decode-side
      breadth for the streaming pipeline is complete

## M5 — Render pipeline V2 ✅

- [x] Deferred pipeline: MRT G-buffer (`deferred_v1`) + lighting pass over
      the abstract `surface_at` interface — GPU output pixel-diff verified
      against the CPU reference (ADR-0003, `re-wgpu/tests/deferred.rs`)
- [x] HDR float targets + tone mapping: the lighting pass writes an
      RGBA32F target (values > 1.0 survive), a tone-mapping pass mirrors
      the `re-render::hdr` curves in WGSL (ACES/Reinhard; AgX pending
      its mirror) — pixel-diff verified against `HdrPipeline::process()`
- [x] Clustered point lights in the deferred lighting pass: the shader
      finds each pixel's cluster (tile x log depth slice, depth
      reconstructed from the depth buffer) and sums its lights —
      pixel-diff verified against the CPU reference through the HDR
      target and the tone-mapped output
- [x] GPU compute light culling: a compute pass mirrors
      `cluster_view_aabb` + `sphere_intersects_aabb` and writes the
      per-cluster light lists — verified index-for-index against
      `cull_lights()` on the CPU across every cluster (the CPU core
      remains the test reference)
- [x] Shadow 2.0 cascaded: the GPU depth pass mirrors
      `re-render::shadow` tap-for-tap — one depth layer per cascade in
      a 2D-array map, sphere fit with texel snapping (computed by the
      CPU core per frame), 3x3 PCF through a hardware comparison
      sampler; map probes and every floor pixel verified against the
      CPU reference on the readback map
- [x] Shadow 2.0 clustered: shadow-casting point lights render six
      faces into one `Depth32Float` depth-array atlas (layer = slot · 6
      + face, up to four lights); `re-render::pointshadow` mirrors face
      selection, 90° projection, slope bias and 3x3 PCF tap-for-tap,
      and the clustered pass multiplies each light's contribution by
      its atlas visibility — atlas probes and every floor pixel
      verified against the CPU reference on the readback atlas
- [x] Upscaling adapter FSR1 (EASU + RCAS) behind the deferred chain's
      tone map — the low-tier path: render internally at 1/scale,
      upscale to display. The WGSL mirrors `re_render::fsr` (port of
      AMD `ffx_fsr1.h`, MIT) tap-for-tap, pixel-diff verified, and the
      quality gate proves FSR1 beats bilinear against the native frame
- [x] Desktop-tier upscaling: in-house temporal upscaler (FSR2-style) —
      jittered internal HDR accumulates in a display-sized unjittered
      RGBA32F history between lighting and tone map, YCoCg variance-box
      clamp, velocity-only reprojection; the WGSL mirrors the CPU core
      `re_render::tupscale` frame-for-frame and the quality gate shows
      the phase averaging beating bilinear against the native frame.
      Vendor slots (FSR2/3 · XeSS · DLSS) stay honest `available()==false`
      adapters until an SDK integration lands ([rendering](rendering.md))
- [x] Render graph: the deferred chain (cull → G-buffer → lighting →
      post → FSR1) is declared once as data (`re_render::graph`); the
      `re-wgpu` executor follows the compiled plan — the execution
      trace proves the order, the pixels stayed identical (every
      pixel-diff gate still green). Transitions ship with the plan
      (implicit on wgpu, explicit data for later backends); texture
      aliasing follows with a target pool — the lifetimes are already
      computed
- [x] GPU-driven draw path: compute culling (Gribb/Hartmann frustum +
      Hi-Z occlusion) writes per-mesh instance lists and indirect draw
      args; one multi-draw consumes them. Bindless arrays were planned —
      wgpu 30 has none, so the portable per-instance storage table
      ships instead (documented deviation in `docs/rendering.md`); the
      Hi-Z pyramid builds at frame end (occlusion one frame late,
      never falsely occluded). The integration gate mirrors
      `re_render::gdr::cull` tap-for-tap: culled lists and args match
      the CPU reference per drawer, and the GPU-driven G-buffer equals
      the classic path channel for channel (`re-wgpu/tests/gdr.rs`)

## M6 — Dynamic GI & reflections ✅

- [x] Lumen-style software ray-tracing path — *core landed:* `re_render::sdf`
      (analytic distance primitives, sphere tracing with gradient normals,
      one-bounce hemisphere gather) with the WGSL mirror `sdf.wgsl`
      (`re_wgpu::SdfGpu`) checked tap-for-tap (`re-wgpu/tests/sdf.rs`); *live
      in the deferred chain:* the stitched shared kernel (`sdf_common.wgsl`)
      gathers as pass `d-sdfgi` before `d-light` (`re-wgpu/tests/sdfgi.rs`);
      *bake landed:* `re_render::meshdf` bakes a triangle soup into a KD
      brick with conservative per-node lower bounds (sub-hull distance +
      center-distance bound), exact point–triangle (Ericsson) and
      two-sided Möller–Trumbore hits on top — the WGSL mirror
      `meshdf.wgsl` (`re_wgpu::MeshDfGpu`, one packed field buffer to
      stay inside the downlevel storage budget) is checked tap-for-tap
      (`re-wgpu/tests/meshdf.rs`) and is also the CPU reference the
      hardware-RT branch parities against; *world field & surface cache
      landed:* `re_render::clipmap` composes the global toroidal clipmap
      (doubling voxel edge per level, anchor quantized to the finest
      voxel, every index through `gi::qidx`) from baked mesh sources as a
      conservative per-texel minimum with source-number tie-break, and
      the surface cache gathers level-0 surface probes — direction
      bundles from `sdf::hemi_dir` arrive as data, the march is sphere
      tracing with one-bounce emission plus sky; the WGSL mirror
      `clipmap.wgsl` (`re_wgpu::ClipGpu`, search math stitched from
      `meshdf_common.wgsl` — one source with the mesh-DF pass) is checked
      field-for-field and move-for-move (`re-wgpu/tests/clipmap.rs`)
- [x] Hardware RT as optional quality switch — *landed (M6):* the
      `re-native` crate runs `VK_KHR_ray_query` in compute over ash
      (runtime-loaded `libvulkan`), with precompiled SPIR-V kernels,
      BLAS/TLAS from triangle soups and CPU-staged grid upload into the
      deferred chain (`d-rthw`, feature `rthw`, opt-in gates on RT
      adapters, `skip` everywhere else); without an RT adapter or an
      ordered stage old frames stay bit-identical. See
      `docs/rendering.md` §3.
- [x] `re-native` backend for vendor RT stacks — *landed (M6):* ash +
      `VK_KHR_acceleration_structure`/`VK_KHR_ray_query` behind feature
      `rt` (default off — CI builds without any Vulkan dependency);
      probes, mirror render and the GI gather kernel live there and
      carry their own gates (spike + parity vs `re_render::meshdf`).
- [x] Volumetric fog & light shafts (froxel grid, compute-injected per
      cluster; low-res tier runs on WebGPU) — *live in the deferred
      chain:* the CPU core `re_render::froxel` (quadratic depth slices,
      height-falloff density, HG phase along the camera ray) is injected
      by pass `d-froxel` and marched by `d-light` tap-for-tap
      (`re-wgpu/tests/froxel.rs`); cone producers for light shafts
      inject on the same pass (`FogSpot`, smoothstep aperture, frame D
      of the gate), and a temporal accumulator blends each frame into
      the previous one on a ping-pong grid (`accumulate`, frames E–G —
      hard takeover on reset, shaft ghost while fading out);
      fog and clouds share one
      volumetrics core (density injection, one ray integrator, the
      temporal accumulator), producers differ per feature
- [x] Clouds as a traversable volume on the shared core (global shell,
      sampled base + fractal detail, forward scattering, streamed via
      `re-world` cells) — no skybox painting, the perspective switch
      demands clouds you can fly into — *live:* `re_render::clouds`
      (`CloudLayer`, bit-exact lattice hash, value-noise FBM, coverage
      aperture) injects through `FroxelGrid::inject_with_clouds`,
      `cs_froxel` mirrors tap-for-tap, gate `re-wgpu/tests/clouds.rs`
      (grid, march, sky brightening, dormant branch)
- [x] Radiance Cascades as a cheap GI tier (compute-only soft GI/shadows,
      no hardware RT, browser-capable) — 2D reference core `re_render::gi`
      (Li & Eisemann 2023): level grids with doubling steps, rays terminated
      by the coarse lookup (extinction + angle mix), updated coarse→fine;
      the WGSL compute mirror `rc.wgsl` (`re_wgpu::RcGpu`) lands the same
      cascade field tap-for-tap across levels, directions and channels
      (`re-wgpu/tests/gi.rs`). 3D world GI is covered by the Lumen path above

## M7 — Path tracing ✅

- [x] Progressive path tracer — CPU reference core `re_render::pt`
      (lowbias32 integer stream, trig-free Malley directions, diffuse
      SDF bouncing with a parallel albedo table and sky, running mean
      per pass) plus the WGSL mirror `pt.wgsl` (`re_wgpu::PtGpu`, which
      stitches the same SDF kernel as the GI path and accumulates in
      the storage field) — tap-for-tap through gate
      `re-wgpu/tests/pt.rs` (series of 1/3/10 passes, hardened across
      depths 1–6, scene asserts for direct and bounce light; found
      BUG-007)
- [x] Ray reconstruction / denoising — CPU reference core
      `re_render::rr` (image-space à-Trous wavelet chain: five levels
      of dilated 3×3 kernels with edge-avoiding weights from a
      first-hit guide field — position, normal, plane-offset and
      albedo — all weights rational, no transcendentals, threshold
      scaled by `1/sqrt(pass)`; the guide draws its jitter from the
      same stream as the tracer pass so it sits exactly on the image
      it denoises) plus the WGSL mirror `rr.wgsl` (`re_wgpu::RrGpu`,
      guide kernel plus level kernel with a half-and-half double
      buffer, stitched to the same SDF kernel) — tap-for-tap through
      gate `re-wgpu/tests/rr.rs` (real 8-pass tracer progress plus a
      hard two-surface edge case; RMSE wins against the long run in
      the unit gates)
- [x] Offline & bake modes — CPU bake core `re_render::bake`
      (incident irradiance on virtual flat patches: cosine-weighted
      primary rays from the same lowbias32/Malley stream, first-hit
      emission else sky, unbiased estimator `π · mean(L)` — direct
      light first) plus the WGSL mirror `bake.wgsl`
      (`re_wgpu::BakeGpu`, stitched to the same SDF kernel) — gate
      `re-wgpu/tests/bake.rs`; the still track `re_render::offline`
      (tracer progress → optional Box 2 denoise → HDR encode on the
      host) composes the landed mirrors as `re_wgpu::OfflineGpu` —
      gate `re-wgpu/tests/offline.rs`; the CLI `re-offline` writes
      deterministic stills (PNG) and bakes (little-endian f32
      triples from the CPU core, bit-identical across platforms)

## M8 — Media stack ✅

- [x] Audio: SFX event system (`re-audio`) — mixer core: buses,
      sidechaining, reverb zones, 3D spatialization, sample playback
      (Box A: dependency-free DSP core + silent backend; Box B: SFX
      events, cpal device backend, WAV import via hound)
- [x] Spatial output (Sound Box A): mixer layouts — stereo (default,
      bit-identical to before), binaural headphone panning (ILD +
      ITD + head-shadow per voice), 5.1 bed with VBAP point
      placement, and 2D FOA ambisonics (encode + a pressure-matching
      stereo decoder); all pure deterministic CPU laws in
      `re-audio::out`, checked headless through the silent backend
- [x] Immersive/proprietary output Box A (engine seam, `re-audio`):
      object voices (`VoiceCmd.object`) still render to the bed
      exactly as before and record a dry mono feed with position
      metadata through the `ObjectTap` (frame-budgeted ring,
      overflow counted — `VoiceStream` doctrine); the open, fully
      documented REOF object-stream format is the contract that
      private Atmos/DTS:X encoders (NDA, out-of-tree) consume;
      `SinkCaps` + `route_reverb` are the capability switch — an
      EAX-capable sink gets the `EaxPreset` handed off (hardware /
      driver DSP), otherwise the open chain derives `rt60` from it.
      Evaluation stays pure and deterministic; a gate proves the
      bed is bit-identical with the tap running
- [x] Immersive/proprietary output Box B (interchange, in-tree):
      BWF carrier (`re-audio::bwf`) embedding the REOF object stream
      as a `reof` chunk (plain WAV readers still see the bed) and an
      optional lossless FLAC delivery rail behind feature `flac`
      (system libFLAC via a tiny C shim — off by default, the core
      stays dependency-free; the OpenAL Soft EAX/EFX bridge remains
      an out-of-tree adapter per the private NDA backend pattern)
- [x] AI-voice streaming source (Sound Box B): `VoiceStream` — a
      producer-fed mono ring with a monotone write edge (overflow is
      dropped and counted, never overtakes the listener) that the
      mixer reads as a voice; underruns wait in silence instead of
      dying, and a sentence ends once the producer signals `end` and
      the reader drains the edge. A pre-fed stream renders
      bit-identical to the same data as a sample, in every layout.
      `VoiceEngine` is the provider contract (ADR-0004: the engine
      never dials an endpoint itself), `BufferEngine` a deterministic
      local reference, `VoiceFeed` the chunk→ring pump; the M11
      voice box builds on it
- [x] VFX effect core (`re-vfx`) — deterministic CPU particle sim
      (SoA pool per play, fixed step pipeline), effect graphs that
      compile to module chains: emitters (rate/burst, spread cone, speed & life
      ranges), gravity, drag, world-axis swirl, life gradients for
      color & size, splitmix64 spawn noise, hard particle budget
      (Box A: CPU parity core landed; Box B: GPU particle docking
      landed — the splat core `re-vfx::raster` is the truth,
      `re_wgpu::fx::FxGpu` mirrors the billboard charge out of the
      instance buffer pixel for pixel, and the optional
      hardware-blend overlay (`overlay_hw`: instanced quads, additive
      One/One on `Rgba16Float`) verifies against that same reference
      inside the wider half-float band; Box C landed engine-side —
      effect graph as a Serde document with a chain compiler, curve
      gradients bit-exact between two keys; the editor's graph panel
      stays its own roadmap line)
- [x] Physics core (`re-physics`) — rigid bodies (spheres, cuboids,
      planes), two-pass sequential-impulse solver (velocity pass with
      warm-started impulses and friction cones, Baumgarte position
      pass on pseudo velocities), sleeping/waking, bit-exact replay
      on identical builds
      (Box A: honest i<j broadphase; Box B: SAP/grid broadphase, ECS
      transform sync, kinematic ragdoll characters, vehicle raycast
      wheels; Box C: joints & dampers)
- [x] Animation Box A (CPU pose kernel, `re-core::anim`): clip→pose
      evaluation (absolute and bind-relative channels, loop wrap),
      pose blends with shortest-arc normalized lerp, override layers
      with joint masks, a fixed-step `Animator` with crossfades, and
      acos-free CCD inverse kinematics (arc quats: roots and cross
      products only); evaluation stays a pure function of
      (skeleton, clip library, animator state) — the scrubbing and
      offline-render precondition from `cinema.md`
- [x] Animation Box B: ECS pose system (`re-world::pose`) + GPU
      skinning: `PoseRig` components (skeleton instance, `Animator`,
      quality tier) step each frame through the `Schedule` into
      bone-space matrices (`global · inverse(bind)`); `blend_bone`
      is the CPU reference kernel the WGSL forward shader mirrors
      draw for draw — JOINTS/WEIGHTS vertex slots, a 64-bone
      uniform block, and unskinned batches bind the `n = 0`
      identity block so their output stays bit-identical to before.
      Tier routing per `rendering.md` §8: the state machine runs at
      one shared tick in every tier, `T2+` instances stop writing
      bones and take the billboard draw route. llvmpipe parity
      gates prove GPU pixels against the CPU kernel
- [x] Animation Box B follow-up deferred skinning: the deferred
      geometry pass and both shadow passes share one `vs_geometry`,
      so skinned geometry now casts skinned shadows too — the same
      draw-for-draw `blend_bone` mirror as the forward pass,
      JOINTS/WEIGHTS slots on the shared 56-byte vertex, a
      batch-level bone uniform in its own bind group (`g2`), and
      unskinned batches bind the same `n = 0` identity block so
      their output stays bit-identical. Driven (GDR) mode falls back
      to the classic draw branch when any batch carries bones — the
      instance table has no bone slots yet, so skinned frames draw
      honestly instead of silently holding the bind pose. llvmpipe
      parity gates: depth-buffer and shadow-map probes against the
      CPU kernel, plus a forward-vs-deferred same-pixel agreement
- [x] Scene-viewport box & editor skinning (Animation Box B follow-up):
      `re-editor::scene_view` traverses the loaded project — mesh
      nodes, tilemap cells, skinned geometry — into draw batches the
      editor viewport renders beside terrain and HLOD. `AnimDoc`
      gained the scene binding: importing a project animation copies
      skeleton and clip into the document and routes the pose
      straight into `DrawBatch.bones`, so glTF-imported skinning plays
      at the timeline's time — the same `PoseSystem` path the ECS
      takes, and a gate compares registry bones with the direct kernel
      call draw for draw. llvmpipe viewport gates skin a project quad
      to the CPU-predicted spot through the real shader; the `anim`
      preset's timeline grew a scene row (bind by click, unbind tag),
      `anim.tick` drives playback from the editor frame, and
      `--scene <file>` plus `--scene-time <t>` load a project or model
      on startup for evidence shots. An empty project leaves the
      viewport frame bit-identical, bone clamps match the shader's
      64-bone limit
- [x] Animation Box C: timeline & curve panel in the editor — the
      `anim` preset docks a Timeline panel whose scrubbing runs
      through `anim.*` capabilities (ADR-0001): a demo puppet and a
      clip library live in an `AnimDoc`, every edit (seek, step, key
      set/capture/remove, curve sampling, save/load) is a capability,
      and the ruler click scrubs bit-identically to calling the pure
      evaluator directly — the parity gate proves registry path and
      kernel path agree at every sampled time. Curves are polylines
      over `Channel::sample`, never a second interpolation
      implementation; the panel offers the full edit surface for the
      sequencer box to build on

## M9 — Online: the Go side ✅

- [x] Netcode service (Go) with server-side interest management
      (`services/netd`: deterministic interest law, `WBN1`/`WBD1`
      wire contract, JSONL control plane and UDP frame plane —
      ADR-0006, docs/netcode.md; goldens pin the byte layout for the
      Rust mirror)
- [x] Dedicated server (`crates/re-net`: mirrored wire codec, UDP
      frame layer, interest law, client view and hub host — std-only,
      byte-identical to `netd` via cross-language goldens — plus the
      headless `re-dedicated` binary; end-to-end gates drive a real
      Rust client against a real `netd` process, CI job `e2e-netcode`)
- [x] Build farm & launcher tooling (`services/buildkit`:
      deterministic manifest/plan/verify/diff JSONL over the asset
      cache — stdlib-only, offline; docs/buildfarm.md)
- [x] WebGPU web build of the runtime (`web` feature in `re-wgpu`,
      `web-demo` bin on wasm32-unknown-unknown, Trunk bundle under
      `web/`, CI job `web` — see `docs/web.md`)
- [x] Browser pixel proof of the web build (CI job
      `web-pixel-proof`: headless Chrome with a software GPU
      (SwiftShader) paints the bundle, the console log proves the
      boot and `tools/webproof` measures painted geometry — PNG and
      log stay as artifacts. First green run proved the honest
      fallback: no WebGPU adapter headless, so the runtime booted
      "über webgl" and painted 45.9% scene pixels; docs/web.md)

## M10 — Consoles & shipping ✅

- [x] Port contract for the public traits (landed 2026-12-13:
      [console-porting](console-porting.md)) — every seam a vendor
      module docks to is named: `PlatformApi`/`App` with `Headless`
      and the winit module as reference, `GfxBackend` with the wgpu
      implementation and the CPU reference as the pixel gate, the
      audio mixer with `Silent`/cpal backends, `re-pack` storage and
      the `re-net` UDP contract; plus the opt-in feature switches
      that keep loaders out of a console build and the gate ladder a
      port stays green on (headless suites, registry audit,
      determinism proofs, paint proof on the web template). The
      NDA-bound docking itself (SDK calls inside a module built
      against these traits, TRC checklists, kit delivery) is and
      stays each NDA holder's private-repo standing duty — external
      by industry pattern, no longer a checkbox of this milestone
      (README Consoles; [ADR-0005](adr/0005-primary-target-desktop.md))
- [x] Certification helpers, publishing pipeline (`re-pack` side:
      sealed packages — `.rpak` + buildkit-conform sidecar manifest
      that `buildkit verify` accepts; `release.toml` staging with
      Semver/name gates, `release.info` and `launcher.manifest.jsonl`;
      `doctor` audit for UTF-8, path leaks and manifest honesty;
      docs/packagefs.md. The NDA-bound part — TRC checklists, kit
      delivery — stays with the private SDK backends)
- [x] Package filesystem: mountable compressed game-data archives
      (MPQE/.pak style) — per-file or per-block zstd, seek tables for
      random reads, patches as overlay archives (`crates/re-pack`:
      `RPAK1` format — seek table with per-file SHA-256, range reads
      that decompress only touched blocks, overlay mounts, golden
      byte tests; `re-pack` tool with create/list/extract/verify/patch;
      docs/packagefs.md)

## M11 — AI-native editor: UE5 breadth, plugin open ✅

*The editor of this engine is built for two kinds of users from day
one: the human at the viewport and the agent at the registry. The
target is the functional breadth of the UE5 editor — landscape,
sequencer, VFX, audio, visual scripting, profiling — realized as
plugins over one capability registry ([ki-integration](ki-integration.md)),
so that every window a human can open is a tool the AI can call, and
one sentence can drive what used to take a hundred clicks.*

**Foundations**

- [x] Plugin architecture: engine & editor features ship as plugins
      against a stable extension API (panels, importers, ECS systems,
      render passes, registry tools); dynamic loading, versioned,
      sandboxed third-party plugins opt-in (native `.so` or Wasm)
      — decided in [ADR-0007](adr/0007-plugin-architecture.md);
      stage 1 landed (seam, tier-1 static plugins for VFX and
      animation, API-version contract); stage 2 native dynamic loading
      landed as opt-in feature `dynamic` (`re-plugin::dynamic` loader
      with version handshake and tier guard, doors `plugin.load` and
      `plugin.list`, `--plugin` on the audit channel, example cdylib
      `re-plugin-hello`); stage 3, the sandboxed third-party tier,
      landed as opt-in feature `wasm` (`re-plugin::wasm` sandbox on
      wasmtime: fuel budget per call, size and memory ceilings, one
      log bridge — no filesystem, no network; guests register no
      doors; always-registered doors `plugin.wasm.*` decline honestly
      without the feature; `--wasm-plugin` on the audit channel)
- [x] Double addressability rule: no editor feature ships without a
      capability-registry tool; the UI is a client of the same tools
      (undo-safe, batchable by the agent) — machine-checked audit per
      [ADR-0007](adr/0007-plugin-architecture.md), gating CI via
      `editor.registry.audit` / `re-editor --registry-audit`
- [x] Scripting layer: embedded scripting (e.g. Lua or Rust hot-load)
      for game logic and editor automation, also exposed as tools —
      decided as Lua on the capability seam in
      [ADR-0008](adr/0008-scripting-layer.md); shipped as the
      `re-script` crate (vendored Lua 5.4, one door `editor.call`,
      trimmed stdlib, instruction-budget kill-hook) wired into the
      editor as the `re-script-stufe` plugin with `script.run`,
      `script.run_file` and the `script` panel

**Editor breadth (each item = UI panel + registry tools + plugin)**

- [x] Level editor: snapping and modular kit assembly shipped as the
      `re-level` stage-1 plugin — `level.*` tools (snap grid, undo-safe
      transform set/nudge, duplicate and array with yaw step, delete
      with component snapshot) plus a `level` panel; spatial selection
      arrived as `level.pick` / `level.pick.rect` (ray vs axis-aligned
      `PickBox` shells, CPU kernel — shells are assignable through the
      general `ecs.entity.set` door); click-through mouse picking and a
      move gizmo now live in the viewport itself: the window mirrors its
      flight camera into the shared editor state each tick (agent camera
      moves win), a plain click throws the same `level.pick` ray as the
      console, and dragging a colored axis arm commits `level.gizmo.drag`
      — one undo entry, grid-snapped, the CPU kernel shared to the bit
- [x] Rotate and scale gizmos: three projected rings turn (right-hand
      angle from two pixel rays, `winkel_um_achse`) and the arms grow
      (`faktor_entlang_achse`, the axis-plane quotient) — committed as
      `level.gizmo.rotate` (snap to the rotation grid) and
      `level.gizmo.scale` (factor snapped to 0.05, clamped to
      [0.01..100], lever-scaling positions around the anchor), each
      drag one undo entry through the same command; the window cycles
      gizmo kinds with G and previews the slide/turn/scale live
- [x] Terrain editor (first slice): the `terrain` panel and `terrain.*`
      tools author a heightfield over the XZ plane — undo-safe new, fill,
      brush and flatten edits, a deterministic CPU value-noise kernel
      (fixed hash, smootherstep blend, fBm octaves: equal seeds give
      equal landscapes, the PCG promise), a height query, lossless
      save/load and a panel minimap of the relief
- [x] Landscape paint & scatter: paint layers carry a color plus a
      per-support-point density, a square-falloff brush edits them
      undo-safely and the blend preview mixes visible layers on a white
      ground with `c + (farbe - c) * dichte` — the material editor's
      own mix formula; PCG-style scatter rules (height band, slope
      cap, per-rule seed, scale jitter) rejection-sample deterministic
      placement sets over the bilinear height field
- [x] Landscape meshing: the window mirrors the terrain document as a
      viewport mesh — `gelaende_mesh` triangulates the relief (two
      triangles per cell, central-difference normals, texel-center UVs),
      `gelaende_textur` bakes the blended paint layers into an sRGB
      color sheet the mesh samples, and `streu_buendel` gathers
      scattered points into one leaf mesh per rule; `terrain.mesh`
      reports the very counts the renderer draws and an FNV document
      stamp rebuilds the mirror only when something visible changes
- [x] Material editor: the `material` panel and `material.*` tools edit
      a node graph (color/number constants, multiply, mix with linked or
      constant inputs, four PBR-ish channel outputs) with undo-safe
      edits; a deterministic CPU interpreter evaluates it with honest
      cycle and type errors, and a code generator compiles it to a
      byte-stable WGSL variant — the generated program mirrors the
      interpreter's formulas, not WGSL's `mix`
- [x] Material binding: the viewport renderer now draws compiled
      graphs — the backend splices the document's WGSL program
      between shader markers and caches pipeline variants per program
      stamp; while a graph is bound every lit mesh batch rides it
      (sprites keep the unlit route), an empty or invalid document
      unbinds, and unbound rendering stays bit-identical to the base
      pipeline
- [x] Material texture inputs: a `textur` graph node taps the batch's
      bound albedo at the surface uv (white when the batch carries no
      texture) and a `kanal` node taps out one component as a number;
      the CPU kernel mirrors the sampler rule — linear filtering on
      mip 0, tiling wrap across the seam (repeat, mip blend and
      anisotropy stay hardware since M16 box 5), sRGB-decoded —
      through a sample template, honestly refusing to evaluate a
      texture node without one
- [x] Sequencer: camera, animation, effect and property tracks shipped
      as the `re-seq` stage-1 plugin — `seq.*` tools edit tracks and
      keys (undo-safe) by hand or from a compact text recipe, a CPU
      kernel samples linear values and step switches, and `seq.apply`
      drives the editor camera, the animation doc, entity transforms
      and the VFX preview; audio tracks landed as step switches
      (`ereignis <name> an|aus`) that start and stop live `re-audio`
      events on the shared editor mixer
- [x] VFX editor over `re-vfx` graphs — the `vfx` panel docks in the
      new `vfx` preset: node boxes with links as elbow runs, add/
      validate/play/stop/save buttons, fixed-step preview loop; every
      action is a `vfx.*` capability (agent & MCP share the path),
      documents round-trip loss-free through the workspace sandbox
- [x] Audio editor over `re-audio` events — the `audio` panel and
      `audio.*` tools (buses, undo-safe sound events, deterministic
      sine/sweep/noise synthesis, offline mix with peak/RMS stats, live
      playback on a virtual clock, WAV export) shipped
- [x] Navigation tools: the `nav` panel and `nav.*` tools author a
      walkability grid over the XZ plane — undo-safe block/unblock
      rects, world collision shells as obstacles (`nav.build.world`),
      and a deterministic A* kernel (integer costs, no corner cuts,
      line-of-sight smoothing) with lossless save/load; path
      following landed as the behavior world hook — `behavior.tick`
      walks a bound entity along the planned grid routes
- [x] Navmesh baking (rest): 3D obstacle volumes (AABBs whose XZ
      footprint blocks only when it cuts the walker's [0, walk height]
      band) and jump links (extra A* edges over walls, integer cost 14
      per Chebyshev cell so the octile heuristic stays admissible) now
      sit on top of the 2D walkability grid — manual block list stays a
      separate layer so editing never bakes foreign blockers in, and
      old nav files load unchanged through serde defaults
- [x] Behavior graph editor: `behavior.*` tools and the `behavior` panel
      author finite state machines (states, entry actions, guarded
      transitions, a named numeric blackboard) as a document over the
      `re-plugin` seam — undo-safe edits plus a deterministic CPU
      simulator (`reset`/`step`/`run`, no history for playback); the
      world hook (`behavior.bind`/`go`/`tick`) now walks a real entity
      along the navigation grid, and a state can steer it through the
      `ziel_x`/`ziel_z` blackboard — driving gameplay logic remains open
- [x] Profiler & frame debugger reading the render/GPU telemetry: the
      CPU side ships (`prof.*` — rolling frame-time ring, named
      sections, a live panel, main-loop instrumentation; runtime
      telemetry, never history); on the GPU side the scene pass and
      the UI overlay now carry wgpu timestamp queries — resolved
      ticks travel to `prof.section` as `gpu:szene`/`gpu:overlay`
      one frame behind, and drivers without `TIMESTAMP_QUERY` stay
      honestly silent (bit-identical rendering, no queries issued)

**AI content pipelines (providers behind traits, results baked as
normal assets — the simulation core stays deterministic)**

- [x] AI sound: prompt-driven SFX and music generation wired into the
      sound-event system — `audio.ai.generate`/`audio.ai.music` ask the
      one provider for a strict JSON synth patch (same bounds as
      `audio.event.add`), accepted as undo-safe events; the assistant
      and the panel's KI row go through these very doors, and existing
      sequencer audio keys place them on the timeline
- [x] AI voices: runtime NPC dialogue via LLM providers with budget &
      safety layer, TTS for delivery, lip-sync baked to animation —
      shipped as the `re-voice-editor` plugin on one kernel seam
      (offline reference core; opt-in http endpoint
      `/v1/audio/speech` over the agent's own std-only transport):
      doors `voice.kernel`, `voice.config`, `voice.say` (material
      streams through the M8 `VoiceStream` mixer rail), `voice.lipsync`
      (energy curve, bakes to JSON), `voice.bake` (mouth rotations
      straight into animation clip channels) and `voice.dialogue`
      (model writes the line behind a JSON contract, control chars
      filtered, character budget); recording-to-recording conversion
      lands at `StimmKern::wandle` through the door `voice.convert` —
      both cores honestly refuse until a converter endpoint is set)
- [x] Sound on the device: real listening behind the opt-in feature
      `sound` (cpal's `device` backend in `re-audio`) — doors
      `audio.geraet.an`/`audio.geraet.aus`, and `audio.tick` reports the
      hearing status; the windowed loop ticks the audio clock per frame
      so playback truly sounds in the editor. The device lives on its
      own audio thread (cpal's stream is deliberately `!Send`) and the
      mixer is shared behind one lock: mouse, agent and speaker hear
      one truth. Without the feature or device the clear refusal stays
      and the silent proof path remains untouched.
- [x] Assistant in the editor: `agent.run` drives the in-process agent
      loop over a std-only HTTP transport (Ollama and any
      OpenAI-compatible endpoint, including llama.cpp's server; TLS
      and streaming are honestly refused, Anthropic awaits its
      transport) — tools execute through the very registry the MCP
      export serves, under the Box AF budget, with an approval hook
      that blocks every tool call unless the run is approved
- [x] Central settings windows: exactly two — one for the engine
      (generic fields persisted in an engine file, plus the one provider
      setting; boot order: file, then environment override) and one for
      the project (fields that travel inside the `.wbproj` and mark it
      dirty). Every knob is a registry door — `engine.cfg.*`,
      `project.cfg.*`, `settings.window` — shared by mouse, console, MCP
      and agent; the windows are overlays that appear only when a door
      opens them
- [x] Voice operation: the microphone box `re-mikro-editor` landed
      (cpal capture on its own mic thread, doors always registered and
      honestly refusing without the `sound` feature) — device listing,
      capture start/stop, WAV into the workspace; `mikro.hear`
      transcribes the recording (or any workspace WAV, so it runs even
      without a microphone) over the provider endpoint
      `/v1/audio/transcriptions` and delivers the text into the very
      tool registry the assistant uses — place, build and edit objects
      by speaking; a converter endpoint for `voice.convert` and a
      wake-word loop stay as follow-ups
- [x] Generation telemetry: every registry call and provider round is
      timed and booked in one per-run ledger; `telemetry.get/reset/
      policy` report, reset and cap it — over-budget calls are refused
      before they run, and the telemetry doors themselves stay
      budget-free so an exhausted run can still audit and reset itself

## M12 — Procedural worlds (runtime + editor) ✅

*Rising World and Minecraft proved that players accept a generated
world as the game itself. The engine's deterministic headless core
(`re-world`) is built for exactly this — with one design rule from the
product owner: **the authored description is the input, the seed is
derived from it** (a hash of the parameter document), never the other
way around. No seed lottery.*

- [x] Description-first generation: the author defines intent — biome
      maps as control bitmaps (reserved `karten` root key, validated
      with honest caps), density recipes („this biome value plants at
      factor X, elsewhere Y“), feature rules („river from the
      mountains to the southern sea" — as a flowing spline under M14,
      not a cell path). The seed is *derived*: deterministic hash of
      the canonical parameter document, so the world ID is a content
      address. Variations = hashed counter suffix („ten more like
      this“). Per-layer hash namespaces keep tweaking stable: editing
      one section re-rolls only that layer's random stream, the rest
      of the world stays identical. Targeted edits work like
      inpainting in image generation: the control bitmaps are the
      mask — a layer referencing a map (`karte`, blend margin `marge`,
      `dichte_rezete`/`sonst_faktor`) hangs its chunk seed on a stamp
      of the map region its chunk reads, so painting one cell re-rolls
      exactly the chunks whose seed reads that cell (plus margin) and
      leaves every other chunk seed-identical — `pcg.inpaint` proves
      it in a window of chunk seeds, `pcg.karte`/`pcg.wert` report a
      map and sample it at world coordinates, and the map-less golden
      stamp pins that seed derivation without maps is byte-identical
      to before. The spline feature rules themselves land under M14
- [x] Deterministic generator core: noise fields and rule evaluation
      on the derived streams — reproducible across platforms, so
      multiplayer syncs the description (or its hash) instead of
      geometry (`pcg.feld` samples the shared terrain noise core at
      world coordinates on a layer's derived seed; `pcg.chip` runs a
      density rule as budgeted rejection sampling on the layer
      stream, namespace per chunk so neighbours never disturb each
      other, points quantised to quarter-millimetres plus a content
      stamp — same description, same stamp on every machine; pure
      IEEE arithmetic, no transcendentals, door parity proven)
- [x] Runtime chunk generation: the streamer treats generated cells
      like file-backed ones (same `CellSource` trait) — infinite
      terrain under the existing budget, tier and HLOD rules
      (`pcg.zelle` reports one generated clipmap cell: coarse levels
      merge their sub-chapters deterministically, a base cell reports
      exactly the points of `pcg.chip` — proven word-identical — and
      the painted-cell inpainting
      guarantee carries over — a cell only re-rolls when a map edit
      touches the region it reads; `pcg.stream` walks clipmap +
      streamer frame by frame and proves with its repeat leg
      (`wiederholung_gleich`) that one description yields one event
      sequence — loads, evictions and LRU victim order included)
- [x] PCG graphs as ECS schedules: generator node chains (`graphen`
      root key — scatter, biome rules, WFC-style tile assembly) that
      the kernel compiles into a real `re_ecs::Schedule`: one system
      per node, fixed insertion order, `pcg.graph` authors and proves
      the build (`eingang` may only name earlier nodes — cycles are
      unconstructable), `pcg.erzeuge` drives one chapter; a bare
      scatter graph reports exactly the points and stamp of
      `pcg.chip` (proven word-identical), biome nodes filter and name
      by map cell, tile nodes collapse without backtracking and
      report contradictions honestly; the repeat leg
      (`wiederholung_gleich`) proves one description yields one
      result — the same schedule runs in-game and behind the registry
      door (double addressability: every generator is a tool)
- [x] Generate → author: hand edits persist as deltas over the
      generated base (reserved `uebermalt` root key — per layer, in
      world coordinates: name a point to plant, delete by radius);
      the kernel merges at exactly one seam, behind `pcg.chip`, so
      streamer cells and scatter graphs inherit every edit while all
      seeds rest (hand edits never re-roll the generated world —
      proven: an empty edit list reports word-identically to the bare
      document and the map-less golden stamp is untouched). `pcg.ueber`
      authors and reports (replace list, append one, undo by index —
      one validator for door and kernel alike, stores nothing itself,
      answers `dokument_neu` plus an immediate look at the affected
      chapter); `pcg.backe` freezes a chapter window into static cells
      named by the FileStore convention (`l0_x.._y..bin`) and holds
      every cell against the same trip through the streamer seam
      (`stromgleich`): baked == streamed, hand edits included, byte
      totals honestly counted

## M14 — Water: rivers, ocean, storms ✅

*Completed 2026-12-13 with box 5d (the weather bridge). Honest
remainder, registered as follow-up boxes at the end of this section:
the M12 weather map as world description and the M8 spray/wetness
feeds. (The map→ship drift chain landed 2026-12-23 as the
`meer.wetter_drift` door; the weather map as world description
closed 2026-12-26 with its second strike — multi-layer atlases and
card authority.)*

*Work order: playable content comes first, so the engine can be explored early. (The former closer M13 was withdrawn 2026-12-09 — see its entry.)*

*A separate milestone on purpose: water touches world generation
(M12), rendering, VFX and physics at once — it lands as its own
stack once the media basics are through. Plan details:
[rendering.md](rendering.md) section 7.*

- [x] River splines as world features: authored centrelines
      (Catmull-Rom, arc-length resampled, per-node width/depth/flow),
      cell grid as pure streaming index; continuous terrain carving
      by exact distance to the curve — flow around any bend, no 90°
      stair-stepping; water ribbon geometry with flow-direction UV;
      deterministic under M12's description-first rule (curve
      parameters are authoring input, seed derives from them)
- [x] FFT ocean (Phillips/Tessendorf): scrolling spectral patch
      around the camera in the clipmap streamer, height + normals via
      inverse transform; storms as a parameter set (wind, significant
      wave height `Hs`) — high swell when the weather turns bad
      (landed 2026-12-12 as M14's sea boxes, with an honest limit: the
      shown sheet is a fixed 200 m tile around the world origin, not a
      camera-chasing clipmap patch yet — the `meer.*` doors carry
      field, normals, storm set, sampler and mesh, `--meer` binds it
      into the streamed picture opt-in, and the device mirror keeps
      parity tap for tap; the breaking box landed its whitecap half
      and its shore-break half as a data box, solver coupling landed
      with the physics tier (`schwimmen.*`), weather maps stay open
      in this milestone)
- [x] Breaking waves: whitecaps from the displacement-Jacobian trace
      (crest fold ⇒ foam), shore break via a shallow-water
      heightfield/flow solver on a coarse local coastal map
      (whitecap half landed 2026-12-12: the Jacobian trace of the
      Tessendorf displacement fields folds crests into a foam sheet
      on the same scrolling tile — doors `meer.brecher`, `meer.schaum`
      (on-grid proof) and `meer.schaumnetz`; the f32 foam sampler runs
      through the same device kernel as the height, parity tap for
      tap, and `--meer-schaum` rides the net into the picture as its
      own white mesh, opt-in; the shore-break half landed as a data
      box 2026-12-12: a linear long-wave solver on a staggered grid
      with a ramp-beach bed and CFL refusal (`meer.flachwasser`), the
      resting coast mask (`meer.kueste`) and the breaking ledger —
      read criterion depth < 0.78·crest, first breaker provably
      satisfying it (`meer.brandung`) — no feedback, no picture (the
      terrain-linked coastline rides with M25); the feed halves —
      spray + foam into the M8 particle path, wetness into materials
      — are split out as the follow-up box at the end of this
      section)
- [x] Two-tier physics coupling: on open-ocean FFT water bodies only
      read (buoyancy from submersion, drift from the flow field);
      where the shallow-water/river solver runs, displacement-capable
      bodies write source terms — a ship's hull drives a bow wave
      and wake that reaches and breaks at the bank, a wading person
      only makes small ripples that dissipate; source energy capped,
      the low tier keeps the read-only downgrade path (Gerstner without
      FFT, no solver) (landed 2026-12-12 as the `schwimmen.*` doors:
      the read tier floats bodies on the FFT tile with a linear draft
      law and wind drift, never writing back to the spectral field;
      the coupling tier feeds capped displacement (0.5 m³/step, capped
      facet take-along) into the 5b shallow-water sheet — the bow wave
      reaches the shore with tenfold the wading ripple's amplitude
      (measured as `ufer_max`, because arrival time alone would be
      credited even to the calm sheet's own initial settling), and a
      splash splits its fall energy under a 2 kJ source cap with the
      remainder counted as spray; no solver means refusal: the sea
      stays rigid instead of faking a plash; honest limits: the low
      tier rides the FFT tile — the analytic Gerstner-without-FFT
      downgrade is not yet drafted, and breaking a ship wave at the
      bank is proven as amplitude at the shore rows, its breaker-ledger
      event rides with M25's terrain-linked coastline)
- [x] Weather integration and registry tools: M12 weather maps drive
      the storm parameter set; authoring a curve, carving a bank,
      setting a storm are registry tools for humans and agents (M11
      double addressability) (the bridge landed 2026-12-13 as the
      `meer.wetter*` doors: a deterministic synthetic weather map —
      two-octave value-noise pressure, seeded, drifting in −x — whose
      geostrophic short-form wind drives the existing storm solver in
      closed form; `meer.wetterkarte` reports pressure, wind, target
      `Hs` and the storm set at one world spot, `meer.wetter_koppel`
      runs the parameter history with a strictly monotone strength law
      (calibrated at the reference wind, like `meer.sturm`), and
      `meer.wetter_sturm` authors a Gaussian low whose amplitude
      solves the gradient chain against the ambient wind in closed
      form (quadratic root, no iteration); the box stays open because
      no M12 weather map exists yet — the two follow-up boxes below
      carry what the bridge deliberately did not fake. *Closed
      2026-12-26 with the second strike of the weather-map box:
      the M12 weather map exists — the `welt` block reads the
      climate from the world document's feature rules and card
      authority, and the whole bridge rides on it; the curve
      (`wasser.kurve`), bank (`wasser.carve`) and storm
      (`meer.sturm`, `meer.wetter_sturm`) goods sit as doors in the
      registry and the API browser addresses them for humans. The
      spray/wetness feeding travels as its own follow-up box.)
- [x] Weather map as world description (M12 extension): regional
      weather atlases derived from the world-gen feature rules feed
      the `meer.wetter*` bridge, so climate and storms read from the
      generated world instead of a seeded synth (registered 2026-12-13
      at the 5d landing, DAUER duty; *first strike landed 2026-12-23:*
      the optional `welt` block on the card frame —
      `meer.wetterkarte`/`_koppel`/`_sturm`/`_drift` read the climate
      from the world-gen's feature field (the very `pcg::feld` whose
      keim `schicht_keim` rolls from the world document; default layer
      "gelaende"), the drifting synth rides on top at weight `ruhe`,
      and at `ruhe` 0 the field stands world-fixed; a golden pin,
      parity against a hand readout of the same rule, and a
      two-worlds test guard the atlas. *Second strike landed
      2026-12-26:* the atlas is multi-layer — `welt.schichten` lists
      1..=8 rules with own keim, okaven and climate weight (negative
      weights flip the layer into a high) — and the real M12 card
      rules have authority: where a layer's rule references a
      Steuerkarte, its cell value rules inside the card's extent
      (normalized onto the field band, the card's own value range by
      default, `norm` overrides; the very nearest-cell readout the
      streusaat density recipe uses), while the noise field continues
      outside; `karte_herrscht: false` opts out and the legacy
      single-layer form stays bit-identical — list entry and legacy
      form answer the same JSON. The new public `pcg::KartenLeser`
      keeps card-form authority inside pcg; a multi-layer golden
      stamp, the legacy-form parity gate and card authority,
      normalization, flat-card and opt-out tests guard the strike.
      The spray/wetness feeding from 5b/5c data stays registered as
      the follow-up box.)
- [x] Map→ship drift chain: `see_schwimmen` with time-varying wind —
      the weather history steers the read tier per interval, which
      needs per-interval tile re-baking (registered 2026-12-13 at the
      5d landing, *landed 2026-12-23:* the `meer.wetter_drift` door in
      `re-editor::wetter` — `karte_schiff_kette` reads the wind at the
      ship's position from the map every `intervall` steps (low cell
      included), derives the read tier through the closed-form storm
      kernel and re-bakes the tile; a golden stamp, a twin gate and
      stage parity against the direct map reading guard the chain.
      Since the same strike the ship sails on the wind itself: the
      `segl` block (course, sail area, displacement) drives through
      the sail polar `segel_kraft` — apparent wind, no-go zone,
      beam-reach peak, reefing in the sea state — with a keel (lateral
      speed through the water is killed) and quadratic water drag;
      the door reports logbook numbers (`fahrt_stempel`,
      `mittlere_fahrt`, heeling) and a golden stamp plus kernel parity
      guard the sailing chain too. And since 2026-12-23 the `autosteur`
      block (waypoint, steering rate, proximity) makes the course a
      state: `kreuz_soll` picks the heading per tick — direct when the
      waypoint bears away, a 45° close-hauled reach inside the no-go
      sector, held with a tack margin — so the ship beats to windward
      in legs, and the door reports `wenden`, `kurs_stempel`,
      `ende_kurs`, `end_distanz` and `ziel_erreicht`. And since the same
       strike the wind itself changes: the `wind_wechsel` block (turn rate
       capped at +/-0.02 rad/s = 69 deg/min pinned to the world clock,
       ground share, boundary height, veering) slowly rotates the wind
       read - slow enough for a sailor to react - and stretches a ground
       layer under the height (`WindWechsel`, root-blend mixing, house
       sine); both chains feed it ahead of sea state, current and polar,
       the door echoes `dreh_summe`, and the pure anemometer door
       `meer.wetter_wind` reports wind, angle, factor and the height
       table before any chain runs)
- [x] Follow-up (registered 2026-12-13 when M14 closed, rides with
      M8): spray & wetness feeds — the crest fold hands particles to
      the M8 effect path and `schwimmen.naesse` wetness drives
      material response; the reading door stands, the consumer side
      in particles and materials is what remains
      *(both feeds landed 2026-12-25: `re-editor::gischt` hangs the
      consumer seam `gischt.*` on the registry — `gischt.stoss`
      drops the body through the untouched `schwimmen::aufschlag`
      core and hands the spray count it reports to a live `re_vfx`
      world (chain Emit→Gravity→Drag, bursts stack in the plugin's
      collection, `gischt.rollt` ages them, `gischt.stand` keeps the
      book), and `gischt.wirkung` leads the reading door's wetness
      through the very `re_render::benetzt` core behind
      `meer.befeuchtung`; parity gate: bit-identical report at the
      same wetness, a dry body stays bit-exact untouched (6 gates in
      `gischt.rs`; producer doors and gold stamps untouched).
      The material effect still ends at the door (scene shading
      hangs on viewport water).
      Since 2026-12-26 the scene matte (`felsfeuchte`) taps the body
      too: `felsfeuchte::abstreifen` lifts the cells inside a body's
      drip shadow by the wetness the untouched
      `schwimmen::benetzung` core reports — bit-identical parity, a
      dry body leaves the matte bit-exact untouched (5 gates in
      `tests/felsfeuchte.rs`; gold stamps untouched).
      Also since 2026-12-26 the foam value is scattered: the new
      `gischt.schaum` door reads the same `benetzung` core as
      `gischt.wirkung` and drops `floor(schaum · körner)` grains into
      the very same `re_vfx` world (Emit→Gravity→Drag, foam preset),
      `gischt.stand` now keeps a foam book too; a foam-free spot
      writes no burst, the budget cap reports `ueberlauf` honestly,
      and twin fresh worlds stay bit-identical (6 gates in
      `gischt.rs`; registry 361 → 362, gold stamps untouched).
      Since 2026-12-26 the picture path picks the charge up: the
      shared Gischt collection is now a handle on `EditorContext`
      (`ctx.gischt`, the same cell the doors fill — the `prof`/
      `scheibe` pattern), and `gischt::tafeln` folds the live charge
      into camera-facing billboard batches (one quad per particle,
      `re_render::billboard_matrix`, yaw-only) that both the headless
      and window frame assemblers append — a foam burst shows up as
      foam puffs. No new door (registry stays 362); an empty world
      (every gold stamp, no Gischt door in its shot) adds zero
      batches, so all four pins stay bit-identical (4 gates in
      `gischt.rs::bildpfad`; gold stamps and budget re-verified).
      Sole honest leftover: scene shading of wet surfaces on the
      live viewport water, which hangs on the sea standing in the
      view*)
- [x] Cloud deformation by wind (cloud box, registered 2026-12-23):
      wind direction and strength shape the cloud deck — the shell
      drags with the world clock, fresh gales roll it crosswind into
      streets and tear holes into the deck, a vortex core winds it
      into a spiral-arm cyclone with a bare eye, and past a hard
      twist a tornado funnel stands in the core *(first strike landed
      2026-12-23: the kernel `re_render::wolkenform` — vortex shear
      without sine (`+ - * / sqrt`, differential rotation plus radial
      inflow), drift, stretching in the wind frame, a crosswind
      squeezed tear-field, eye and funnel as apertures of the
      coverage; the WGSL mirror `wolkenform.wgsl`
      (`re_wgpu::WolkenformGpu`) holds tap parity — bit-exact where
      the fractions are identities, ulps otherwise (gate
      `re-wgpu/tests/wolkenform.rs`); the door `meer.wetter_wolken`
      reports field point, swirl, apertures, coverage plus the
      core-crossing table and `raster_stempel`, and the ride golden
      stamp `c0cfc8bcaef850ef` nails the scene down; second strike
      landed 2026-12-26: the scene as consumer —
      `FroxelGrid::inject_with_cloud_wind` knows the wind, the cloud
      branch of `cs_froxel` mirrors the deformation tap-for-tap
      (`wolken_dichte_wind`, `FogUni`'s `wind_*` words), and
      `DeferredFroxel.wind` orders it; the gate
      `re-wgpu/tests/wolkenwind.rs` proves storm, drift clock, the
      warden's stillness (bit-identical to the windless track) and
      the sleeping branch without an ordered shell)*

## M15 — Cutscenes & Intros ✅

*The M7 concept ([cinema](cinema.md)) becomes its own milestone at
the product owner's request (December 2026): whole sequences and game
intros, built and played inside the game — no external video editor.
The basis is delivered and stays credited under M11: the sequencer
already drives camera, animation, effect and property tracks through
registry doors. What M15 adds is the library, the runtime player and
the director's chair.*

- [x] Sequence as a project asset: named multi-track documents
      (intro, chapter, outro) stored beside the scene as
      `sequenzen/<name>.seq.json` — `seq.lib.list/new/open/save/
      rename/duplicate/delete` grow the sequencer's single document
      into a library; saves are atomic, names pass a filename gate,
      and every step follows the workspace rules
- [x] Management panel: the sequencer's library rows — every stored
      sequence a click target (open), plus Neu/Öffnen/Sichern/Löschen
      and Umbenennen/Duplizieren of the active one — every step a
      registry door, mouse and agent through the same one
- [x] Runtime player: `cutscene.play/stop/skip/status` on the shared
      capability registry — camera blends, input takeover and UI
      hiding are the player's duty, not a per-call script
- [x] Clock-coupled triggers: audio cues and VFX events fire on the
      sequence's own clock in the game, not only in the editor
- [x] Action & signal track: the gameplay hooks — a track type whose
      keys hand a named signal (spawn a unit, offer a dialog choice,
      fire a level event) to the game as the playhead crosses them,
      on the same cue window audio and effect keys already use; the
      cinema concept's "signals to gameplay" become a door-visible
      track ([docs/cinema.md](cinema.md))
      (`signal` track kind, `sende <name>` in the recipe grammar, an
      optional `daten` payload rides along untouched; crossed keys
      land in one signal box that `signal.poll` reports-and-clears
      and `signal.peek` counts without consuming — scrub and skip
      stay level, edges only fire while playing, and a fresh play
      starts with an empty box)
- [x] Intros and the boot flow: a project can designate an intro
      sequence that plays at start — with a skip key and a clean
      handoff into gameplay
- [x] Text → cutscene (moved here from M11): one sentence becomes
      storyboard, shot list, camera keys, blocking and edits on the
      sequencer; reviewable, re-editable by hand, renderable via the
      path-tracing bake — riding on box AG's assistant transport
      (`seq.ai.direct` — the assistant writes storyboard + recipe as
      one JSON, the same parser that gates `seq.from_text` validates
      it, the edit lands undo-safe in the active document, and the
      panel's Regie row clicks that one door; the bake itself is the
      next box)
- [x] Frame bake: any sequence rendered deterministically through
      `re-offline` — same document, same frames on every machine
      (`re_editor::bake::frames` is the one kernel: the `seq.bake`
      door bakes the active sequence into the workspace, the
      `re-offline frames --dok` command bakes a file — both through
      the CPU reference core over the ground hall, caps guarded
      before the first pixel, a location-neutral manifest beside the
      frames; reruns are byte-identical, proven in the suite)

## M13 — Device profiles & auto-downgrade 🚫 withdrawn

*Withdrawn 2026-12-09 by the product owner
([ADR-0005 amendment](adr/0005-primary-target-desktop.md)). The engine
designs, gates and ships for the desktop tier only; the Raspberry Pi
test case — an MMO client that also runs on Pi hardware — is out of
scope. Weak hardware, if it is served at all, becomes a separate
future product, not a downgrade tier of this engine. The desktop VRAM
budgeting stays where it always lived (M6, [vram.md](vram.md)); the
shipped fallback assets (the FSR1 upscaler, the ETC2/ASTC/Basis
decoders, the downlevel path) remain in the tree as web/mobile
fallback — without a profile checker, a downgrade tool chain or a Pi
proof loop. The number M13 stays reserved: if a device-tier project
ever returns, this is its home.*

## Wiki — documentation in three layers 🟡

- [x] rustdoc on GitHub Pages, rebuilt on every push (`.github/workflows/docs.yml`)
- [x] User handbook EN/DE as mdBook (`docs/handbook/{en,de}`)
- [x] Capability matrix EN/DE (`docs/capability-matrix{,.de}.md`) —
      the 2026-12-10 census of what a shipped game carries and what
      RE already has, honest marks plus retrofit proposals
- [ ] API browser inside the editor (`cargo rustdoc --output-format
      json` feeding the same registry idea as the agent capabilities)
      *(strike landed 2026-12-25: `re-editor::api` (plugin "re-api",
      seam `api.`) carries the catalog — four doors (`api.laden`,
      `api.suche`, `api.blatt`, `api.leeren`) read rustdoc JSON
      dumps from disk into `BTreeMap`-sorted entries, so the same
      files into a fresh world report bit-identical (5 gates in
      `api.rs`); the loader tolerates schema drift (kind as word or
      object, `begin_line` or `line`, three crate-name homes) and a
      file without an `index` object is honestly refused. The dump
      itself is a nightly product, so the docs workflow grew a
      `rustdoc-json` artifact job. Second strike landed 2026-12-26:
      the browser panel joined — `ApiPlugin::register` adds a
      `PanelSpec` "api" whose capabilities are the four doors, the
      ue5 preset docks it as a tab, and it hides by default so the
      idle pin does not move. The panel knows nothing itself: a
      path field feeds `api.laden`, a live filter runs `api.suche`
      (empty text now honestly matches all), rows select through
      the hit list, and the sheet shows `api.blatt` with a greedy
      word-wrap — field texts plus the (crate, id) selection are
      all it stores (test `api_browser_ladt_filtert_und_blattert`).
      Honest leftover: the artifact job rides its first push
      unverified, and nothing feeds the dump to the agent
      automatically — the path arrives by hand)*

## Signature feature — seamless perspective switch 🟡

*The engine's reason to exist: strategy overview ↔ unit first-person
with no loading screen, and the same world underneath a shooter or an
MMO. The RTS is the first test project; shooter and MMO follow.*

- [x] Data side of the flight: tiers + streaming + pooling never
      interrupt (M3a/M3b)
- [x] Real file IO behind the same trait (M3c)
- [x] GPU handoff of the flight: triple buffering, cell residency,
      deferred release (`re-world::handoff`, `re-wgpu`)
- [x] Far-field HLOD at the clipmap rim (M3d)
- [x] IO telemetry & adaptive tier rules (`re-world::telemetry`)
- [x] Strategy ↔ first-person handoff mid-flight, no scene rebuild
      (`re-world::ego`)
- [x] Agent-facing world tools: streaming & scene queries on the shared
      capability registry (`re-agent::world`)
- [ ] Camera & timeline layer ([cinema](cinema.md)) — *camera layer
      landed: `weich` camera tracks ride a Catmull-Rom curve, keys
      hold `blick` (look-at point) and `fov` (crash zoom), and
      `cutscene.play` gained `bis` (a loop range) plus `schwebe`
      (blend across a jump into the middle of a sequence). The
      sequence player and `seq.apply` share one sampler with
      `seq.bake`/`re-offline frames`, so old documents stay
      byte-identical. Landed since: the interactive timeline panel as
      a dopesheet — a press grabs a key, the drag moves it through
      `anim.key.move` (the value travels with it, a crowded target
      time honestly refuses, the playhead follows), all through the
      doors. Left open: curve handles, drag-keying in the viewport
      and blend zones *between* sequences.*
- [x] First playable: RTS vertical slice exercising the full round trip
      ([rts](rts.md)) — *playable core landed: the `rts.` doors hold a
      CPU slice (nav grid, roster, selection by point/rect/ids/groups,
      A* march orders with waypoint chains, formation hold and halt,
      a deterministic tick) and the round trip itself — `rts.tauche`
      glides the camera onto a unit via `re-world::ego`,
      `rts.ueberblick` releases it back, and the same world keeps
      marching underneath (byte-identical repeat runs pinned, zero
      history writes). `rts.schau` landed the scripted showcase too:
      timestamped door calls, fixed 1/60 world step, the curtain
      falls by itself, and the editor frame loop pumps it. `rts.klick`
      landed the mouse: viewport clicks and drag-boxes pick through
      the same pixel-ray door the agent calls, a right click (or the
      same door in `modus` `"befehl"`) marches the selection, the
      digit keys are the group slots — stash and recall through
      `rts.gruppe` — and the drag draws its rubber-band over the
      viewport. Landed last: the `rts` player panel — start, stop and
      rebuild the showcase, read tick, selection, roster and event
      ring, every row through the same doors (the audit panel count
      moved 17 → 18). Combat, economy and fog stay out on purpose:
      this box proves the round trip, not the genre balance.*

## Security & stability phase — the gate before the content era ✅

*Ran 2026-12-11 → 2026-12-13 and closed as the gate before the
content era. 14 logged findings (BUG-001…BUG-014): 13 fixed, each
pinned by a regression test behind the door it touched, 1 wontfix
outside the supported matrix (BUG-005, a driver JIT crash on the
retired Pi). The sweep ran the standing checklists in
[security.md](security.md) and [bugs.md](bugs.md) — strict clippy
over the workspace plus its feature matrix (default/sound/dynamic/
wasm), unsafe/unwrap/exec inventories, decoder hardening against
lying headers — and left a standing watch aboard: the adversarial
door fuzz battery (`tueren_fuzz`: all registry doors, thousands of
hostile calls) keeps every door answering or refusing, never
panicking. One planned promise this gate did not keep, honestly
marked: the API browser inside the editor did not land with M14 —
it stays the open yellow dot on the Wiki milestone.*

- [x] Both checklists run end-to-end (per-milestone discipline) —
      inventories, fuzz, hardening sweeps, logs in both languages
- [x] Findings fixed in severity order, each fix pinned by a
      regression test behind the door it touched (BUG-001 d-hiz
      pyramid · BUG-002…007 pre-phase log · BUG-008/009 re-pack
      reader · BUG-010/011 door panics · BUG-012 audio test
      contract · BUG-013 decoder allocation gates · BUG-014 rt
      render overflow)
- [x] Findings logs current in both languages; the front-page flip
      ships with the Phase 1 close (the README names the stability
      phase beside the features)

## Werkbank — standing workshop upgrades ⬜

*Decision of the run-time survey 2026-12-10: the Pi is the parity
twin, not the build farm. Chain minutes are a doctrine cost worth
paying only where the hardware-specific proofs live. Measured that
day: the same gates run 0.4-2.5 min per job on the x86 CI runners,
45-75 min as a full local chain on the Pi.*

- [ ] CI matrix extension: the profile combos (T0..T4 feature sets)
      and the audit series move from the local Pi end-chain into
      parallel GitHub jobs — same gates, same counts, x86-proven.
      The local chain shrinks to what truly needs the Pi: ARM
      parity twin-runs, the idle-md5 proof, GPU doors on the real
      driver — *the matrix landed: `profile-tests` runs the five
      feature profiles (default/sound/dynamic/wasm/dynamic+wasm) as
      lib tests plus release builds, and `registry-audits` runs the
      eight audit profiles (with native plugin and wasm-guest
      variants) against a standing picture in
      `scripts/ci/profil-sollbild.txt` through
      `scripts/ci/profil-vergleich.py`; the sandbox guest itself moved
      into the repo as `scripts/ci/gast.wat`, so CI and chain feed the
      same module ([docs/ci](ci.md)). The numbers were measured on
      this x86 box, not copied from the retired Pi chain. Honest
      leftovers: the jobs only prove themselves on the next push; the
      workshop chain scripts still call their own out-of-repo audit
      formatter instead of the new repo scripts; and the
      release-timing plus ARM/idle/GPU proofs deliberately stay
      local.*
- [ ] Crash reporting: minidumps and a readable last-frame trail on
      the native targets — a fall that leaves evidence (gap audit
      2026-12-16) — *the trail landed: `absturz.*` carries a rolling
      64-crumb last-frame ring (the editor loop pushes one crumb per
      frame), an opt-in panic hook writes a readable fall report with
      message, location, backtrace and the trail itself, and
      `absturz.fall` rehearses the whole path without dying so CI can
      gate on it ([docs/crash](crash.md)). Honest leftovers: real
      minidumps wait on a dependency decision (breakpad-class crate,
      deliberately not added); signals (SIGSEGV/SIGABRT) stay outside
      the catchable half by doctrine; the hook is native-only; and
      shipped Ross `.rex` games report through the OS, not this
      module.*
- [ ] Perf-regression gate: the demo scenes carry a measured budget
      into every CI run, so a slow-down fails a gate instead of
      shipping — *the gate landed on its CPU half: `perflauf` walks
      four deterministic arenas (pcg noise field, relief height, nav
      A*, cutscene interpreter), each timed as a ratio against a
      calibration loop so machine speed cancels out, best-of-five,
      gated by a 3× standing limit in `scripts/ci/lauf-sollbild.txt`
      in the `perf-budgets` job ([docs/perf](perf.md)). Second
      strike landed 2026-12-26: the image half got its own gate in
      the repo — `scripts/ci/bild-tore.sh` times the four gold shots
      (best-of-three) against the very same calibration loop and
      stands on the budgets in `scripts/ci/bild-sollbild.txt`, stamp
      first and seconds second (a moved picture is a finding, not a
      number to chase); it proved both ways — green on the live
      machine, red on a doctored budget. It rides the local chain,
      not the matrix: software-rasterizer timings are no number for
      a shared runner. Honest leftover: the CPU job proves itself
      only on the next push.*
- [ ] Windows desktop as a standing CI gate: the winit path exists
      and builds — make it a second OS in the matrix — *the second OS
      landed: a `windows` job on `windows-latest` builds and tests the
      workspace on MSVC and lets the registry audit answer against the
      same standing picture — the Linux-only corners are known-gated
      (evdev pads, the `cfg(unix)` symlink test, self-skipping e2e
      suites) and no door registers per-OS
      ([docs/ci](ci.md)). Honest leftovers: written from the code's
      word, the job proves itself only on the next push, and an
      honest first red narrows its scope rather than teaching the
      picture to lie; Go services and the GPU proofs stay
      Linux-scoped.*

## Phase 2 — the content era: M16–M29 🟡

*The era of playable content: what a developer touches and a player
feels. The front page carries this set as the now-running list; the
cards below keep every sub-item. The numbers shifted by one on
2026-12-13: the former M17–M28 are now M16–M27, and the former M16
showcase closes the era as M28 — the tour is finished-house work, not
raw-build work. Working order per the author's decision of
2026-12-13: one card after the other in number order, M16 → M28, no
jumps — the earlier priority list (M26 → M25 → M27) is retired the
same day, and the cards below already stand in that order. M29 — the
online build-out — joined the era on 2026-12-16, the day of the gap
audit against Game Engine Architecture (4th ed.); M30+ now stays
reserved for the giants at the end of this roadmap.*

## M16 — The starter kit: content a developer can feel ✅

*The tool shelf is full — 17 panels, node graphs, PCG, water, VFX,
the sequencer — but a fresh boot shows an empty world. This
milestone is the first thing a visitor touches: ready content,
through the same doors the mouse and the agent share. Planned
after the security-and-bug phase; the M28 tour will run on top of
this kit instead of simulating it.*

- [x] The template kit (the Baukasten): a project names the platform
      it ships to and the world it starts with — `project.new` and
      `project.vorlage.set` record target and filling in the sheet,
      the settings window clicks the very doors the agent calls; a
      host filter on the tool board refuses off-target doors before
      they run — doors never vanish, and the audit's `profile`
      section lists each target's promise (no loaders or device
      doors on web, no loaders on consoles, microphone open
      everywhere); `vorlage.bauen` writes the target's world recipe
      (seed, world budget, sea) into the sheet, booting such a sheet
      renders exactly that world, proven twice byte-identical per
      budget while the four era stamps hold unmoved
- [x] Boot into a world: File → New Project picks a target and boots a
      small curated map into the viewport — the target's recipe in the
      sheet (seed, budget-length stretch, sea), six hand-placed engine
      primitives baked onto the relief (`project.start`, one call;
      the file menu and the agent walk through the same door) and the
      camera framing the cluster from the west rim; File → New Scene
      (`scene.neu`) empties content and recipe while name and target
      stay; the default boot stays the proven empty world — the idle
      stamp holds unmoved
- [x] Import doors for mesh, material, audio and heightmaps (raw
      16-bit and greyscale in, engine JSON out and back) —
      `terrain.raw.lade` stamps u16-LE raw grids and greyscale images
      into the terrain document (nearest-neighbour decimation, pure
      integer steps; rejected calls leave the document untouched) and
      `terrain.raw.schreibe` writes them back, raw → document → raw
      byte-identical; `audio.sample.lade` decodes WAV (16-bit PCM or
      32-bit float) into a live mixer cell; `material.export` and
      `material.import` round-trip one library material as engine
      JSON with file-stamp dedup; meshes ride the box-2 `asset.lade`
      door — parity proof per door, mouse == agent: terrain, audio
      and settings window rows call these same doors, like everything
      else here; audited 266 tools / 17 panels / zero problems while
      the four era stamps and the 9-target matrix hold unmoved
- [x] Scene inputs for the node graph: position, height, slope and
      uv input nodes plus a soft band/step node — height and slope
      tap a relief sheet that the window bakes from the world's
      relief function and binds as an R32Float texture; CPU
      interpreter and GPU fragment read it through one bit-identical
      integer rule (nearest texel, edge-clamped, no filtering — the
      GPU proof test pins it against linear filtering), without a
      sheet the CPU refuses honestly; the band's softstep is
      expanded f32, formula-equal in both worlds — the precondition
      for height zones (grass, rock, snow by altitude), wet stone
      near water and triplanar rock
- [x] Terrain shading graduates from painted vertex colours to
      textured splats driven by the scene inputs above — the splat
      foundation landed with M16 box 6 (`kachelung`, `schicht`,
      `bind_splats`), and the curated grass and rock cards with the
      ground draft followed; the viewport now defaults to the
      curated ground graph (M16 box 7): a second material program
      slot bound to batches flagged `terrain`, masking the two
      splat layers by the surface's own inclination (new `neigung`
      scene input — `1 − |n · up|`), switchable per terrain doc via
      `terrain.splat`; the proof run showed the headless stamps
      never contained a terrain doc, so no stamp moved — pinned
      openly by the guard rather than re-pinned on suspicion
- [x] The material library: five curated drafts (wood, metal, wet
      stone on tiled albedo cards, glass as a pure graph material,
      water tapping its caustics card as emissive glow) forged
      through the material doors themselves, on the scene inputs
      above; cards, JSON drafts, swatches and 2x2 tiling controls
      persist in `.share/references/materialbib`
- [x] Anisotropic filtering on the samplers — ground stays legible
      at grazing angles instead of blurring to milk glass (author's
      ask 2026-12-10: not now, with the materials era; the material
      path got its anisotropic tiling sampler with M16 box 5). Box 8
      proves the promise holds: a grazing-strip suite (three GPU
      gates) keeps full red↔white contrast just under the horizon,
      where isotropic mip stepping must average the strips to mush,
      on both the material and the terrain route; `anisotropie_stufe()`
      reports which level really applies (8 with the adapter's
      anisotropic filtering, 1 when wgpu-core clamps back — honest
      limit, no driver cheating). Documented boundaries: sea and
      foam are pure procedural, no texture and no sampler, so AF has
      nothing to act on there; the base pipeline stays pinned to
      mip 0 for CPU parity. The old worry "it moves the idle md5"
      is refuted by the proof run: idle is a pure CPU raster and no
      stamp run builds a textured batch — all four golds stayed
      byte-identical
- [x] The prop kit: primitives and composition, no modelling
      externals needed — two doors carry the kit: `scene.grundform`
      builds any of the nine primitives (box, sphere, cylinder, cone,
      capsule, torus, plane, rect, circle — aliases cube/rectangle/
      disc included), drops the mesh into the library and rides the
      very spawn machine of `scene.spawn` (same ground rule:
      auf_boden, vater, bewegung, material check); `netz.kompose` welds a prop
      from parts — per-part transforms baked into the vertices, then
      merged into one new library mesh. Documented boundary: the
      merge keeps geometry and recomputes normals; uv and per-part
      materials fall away — one prop wears one material at spawn.
      Mouse parity: the settings window's „Grundformen" row clicks
      the same door as the agent calls it; every rejected call left
      no orphan mesh behind (fingerprint-proved). Audit moved
      267 → 269 tools / 17 panels / zero problems.
- [x] The fresh front page: fired once the security phase came
      through — the README now keeps just what lives: the running
      and upcoming milestones AND a Stability section naming the
      phase's guards (door fuzz, registry-audit CI gate, golden
      stamps, strict clippy/rustdoc), so visitors see the project
      guards stability, not only adds features; the finished
      history moved here — the v0.3.0 roll-call, the security
      record and the M13 withdrawal were already fully written in
      the Phase 1 and release sections, and the era-closing number
      joined them there (Phase 1 closed at 259 registry tools /
      17 panels, M16 runs the count on to 269), so nothing
      achieved was lost, not even in docs — move, not delete, and
      numbers stayed consecutive (the restart is content, not
      counting)
- [x] The quickstart path: "a playable scene in five minutes",
      bilingual, measured with the usual proof bar — the handbook
      gained a Quickstart chapter (EN+DE) whose spine is a list of
      seven door calls (`project.start`, three `scene.grundform`,
      `netz.kompose`, `scene.spawn`, `project.save`); a proof test
      (`quickstart_kur_laeuft_tuer_fuer_tuer`) replays that exact
      list — ensemble of six, ground rule proven against the relief,
      the composed monument holding every vertex of its parts, ten
      nodes in the sheet, save-and-reload carrying the same scene —
      and the chapter states the door's character honestly (every
      grundform also spawns, the monument is the tenth node). The
      kit needed no new door: the course welds the ones the earlier
      boxes set, and the audit stays 269 / 17 / zero.

## M17 — Simulation fields: wind that eddies, light that bleeds ✅

*Signature features, born from the author's notes
([gedanke.txt](gedanke.txt)): a deterministic flow field is the one
thing no shipping engine offers as a first-class citizen — and our
parity doctrine (same input, byte-identical output, mouse == agent)
is exactly what makes it provable, not just pretty. Planned after
the security-and-bug phase; order within the milestone is set then.*

- [x] Deterministic flow field (the "wind ray tracing" idea): an
      Euler-style velocity field with vorticity confinement flowing
      around world geometry — vegetation, VFX particles, water
      eddies and audio cues all sample the same field; streamer
      budget per clipmap level, seeds and stamps as everywhere
      (completed 2026-12-16: `re-fields` CPU core + clipmap stack +
      bit-identical WGSL mirror in `re-wgpu` + the weather-driven
      scene stack in `re-editor::windfeld`; the field is one shared
      world state any consumer can sample — wiring each specific
      consumer (vegetation/VFX/water/audio payloads on screen) is
      the coupling box below)
- [x] Radiance Cascades: compute-based global illumination with
      soft shadows, no hardware ray tracing — the desktop sibling
      of M7's path tracer, streaming around the camera
      (completed 2026-12-16: `re_render::gi` CPU reference with a
      world window around the camera — `anchored`, `fenster_fuer`
      snap, cell-exact `set_fenster` slide and zoom resync — plus
      the bit-exact WGSL mirror in `re-wgpu` (window uniforms
      included) and the live consumer `re-editor::lichtstrom`:
      camera walks slide the cascade field without shimmer or
      blackout and exposed edges re-converge within a few ticks;
      painting the cascade field into the existing world — like the
      wind's on-screen consumers — is the coupling box below)
- [x] The coupling: flow drives foam/spray on M14 water, pollen
      and rain advection on M14 weather — the milestone earns its
      keep inside the existing world, not as a demo island
      (completed 2026-12-16: four coupling modules in `re-editor`,
      each headless, deterministic and gated — `duenst` samples the
      live field wind at every water cell, walks foam downwind in
      integer steps and beats new whitecaps above an onset threshold
      onto the M14 flachwasser solver; `felsfeuchte` and
      `wetter::regen` write the weather map's rain into a wetness mat
      that field wind dries cell by cell (wet rock); `pollenflug`
      keeps pollen at the ground until wind past a lift threshold or
      the player's nearness startles it, then advects it along the
      field until hover time ends or a solid wall stops it; and the
      coupling runs both ways now — `Field::add_wirbel`/`add_schub`,
      dispatched through `FieldStack` to every level, inject vortices
      and wake thrust, so a follower reads the leader's slipstream
      through the same `sample` door (aviation wake turbulence is the
      same doors, reversed effect). Screen-side consumers —
      wetness/foam into the material node `schicht`, hillside
      drainage — and the AccessKit a11y bridge are parked in the
      [backlog](backlog.md), not forgotten)

## M18 — Light and atmosphere: the world keeps time ✅

*Harvest of the feasibility audit of the author's notes
([gedanke.txt](gedanke.txt)), 2026-12-10: everything here computes
on plain WebGPU — browser-friendly, tiered through the M16
profiles, none desktop-bound. Order falls after the security
phase; every posten carries its own doors and proofs.*

- [x] World clock: day/night cycle and seasons with seamless
      transitions — one deterministic time function feeding sky,
      light angle, PCG colours and the M14 weather box
      (completed 2026-12-17: `re-editor::weltuhr` — stateless doors
      `weltuhr.*` bake sun ray, seasonal tent weights, sky colour and
      a PCG colour dress from world seconds on house trigonometry; the
      clock is opt-in through the project key `weltuhr.stellung`, and
      the editor's live loop feeds it: clear colour, runtime light
      direction (`re-wgpu::WgpuBackend::set_light_dir`) and the
      terrain's seasonal sheet; the weather box now takes the whole
      leap year (cap 30 → 366 days) and reports calm hours as calm
      instead of erroring; the year wraps bit-identically and all
      four image pins stay byte-identical)
- [x] Volumetric fog with light shafts (froxels): full tier on
      desktop, half-resolution plus temporal accumulation in the
      browser, cheap screen-space god rays as the web floor —
      the 1-3 ms class on common desktop GPUs, measured by
      technique, not a ray-tracing problem
      (completed 2026-12-17: the froxel core and its live stage
      landed back in M6; this box codifies the stair —
      `re_render::froxel::stufe_fuer` answers full grid on desktop,
      half grid with quarter-weight temporal accumulation in the
      browser, raster-free god-ray floor without storage textures —
      and lands the floor itself: `re_render::godrays` (radial
      march, f32 trace) with its Zug-für-Zug WGSL mirror `cs_glow`
      (`re-wgpu::GlowGpu`), parity gate green on the software
      adapter; five stateless doors `nebel.stufe/.feld/.strahl/
      .schacht/.godrays` address field, ray march, light shaft and
      glow — the shaft measurably brightens the beam and the M18
      world clock dims the sun's inscatter to bit-exact zero at
      midnight; cost class measured by technique: the CPU reference
      runs a full desktop grid (120×68×32) in 8.0 ms single-core
      while the GPU mirror is one 261k-thread compute dispatch
      (injection) plus a march folded into the existing light pass
      with 255:1 optical-depth cutoff — per-pass GPU timestamps
      remain an M19 item; all four image pins byte-identical)
- [x] Screen-space reflections and global illumination, plus a
      soft ambient-occlusion tier
      (completed 2026-12-17: `re_render::glanz` carries the three
      cores on one march — `spiegelung` traces the reflection ray
      through the projection (nearest texel, four-step binary
      refinement, angle/edge/distance masks), `ausleuchtung` reuses
      the same trace as one-bounce screen-space GI (PCG-spread ray,
      half weight), and `dmpfen` is the soft tier: PCG disc taps on
      the depth track, linear falloff, no transcendentals at all.
      The stair is codified (`stufe_fuer`): full march on desktop,
      SSGI + AO up to one browser megapixel, AO-only below that —
      the floor needs nothing but the depth buffer. Tap-for-tap
      mirrors `cs_glantz`/`cs_daempfen` (`re-wgpu::GlanzGpu`,
      parity green on the software adapter). Five stateless doors
      (`glanz.stufe/.kabinett/.spiegel/.streu/.dampf`) address the
      stair and the cores on one canonical scene (floor + sphere,
      analytic in view coordinates); twin bit-equality, door==core
      parity and gold stamps pinned. Cost, by technique: CPU
      reference (single core, release) marches a quarter-HD screen
      (320×180×32 taps) in 16.6 ms and damps it (16 taps) in
      15.3 ms — a ceiling, not the GPU number; the GPU runs both
      as one parallel dispatch each, and per-pass GPU timestamps
      remain an M19 item; all four image pins byte-identical)
- [x] Clustered Forward+ lighting: hundreds of dynamic lights
      through compute clusters, shared honestly by both profile
      tiers
      (completed 2026-12-17: the production cull already existed —
      `re_render::cluster` plus the compute pass `cs_cull` in
      `deferred.wgsl` — but its CPU reference carried no cap while
      the GPU keeps seven lights per cluster, so parity at scale
      held only through a test-side hand-trim. `re_render::clustered`
      makes the cap core-owned: `cull_lichter` truncates exactly as
      the pass does (first seven in index order) and reports the
      loss instead of swallowing it (`gekappte` clusters,
      `verworfene` lights); `dichte` grades occupancy; `bedeckung`
      plus a two-resolution proof show culling changes cost, never
      the image — every light reaching a point is in its raw
      cluster list, every listed non-covering light adds exactly
      zero. The sharing is asserted, not assumed: `faktoren_fuer`
      answers tile 16 / slice 4 / cap 7 for both tiers — one
      kernel, no hidden browser half — and the new hundreds gate
      runs 200 deterministic lights through the production pass
      (software adapter) with GPU lists equal to the capped CPU
      reference cluster by cluster, cut cells included. Five
      stateless doors (`cluster.stufe/.schwarm/.aufnahme/
      .ueberlauf/.pixel`) address factors, the canonical swarm,
      occupancy, the cap protocol and the per-pixel verdict;
      twin bit-equality, door==core parity and five gold stamps
      pinned. Cost by technique: the CPU reference (single core,
      release) culls 200 lights in 127 ms at 1280×720 and 291 ms
      at 1920×1080 per frame — a ceiling, not the GPU number; the
      GPU spreads the same sphere tests over one parallel dispatch
      and per-pass GPU timestamps remain an M19 item; all four
      image pins byte-identical)
- [x] Virtual shadow maps as successors of the cascaded shadows;
      probe volumes for baked indirect light — siblings of the
      M7 path tracer's offline modes
      (completed 2026-12-17: `re_render::vsm` carries the virtual
      map — a page table over a physical tile pool, a deterministic
      LRU draw (`einziehen` reports every eviction instead of
      swallowing it), tile-clamped 3×3 page PCF and the successor
      measure itself: pages are drawn per object, so texel density
      stays constant where a cascade's falls with the square. An
      unplaced page answers full brightness — no shadow, honestly
      reported. The addressless half has a Zug-für-Zug WGSL mirror
      (`cs_vsm`, `re-wgpu::VsmGpu`): addressing words equal exactly,
      PCF taps within doctrine tolerance, parity green on the
      software adapter; the draw itself stays core-side, the GPU
      only renders what the core placed. `re_render::sonde` bakes
      probe volumes — L1 probes over the canonical hall, one
      Fibonacci fan per probe through the same SDF ray the M7
      offline modes ride, trilinear weighted directional query;
      inference offline, three mul per pixel at runtime, and —
      like the offline modes — no WGSL mirror: baking is not
      per-frame work. Five stateless doors (`vsm.stufe/.einzug/
      .sicht`, `sonde.feld/.abfrage`) address measures, the draw
      protocol, the per-pixel verdict, the baked field and the
      point query; twin bit-equality, door==core parity and five
      gold stamps pinned; registry 289 → 294. Cost by technique:
      the CPU reference (single core, release) bakes a 4×4×4 field
      at 64 directions in 1.34 ms and a 6×6×6 at 128 in 8.69 ms,
      and drives 1024 pages through 48 tiles for eight rounds in
      2.34 ms — ceilings, not the GPU number; the GPU mirror runs
      one parallel dispatch per request batch and per-pass GPU
      timestamps remain an M19 item; all four image pins
      byte-identical)
- [x] The film kit on the post chain: bloom first, then depth of
      field and motion blur, vignette/grain/edge tints — plus an
      FXAA-class web floor for the smoothing tier (survey decision
      2026-12-10: the LOOK of modern games belongs to this era)
      (completed 2026-12-17: `re_render::film` carries five
      stateless pixel passes over a canonical HDR image — a
      bright-pass tent-cross bloom, depth of field as an integer
      circle of confusion over a box mean (the focal plane stays
      bit-identical), motion blur as `steps + 1` equal bilinear
      taps along the velocity, and the edge treatment — chromatic
      aberration, vignette, then a bijective hash32 grain the GPU
      replays word for word — with a console-class FXAA floor that
      answers bit-identically wherever its five-luma span test
      sleeps. `stufe_fuer` is the honest tier ladder: desktop runs
      the full kit without FXAA, the browser the narrow bloom plus
      the floor — one kernel, two settings, no hidden second
      kernel. All six paths have a Zug-für-Zug WGSL mirror
      (`film.wgsl`, `re-wgpu::FilmGpu`): parity green on the
      software adapter, word-exact on the integer paths (grain
      hash, both passthroughs). Six stateless doors (`film.stufe/
      .bloom/.schaerfe/.zug/.korn/.fxaa`) address the ladder, the
      four passes and the staircase verdict; twin bit-equality,
      door==core parity and six gold stamps pinned; registry
      294 → 300. Cost by technique: the CPU reference (single
      core, release) walks a 320×180 frame in 2.83 ms for the
      bloom tent cross at radius 5, 0.94 ms for depth of field at
      radius 4, 6.38 ms for four motion taps, 3.90 ms for the
      combined edge treatment and 4.72 ms for the FXAA floor —
      ceilings, not the GPU number; every pass is one or two
      parallel dispatches on the mirror and per-pass GPU
      timestamps remain an M19 item; all four image pins
      byte-identical)
- [x] Decals: blood, scorch, graffiti — projected onto the deferred
      path, readable and repairable through doors, shared honestly
      by both profile tiers (gap audit 2026-12-16)
      (completed 2026-12-18: `re_render::belag` projects box volumes
      onto a G-buffer-like canonical brick wall (albedo + depth per
      texel) — a Chebyshev edge fade over x, y and depth (so mortar
      joints, lying deeper than the stone faces, measurably take
      less colour), a deterministic `hash32` pattern per art (blood
      blob with spatter rim, scorch ring with grained inner edge,
      graffiti blocks with overspray) and a freshness `1 − alter/
      lebensdauer` that honestly deletes expired decals. Both
      profile tiers share one kernel: `stufe_fuer` differs only in
      pattern subdivision (texel-exact vs halved) and the per-wall
      cap, and `fuellen` reports every capped throw instead of
      swallowing it. `deckung_karte` and `abziehen` have a
      Zug-für-Zug WGSL mirror (`belag.wgsl`, `re-wgpu::BelagGpu`):
      parity gate `re-wgpu/tests/belag.rs` green on the software
      adapter — all three arts, box locality and the passthrough
      (strength 0, expired decals) word-exact. Six stateless doors
      (`belag.stufe/.kanne/.abdruck/.muster/.alter/.heilen`)
      address the ladder, the projector, the blend, the three-art
      verdict, the aging and the repair of the canonical nine-ring;
      twin bit-equality, door==core parity and six gold stamps
      pinned; registry 300 → 306. Cost by technique: the CPU
      reference (single core, release) lays sixteen r=10 throws
      over a 320×180 wall in 2.56 ms and one box-limited coverage
      card in 0.02 ms — ceilings, not the GPU number; per-pass GPU
      timestamps and the production deferred-pass wiring (the wall
      here is the canonical door scene) remain M19 items; all four
      image pins byte-identical)

## M19 — The heavy geometry path: meshlets, GPU-drawn ✅

*Desktop profile only, honest browser fallback required (wgpu
ships no mesh shaders — the Nanite idea survives as compute
meshlets plus indirect draws). Decision 2026-12-10: a milestone
of its own, not a bolt-on.*

- [x] Meshlet pipeline: cluster the meshes, cull on the GPU
      (frustum plus Hi-Z occlusion), draw through indirect calls
      — the desktop tier of the M16 Baukasten
      (completed 2026-12-18: `re_render::meshlet` clusters the
      meshes' index space into ballen of ≤ 32 triangles and ≤ 64
      vertices — deterministic frontier growth (nearest triangle
      centroid to the running cluster centroid, ID tiebreak), a
      spatial fallback when the frontier dries, per-mesh ranges and
      world-space bounding spheres that provably enclose the
      cluster's transformed vertices (8 unit tests). On the GPU a
      new graph node `d-msl` (`cs_msl`) decides per (instance,
      meshlet) pair — instance-level frustum on the world sphere,
      occlusion at meshlet granularity only, through the same
      one-frame-late Hi-Z as the mesh-drawer path — compacts
      instance ids into per-meshlet drawers (atomicAdd, so the
      match is per-drawer as a set) and fills one
      `DrawIndexedIndirectArgs` row per meshlet; the geometry
      shaders are shared with the driven path unchanged, so channel
      parity is structural. Opt-in through
      `GdrFrame::with_meshlets` (the meshlet and mesh-drawer
      configurations are mutually exclusive). Proof gate
      `re-wgpu/tests/meshlet.rs`, four gates green on the software
      adapter: pass order d-cull → d-msl → d-geometry → d-hiz,
      frame-1 conservative visibility (permissive pyramid), frame-2
      split inside ONE instance — 7 of the grid's 25 ballen fall
      behind the wall while 18 stay open, a decision the
      mesh-drawer tier cannot even express — and the CPU mirror
      `meshlet::cull` agreeing tap-for-tap on counts, arg rows and
      per-meshlet visible sets over the pyramid built from the
      read back frame-1 depth, plus the meshlet G-buffer byte-equal
      to the classic per-batch path. The 4 image pins stayed
      byte-identical; mesh shaders remain a later M19 box)
- [x] Visibility buffer plus bindless-style texture arrays;
      material lookups through the existing node-graph compiler
      (completed 2026-12-18: the geometry pass now writes one
      packed u32 word per pixel — meshlet (15) | drawer slot (12) |
      triangle (5), free pixels 0xFFFFFFFF — plus depth through the
      shared meshlet indirect rows, and a new graph node `d-vis`
      (`cs_vis`, ordered after `d-hiz`, before `d-light`)
      materialises the G-buffer full-screen from that word: it
      re-resolves the winning triangle from the key pool,
      interpolates with the raster's own screen-space weights
      (screen-linear edges, clip-w perspective — the mirror's
      formula) and fetches the surface from a plate of 64-byte
      records (albedo+metallic, roughness+material id, uv
      transform, palette layer, graph mix) plus a bindless-style
      RGBA8 texture array — ADR-0003's second surface source on the
      same lighting pass. `re_render::sichtpuffer` is the CPU
      mirror of key format, cull order, depth test, barycentrics
      and the fetch/pack chain. Opt-in through
      `GdrFrame::with_meshlets(..).with_vis()` (the tier needs the
      meshlet chain — the entrance refuses it otherwise — and the
      mesh-drawer configuration stays untouched); velocity rides
      the meshlet path's static 0 (the geometry pass clears the
      RG16F target black, since wgpu forbids storage bindings on
      that format, so `cs_vis` carries gb0 and gb1 only). Proof
      gates green on the software adapter:
      `re-wgpu/tests/sichtpuffer.rs` — pass order d-cull → d-msl →
      d-geometry → d-hiz → d-vis → d-light → d-tonemap, the CPU
      mirror reproducing the GPU image word for word (depth exact
      to 1e-5, zero borderline pixels), the G-buffer byte-equal to
      `fetch` + `predict_gbuffer` including clear values on free
      pixels, channel parity with the meshlet path when palette
      and graph stay unordered, palette routing word-exact (layer
      0 red, layer 1 green, no layer = constant) and a bound
      program mixing 1 / 0.5 / 0 side by side — plus
      `re-editor/tests/sichtpuffer_graph.rs`: the node-graph
      compiler's real `wgsl()` drives `cs_vis` while the real
      interpreter's `auswerten()` is the reference, `graph_mix`
      blending record→graph per drawer, an unbound frame leading
      the record alone (the mix counts only with a program bound)
      and releasing restoring the earlier frame bit-exactly. All
      four image pins stayed byte-identical)
- [x] Two-path parity: the streamed world byte-identical between
      heavy and classic path, scene by scene, proven like every
      other box
      (completed 2026-12-18: `re-wgpu/tests/zweipfad.rs` drives the
      same instance table through all four tiers — classic batch list,
      GPU-driven table, meshlet indirect, visibility-buffer
      materialisation — and demands the final frame byte-equal for
      five scenes: hall with two lights, multi-frame occlusion behind
      a growing Hi-Z pyramid, cascaded sun shadows, the point-light
      cube atlas, and temporal + FSR over three frames; a
      none-effect null check proves the shadow configurations really
      move pixels, so their gates are not hollow. Two real defects
      surfaced and landed with the gate: driven modes built an empty
      batch prep, so `d-shadow`/`d-pshadow` silently drew empty
      shadow maps on the heavy tier — caster prep now comes from the
      instance table per instance; and `cs_vis` stored the
      OBJECT-space normal into gb1 where both drawing tiers store the
      world normal (its CPU mirror agreed with the shader, so box 2's
      gates stayed green), lighting the back of rotated geometry as
      if it faced the camera. The visibility tier's graph inputs
      (`welt`, hence `hoehe`) remain object-space — documented here,
      outside the parity domain, for a later graph box. All four
      image pins unchanged — nothing on the forward tier moved; the
      editor viewport is unaffected)
- [x] GPU timestamps in the profiler panel — milliseconds per
      pass, real numbers, the doctrine's own profiler
      (completed 2026-12-18: `re_wgpu::passclock::PassClock` keeps one
      query set with two slots per named stage of the deferred chain —
      single passes stamp through their descriptor, looped stages
      (Hi-Z levels, shadow cascades, point-light cubes, optionally
      bound branches) are bracketed by encoder-level stamps, so a
      stage measures as a whole even when its branch runs empty. At
      most one round travels home through the chain's own frame
      encoder (resolve → staging → async map); the report arrives one
      frame behind in graph execution order, and `WgpuBackend::
      gpu_passbericht()` feeds every entry through the same
      `prof.section` door the Box AC clock uses — panel and agent read
      the same numbers. Drivers without `TIMESTAMP_QUERY` keep the
      silent clock: no queries issued, rendering bit-identical, all
      four image pins unchanged. Proof gates:
      `re-wgpu/tests/passclock.rs` (blind passes, honest in-flight
      refusal) and `re-wgpu/tests/passbericht.rs` (the chain's real
      report on the software adapter — d-cull 0.17, d-geometry 0.24,
      d-light 0.28, d-tonemap 0.14 ms, every name from the chain's
      ledger, re-arming frame after frame). The editor viewport still
      draws the forward tier, so its panel shows Box AC's
      `gpu:szene`/`gpu:overlay`; the per-stage rows ride the same door
      in every process that runs the chain)
- [x] Texture streaming and virtual texturing: page-delivered maps
      on the central VRAM ledger (docs/vram.md) — the heavy path's
      other half, so huge texture sets stop costing residency
      (gap audit 2026-12-16)
      (done 2026-12-18: `re_render::kachelstrom` is the CPU core — a
      page table over the mip pyramid of the RGBA8 layers, and an LRU
      stream that orders uploads to a byte budget held under a slot
      ceiling and evicts the least-loved pages; deterministic and
      GPU-free, 14 unit doors. `re-wgpu`'s materialising pass `cs_vis`
      now samples through that table: a 128x128 slot array (four
      64-texel pages per layer, kept under the array-layer limit) plus
      a page-to-slot storage buffer at binding 16, nearest-texel by
      integer arithmetic — `pal_wrap` follows the CPU mirror's
      `wrap_floor` (clamp included), so the sight-buffer, two-path and
      graph gates stay byte-identical. `GdrFrame::with_vis_budget`
      hands residency to the stream; without it the full stock
      pre-loads synchronously — one sample path, the old doors
      untouched. The gate `re-wgpu/tests/kachelstrom.rs` proves parity
      (stream equals the full stock once settled, with only the needed
      32 of 256 pages resident), efficacy (a 4-page budget rewrites
      thousands of bytes to white, so the parity door is not hollow)
      and migration (demand walking off one corner evicts and re-parks
      a page, the settled frame byte-equal to the full stock again))

## M20 — Deterministic threads ✅

*The hardest of the notes is not code but doctrine: parallelism
must keep every machine byte-identical. Planned as its own
careful milestone once the content era runs.*

- [x] A task model with fixed join order: work splits across
      cores, results merge in the same sequence on every machine,
      no float regrouping — proof: twin runs, byte compare
- [x] First consumer candidates: a bake farm inside the editor,
      the M17 field solvers, streaming decompression

## M21 — The play-loop kit: games you can hold ⬜

*Decision of the capability survey 2026-12-10
([capability-matrix.md](capability-matrix.md)): the engine must be
demonstrably PLAYABLE — author's course: after the starter kit,
"we build it for others to work with". Runs after M16, before M17.*

- [x] Input devices: gamepad, touch and key remapping through one
      device-free action seam — the same doors as the mouse
      (`re-platform::input` grows; layout-independent keys remain)
- [x] Haptics: rumble and adaptive feedback where the driver speaks
      (`re-platform::haptics`, evdev force feedback behind the same door)
- [x] Save games: slots, autosave, versioned archives — deterministic
      serialization, proven by twin save/load runs, byte-equal
      (`re-platform::saves`, RSAV1 envelope)
- [x] Pause seam and time scaling for players (the fixed-step core
      stays untouched) — `re-platform::pace`
- [x] In-game options menu: graphics/audio/controls reading the very
      settings document the editor edits — `re-platform::options`
- [x] Screenshot and photo mode; achievements and statistics seams
      for the certification neighbours (M10) — `re-platform::photo`
      + `WgpuBackend::shoot_png`, `re-platform::achievements`
- [x] Player HUD and widget kit: buttons, lists, drag — the editor
      frontend's toolkit (M3) reduced to a runtime the player can
      hold (gap audit 2026-12-16) — the `re-hud` crate: event feed
      (mouse/touch/gamepad → `UiInput`) plus anchors, bars, lists
- [x] Localisation: text tables, RTL/CJK shaping, rich-text
      wrapping — starter content wants to ship talkable
      (`re-platform::l10n`, `re-render::ui::script`)
- [x] Root motion and additive layers: clips that move the body in
      gameplay, procedural aim and foot placement on top
      (`re-core::anim` — `RootTracker`, `AdditiveLayer`, `aim`/`plant`)
- [x] Split-screen: two players, one machine — the camera seam
      grows a second view (`re-render::camera` — `Viewport`,
      `split_views`, `view_at`; `re-wgpu` — `SplitView`,
      `render_splits`)

## M22 — Physics stage II: joints, movers, wheels ✅

*Decision 2026-12-10: its own milestone, riding the solver seam that
M14 post 4 (water physics) will have proven. Runs after M21.*

- [x] Joint articulation: hinges, ball sockets, springs — doors and
      ragdolls; a deterministic constraint chain in twin-run proofs
      (`re-physics`: `Joint`, `World::add_joint`, `tests/joints.rs`)
- [x] Character controller: capsule against relief and water; slopes,
      steps, jumps — parity with the water boxes (`re-physics`:
      `Stepper`, `tests/stepper.rs` up to a bit-exact twin run)
- [x] Vehicles: wheeled motion on the same solver; boats coupling to
      the M14 sea (`re-physics`: `World::add_kart`, `kart_drive`, hinge
      motors, `tests/vehicle.rs` up to a bit-exact twin run)
- [x] Cloth and soft bodies as a later box, once demand names it
      *(named 2026-12-23 and landed: `Stoff` — a point net with
      stretch, shear and bend constraints as tablecloth and flag,
      pinbable, caught by planes and spheres with friction — and
      `DruckKoerper`, an eight-node cuboid whose rest volume breathes
      through an invisible lung; both Verlet with position projection,
      pure basic arithmetic and `sqrt` in fixed order, self-collision
      deliberately left out; `tests/stoff.rs` through a bit-exact
      twin run)*

## M23 — Realities: VR and XR ⬜

*The author's verdict 2026-12-10, held 2026-12-11: the last
milestone of the original course — the engine bakes it once cores
and contents stand; nothing before it is held back. Only the patch
& update chain (M24) stands behind it now. OpenXR path, stereo
pipeline, motion parity proofs.*

- [ ] OpenXR session plus stereo render path through the render graph
- [ ] Locomotion kit (teleport, smooth) with comfort tiers
- [ ] Controller and hand input through the M21 action seam
- [ ] Honest web refusal: the profiles hide the VR doors no browser
      can open

## M24 — Patch & update chain: keep games current without re-downloading the world ⬜

*Author's verdict 2026-12-11: its own milestone, appended behind
every existing card — the earlier order stays untouched. The
shipping core already proved file-level patching (`re-pack` overlay
archives, `buildkit` manifests); this milestone turns it into a
delivery loop that moves only what truly changed.*

- [x] Update client (launcher side): fetch `launcher.manifest.jsonl`,
      verify SHA-256 per file, mount the stack `[base, patch1, ...]`
- [x] Deletion semantics: files removed upstream vanish for the
      player too (patches carry no deletions by design —
      docs/packagefs.md; the manifest decides)
- [x] Version chain: which patch applies to which build — Semver
      gates stand, the patch-to-release map must resolve honestly
- [x] Honest reporting: patch size, verified hashes, clean fallback
      to the previous stack when a check fails
- [ ] Binary deltas for single huge files (bsdiff-style) — only
      scheduled once file-level granularity measurably hurts on
      real data *(measured and built 2026-12-24: it hurts — a 2 MB
      mesh blob with one byte changed every 20,000 moves its full
      2,097,152 bytes through the boxes 1–4 chain, where the new
      RDIF1 delta needs 1,018 (0.05%); two edits in a 577 KB data
      blob: 179 B; 100 KB of fresh data prepended to a 622 KB
      blob: 102,561 B against the whole file (84% off).
      `re_pack::delta` carries it: a suffix-array greedy matcher
      (deterministic doubling with stable counting sorts) emits a
      copy/literal control stream plus a diff data stream, both
      zstd level 3, under a 96-byte header holding the SHA-256 of
      base and target — a wrong base or a torn delta is an error,
      never a half picture (`tests/delta.rs`, `tests/koernung.rs`,
      every bit-identical repeat proven). The tool learned
      `re-pack delta` and `re-pack falte`; the update run learned
      `update::anwende_deltas` and `re-pack update apply -deltas`,
      which try the side-by-side `<pfad>.rdif` offer and fall back
      to the whole file — the plain `anwende` default is
      untouched, and boxes 1–4 keep their bit-identical gates.
      Since 2026-12-25 the publishing side lays the offers itself:
      `assemble … -vorher <old-shelf>` (library:
      `release::lege_delta_angebote`) bakes a `<pfad>.rdif` beside
      every file that changed since the previous shelf — new,
      unchanged and meta files stay offer-free, the manifest
      deliberately never lists offers, and `doctor` checks magic,
      header and the promised target SHA against the neighbouring
      file; an end-to-end gate folds a served blob through the
      update run (re-pack: 12 update gates). Open: `buildkit`
      still publishes without this previous-shelf link, and a
      delta binds exactly one base — longer chains still walk
      patch by patch)*

## M25 — Water world: everything beneath the surface ⬜

*Author's verdict 2026-12-12 (the pot on the stove, and a swim below):
a kitchen observation became a milestone — moving water bends the
light, so the pot's floor seems to swim; the sun throws crawling
pattern networks (caustics) onto sandy floors; and deep down it grows
dark, save for the bright skin overhead, while turbid water fights
every ray. M14 gave water its surface and its flow; this milestone is
the other half — everything seen, lit and carried *through* it. It
builds on M14's shallow-water solver and breaker boxes and lands
behind the security phase unless the author decides otherwise.*

- [ ] Refraction pass (real-time): render the scene without water
      surfaces into an offscreen picture, sample it through the sea's
      and rivers' surface normals (screen-space offset), Fresnel-blend
      with the existing reflection, depth-fade toward the visible
      floor; opt-in doors only, the idle picture and both proof stamps
      stay bit-identical *(first strike landed 2026-12-23: the
      refraction kernel `re_render::brechung` — screen-space parallax
      from the flattened apparent floor (`tiefe·(1−N_LOT)·n.xz/cos`),
      Fresnel as a Schlick polynomial, depth-fade as a rational Beer
      form `1/(1+k·d·3/turbidity)` per channel with red-dies-first
      extinction; the WGSL mirror `brechung.wgsl` (`re_wgpu::BrechungGpu`)
      holds tap parity — bit-exact where the fractions are identities,
      ulps otherwise; the opt-in door `meer.brechung` reports offset,
      Fresnel and transmittance and, when asked, blends floor and
      reflection into the finished colour — the viewport stays
      untouched, the idle picture and proof stamps bit-identical;
      actually sampling the offscreen scene-without-water is reserved
      for the viewport pass)*
- [ ] Caustics on the floor: animated light patterns driven by the
      same spectral sheet that already knows where crests gather,
      projected onto sand and rock, strength scaled by water depth and
      fading with turbidity; documented honestly as a real-time
      approximation, not traced light *(first strike landed
      2026-12-23: the caustics kernel `re_render::kaustik` — the
      discrete Laplace curvature of the scrolling spectral sheet
      (five-point stencil of the ocean sampler, step = grid spacing)
      and the paraxial focus `1 - 0.25 * depth * curvature`, where
      0.25 = (n-1)/n is the refractive power of the water surface;
      above the line focus a cap of 6 clamps — the approximation
      never pretends to carry more; the colour fade is the existing
      rational Beer form from `crate::brechung` — red dies first,
      turbidity dims everything (one truth, not two knobs); the WGSL
      mirror `kaustik.wgsl` (`re_wgpu::KaustikGpu`) holds tap parity —
      calm sheets bit-exact, wavy ones within FMA-ulp drift; the
      opt-in door `meer.kaustik` reports curvature, raw focus,
      brightness, the coloured pattern plus tile and value stamps —
      the pattern drifts with the sheet on its own; actually
      projecting it onto the bottom geometry remains for the
      consumer, the viewport stays untouched, the idle image and
      every evidence stamp stay bit-identical)*
- [ ] Extinction and the depth gradient: Beer–Lambert attenuation
      along the under-water view ray — red leaves first, deep water
      turns blue-green and darker the deeper one swims, looking up
      shows the bright surface skin; turbidity scales the same
      coefficient, so a handful of sediment visibly darkens the world
      *(first strike landed 2026-12-23: the depth-light kernel
      `re_render::tiefenlicht` — attenuation along the view ray and
      ambient light at camera depth, both through the very same
      rational Beer form from `crate::brechung` (one truth, not two
      knobs; red dies first, turbidity dims everything), plus a
      Snell-window factor linear from the critical cosine 1/n to the
      vertical — anyone looking flatter than 48.6° at the surface
      sees no bright skin, only the mirrored dark; the WGSL mirror
      `tiefenlicht.wgsl` (`re_wgpu::TiefenlichtGpu`) holds tap
      parity — clean axis probes bit-exact, 997 wild LCG directions
      within FMA-ulp drift; the opt-in door `meer.tiefenlicht`
      reports attenuation, ambient, window, skin and a value stamp —
      actually running the view ray against the scene and placing
      the camera under water stays with the consumer, the viewport
      stays untouched, the idle image and every evidence stamp stay
      bit-identical)*
- [ ] Turbidity and wetting as authoring doors: clear to milky water,
      wet sand darkening — one registry door each, mouse and agent
      through the same one (feeds M16's material era)
      *(first strike landed 2026-12-23: `re_render::brechung::sicht_tiefe`
      inverts the rational Beer form exactly — the water column that
      leaves a channel only a quarter of its light is `truebung/k`,
      bare house arithmetic, no logarithm; a channel without
      extinction honestly reports TIEFE_MAX as unlimited — and the
      wetting core `re_render::benetzt` holds the water film's two
      effects together: damping (`1 − 0.75·saugkraft·feuchte`), a cool
      film tint and a sheen that rises linearly with the wetness out
      of the dry skin; at `feuchte` 0 the base stays bit-exact and the
      sheen exactly zero, so the dry world is not moved by one bit.
      The doors `meer.truebung` (clarity 0..=1 — garment from clear to
      milky, visibility depth per channel, transmission at the sample
      columns 0.25/1/4/16 metres, value stamp; the `optik` block as in
      `meer.brechung`, overridable field by field, `klarheit` winning
      over `optik.truebung` — one truth, not two knobs) and
      `meer.befeuchtung` (wetness, dry base albedo, absorbency, tint
      and film sheen — reports the wet albedo, sheen, darkening
      factor, garment and value stamp) answer mouse and agent through
      the same hand; twin calls give bit-identical reports (nailed by
      test), four gold stamps pinned per door. Honestly: this strike
      reports the authoring numbers — a WGSL mirror of the wet ground
      is not part of it and, like the actual absorption of wetness,
      is left to the consumer (M16's scene input `feuchte` taps the
      same mat); the scene pipeline is untouched, the idle image and
      all gold stamps stay bit-identical)*
- [ ] Currents that carry and pull: a surface drift field from the
      spectral sheet's full Stokes drift, slowly pushing swimmers and
      flotsam toward beach or open sea, and below it a suction that
      drags down — both growing with fetch: small at the surf,
      strongest on the open sea (honestly a coarse stage); plus a rip
      as a surf-zone feature, channelling seaward through the
      breakers — the door reports drift, suction and rip at a point,
      mouse and agent through the same hand; `schwimmen` inherits the
      field instead of the coarse wind factor, and the drifter box
      taps the same reckoning
      *(first strike landed 2026-12-23: the core
      `re_render::stroemung` holds the four effects in house
      arithmetic — wind drift (the same factor as in `schwimmen`, one
      truth), first-order Stokes drift from the deep-water relation
      `ω = sqrt(G·k)` (onshore, quadratic in height), a rip that
      weathers away with fetch (surf zone only, seaward) and a
      suction that grows with fetch — strongest on the open sea, per
      the user's wish — all through the rational saturation curve
      `abstand/(abstand+250)`, no transcendentals; the door
      `meer.stroemung` reports the fetch factor, the drift parts, the
      stream, its magnitude, the suction, a garment label (kaum to
      gefaehrlich) and a value stamp — with zero wind, flat sea and
      no rip everything sits bit-exactly at zero, twin calls report
      bit-identically, four gold stamps pinned; honestly: the
      `schwimmen` consumer, the WGSL mirror and the drifter box are
      left to the consumer strike, the scene pipeline is untouched,
      the idle image and all gold stamps stay bit-identical)*
- [ ] Breakers against walls: where a wave meets quay, groyne head
      or hull it slams — impact point and jump height from the
      running wave's energy (saturated, never overshooting the
      target); the shattering foam falls onto the same mat as breaker
      foam (`schaum_abtasten`) and is gnawed by freshness; core, WGSL
      mirror and door report slam, height and foam tap-identically
      *(first strike landed 2026-12-24: the core `re_render::anschlag`
      holds the slam in house arithmetic — crest arrival as the
      triangle `|2p−1|` over the phase `frac(zeit/T)` (deep-water
      period, no sine), incidence as the absolute dot of normalised
      pointers, saturated strike (a flat sea bit-exactly never
      slams), run-up `0.8 · H · schlag` never overshooting the target,
      a hit ramp over a quarter run-up-width with a fingertip spray
      edge, and foam as the number for the very mat the breaker foam
      falls onto; the door `meer.anschlag` reports period, crest,
      incidence, strike, run-up, hit, foam, a garment label (keiner to
      brechend) and a value stamp — twin calls report bit-identically,
      four gold stamps pinned; honestly: the WGSL mirror, the foam-mat
      consumer and the author routine are left to the consumer
      strike, the scene pipeline is untouched, the idle image and all
      gold stamps stay bit-identical)*
- [ ] Tubes at the breakers: the breaker type from the wave-height to
      water-depth ratio (spilling, plunging, surging) decides whether
      the crest line rolls over and stands a tube — tube length and
      curl as reporting and authoring numbers for camera, silhouette
      and surfer station; core and door report type, curl and tube —
      honestly a silhouette model, not a traced air cavity
      *(first strike landed 2026-12-24: the core `re_render::walze`
      holds the type reckoning in house arithmetic — relative depth
      `H/t` as the divide, two rational ramps as a tent over
      spuelend/rollend/stossend, curl as the rollend share, the tube
      as length `1.6·H·w` and clear height `0.55·H·w` for camera,
      silhouette and surfer station; the door `meer.walze` reports
      rel, the type, the three shares, curl, tube measure and a value
      stamp — a flat sea reads spuelend and stands bit-exactly
      tubeless, twin calls report bit-identically, four gold stamps
      pinned; honestly: the WGSL mirror, the surfer station and the
      camera tap are left to the consumer strike, the scene pipeline
      is untouched, the idle image and all gold stamps stay
      bit-identical)*
- [ ] Drifters: small objects carried along by the flow (M8's
      particle path) — a leaf skims the surface, a heavy grain sinks
      slowly, density decides; released, advected and retrieved
      through the same doors that report the flow
      *(first strike landed 2026-12-24: the core `re_render::treiber`
      walks a drifter state (world position, depth, density) through
      the tick and taps the very same currents core the door
      `meer.stroemung` reports — full carry without slip, sink rate
      `sog + (dichte−1)·0.05` with buoyancy below 1, surface and floor
      catch whatever arrives there, status schwimmt, schwebt, sackt or
      liegt; the door `meer.treiber` releases, advects and reports
      state, velocity, sink rate and a value stamp — a calm field at
      density 1 sits bit-exactly still, twin calls report
      bit-identically, four gold stamps pinned; honestly: no inertia
      and no tumbling (documented), M8's particle path and the
      swimming consumer are left to the consumer strike, the scene
      pipeline is untouched, the idle image and all gold stamps stay
      bit-identical)*
- [ ] Beach sediment: the surge pushes sand and shells back and forth
      (bed load), breakers near a sandy floor kick plumes up
      (resuspension), and the plume settles slowly wherever the water
      calms, building the floor back up (coarse deposition, honestly
      marked as a coarse stage); the concentration field *is* the
      turbidity — one truth, not two knobs
      *(first strike landed 2026-12-24: the core `re_render::sediment`
      holds the reckoning in house arithmetic — breaker weight as
      `rollend + stossend` out of the very same tube tent (no second
      divide), supply `0.35·sand·b·H` (rock stirs bit-exactly
      nothing), settling `0.5·(1−min(1, current/0.25))`, the steady
      solution `resusp/(resusp+settle+0.15)` as concentration always
      below one and bit-exactly zero on a flat sea, bed load
      quadratic in the push with a full-load cap, building-up
      `settle·konz`; the clarity `1−konz` is exactly complementary and
      the very number `meer.truebung` takes as 'klarheit' — one truth,
      not two knobs; the door `meer.sediment` reports all of it with a
      garment label (klar to sandbrei) and a value stamp, twin calls
      report bit-identically, four gold stamps pinned; honestly: a
      coarse stage — no card carried through time, no grain sorting,
      consumers hold the clock; the scene pipeline is untouched, the
      idle image and all gold stamps stay bit-identical)*
- [ ] Physically traced caustics (the M7 track): a dielectric material
      in the path tracer core and its WGSL mirror — Snell, total
      internal reflection, Fresnel; the bake then shows the true burn
      lines the real-time pass only approximates, parity tap for tap
      as always
      *(first strike landed 2026-12-24: the dielectric branch in the
      core `re_render::pt` — `refrakt` (Snell in vector form, total
      internal reflection as `None`) and `fresnel` (Schlick, fifth
      power by multiplication, end points bit-exact), an IOR table on
      the scene: a missing, `<= 1.0` or `NaN` entry = diffuse
      surface, the diffuse path stays BIT-EXACTLY the old one
      (parity guard); one dielectric step draws exactly one stream
      draw. The `sdf::trace` core now lets rays that start inside a
      body escape first — outside, the arithmetic is tap for tap the
      old one, the `sdf` mirror test stays green. Burn-line gates: a
      glass sphere gathers more than ten times the bare spot's light
      at its focus, and the focus sum stamps bit-identical from run
      to run (`9cca5d8262f94f67`); honestly: the WGSL mirror
      `pt.wgsl` does not follow yet — without an IOR table its path
      remains valid unchanged, tap-for-tap parity for dielectrics
      returns with the mirror; no editor door, the M7 track is core
      work)*
- [ ] Proof scenes: the **pot test** — pot, sloshing water (M14's
      solver), striped floor — where the surface movement must visibly
      swim the floor picture through the water, headless-comparable
      stamp pairs in both states; and the **beach test** — one breaker
      over a sandy shallow raises a sediment plume, the turbidity
      climbs, the water clears again as the plume settles, a
      run-to-run comparable stamp chain
      *(first strike landed 2026-12-24: the core `re_render::beweis`
      proves both scenes headless in house arithmetic — the pot samples
      the striped floor at the refracted place (`swim = slope · depth ·
      0.25`, the small-angle approximation), so still water shows the
      naked floor bit-exactly while M14's sloshing solver visibly bends
      the picture, with stamp pairs pinned for both states
      (`ea8e72bda425d325` calm, `4d808e62a53d5e93` slosh — read off the
      0.25 m stripes); the beach chain carries the plume through time
      (`k += (resusp·(1−k) − settle·k)·dt`) on the sediment core's very
      numbers, so ebb tide halves the concentration bit-exactly per
      step and the flood-then-ebb chain stamps `a922607bd58500f7`
      run-to-run identically; honest: this is the reckoning proof, not
      yet the window picture — the scene pipeline stays untouched, the
      idle image and all gold stamps stay bit-identical, the viewport
      hookup waits for its own step)*
- [ ] Room acoustics: reverb and occlusion zones so cave and field
      sound different without authoring luck, and a submerged mix
      when the ear goes under water — `route_reverb` (M8) is the
      seam it grows on (gap audit 2026-12-16)
      *(first strike landed 2026-12-24: the core `re_audio::raumklang`
      — reverb zones as circles carrying a preset and a share (the
      first zone that holds the ear decides, in list order, no
      guessing), occlusion by discs with rational chord damping
      (`1/(1 + lane·dichte)`, highs three times as hard as the
      whole; an unobstructed line returns bit-exactly one) and the
      submerged mix by depth: level falls, the one-pole coefficient
      turns sluggish, the reverb share climbs — at depth 0 the air
      values stand there exactly. The `Klanglage` hands its decay
      straight through `route_reverb` (M8), and the matching
      `Daempfer` passes every sample bit-exactly at pole 1. Gates:
      cave against field measured with the same impulse — the late
      tail throws more than ten times as much; the decision walk
      stamps bit-identical from run to run (`28f05129a9b59604`);
      honestly: mixer and editor door do not tap the core yet — the
      scene supplies geometry, the hookup follows in its own step;
      the existing audio gates keep running unchanged)*
- *Parked thoughts, not scheduled:* bubbles and fizz, rain dimples on
      still water, waving water plants, ice and freeze-over — each
      becomes a box once the ground under it exists.

## M26 — Destruction of all kinds: things that fall apart well ⬜

*Author's verdict 2026-12-12 (the user's demolition list): fell a tree
and it should fall the way wood falls, blow it up and it should burst
into splinters and branches; dent a car and it should stay dented,
then let the tank go; blast a wall out of a house or bring the whole
house down over its own load path; stone breaks to stone, glass to
splinters. Every fracture is deterministic (a seed picks the fracture
lines — same seed, same ruin), every door is a registry door — mouse
and agent destroy through the very same one. Builds on M22's joints
(hinges, tear-off; where M22 hasn't landed yet, tearing runs without
hinges) and on M14's water coupling (an impact is displacement, not
decoration). Scheduled behind M25 unless the author decides
otherwise.*

- [ ] Damage as a state, not a flag: material-tiered response at
      thresholds — wood splinters, stone spalls, metal dents and
      tears, glass shatters; damage accumulates visibly (the dent
      comes before the wreck) and is readable and repairable through
      doors
      *(first strike landed 2026-12-24: the core `re_physics::schaden`
      — damage as a sum, stage from thresholds: wood splinters at 0.25
      and breaks at 1.0, stone carries more (0.35/0.75/1.2), metal is
      tough (effect 0.45, break only at 1.4), glass is brittle: a blow
      under the threshold leaves bit-exactly nothing, one over it
      breaks at once; the dent comes before the wreck — the stage
      follows the sum and skips nothing under small blows. Energy
      splits into swallowed and passed (the rest keeps the body moving
      — M22's seam); repair lowers sum and stage, and for glass it
      honestly means swapping the pane; junk (NaN, negative) stirs
      nothing. Gates: the same blow answers differently per material;
      the wood stage chain 0,1,1,2,2,2,3...; chaining and stage walk;
      the decision walk stamps bit-identical from run to run
      (`cae311f1f008bd24`). Honestly: the `schaden.*` door is still
      missing — readability is prepared via `bericht`/`stufe_wort`
      (ASCII), seeded chunking lives in box 2)*
- [ ] Deterministic fracturing: chunked, seeded break — same object,
      same blow, same seed ⇒ same pieces; chunks are convex physics
      bodies carrying their material identity, culled through a
      debris-LOD so ruins cost less the longer they lie
      *(first strike landed 2026-12-24: the core `re_physics::zerbruch`
      — fragments as intersections of half-spaces: the box arrives with
      its six border planes, each break throws in exactly one more (the
      far side gets `−n`), so by construction the pieces never overlap
      and fill the object exactly. Which cut falls next, where it sits
      and how it lies is decided by the seed alone — the same blow
      sequence, bit-identical the same ruin. The cut plane anchors at
      the piece's center with a seeded offset capped at 0.45 of the
      shorter side so both halves breathe; the piece to cut is the one
      nearest the blow (without a blow: the largest volume). Corners
      and volume are reconstructed — plane triples as corners, a 2D
      hull per plane, the divergence theorem — all house arithmetic,
      bit-identical from run to run. `wurf` throws each piece away
      from the impact, speed falling rationally with distance;
      `als_brocken` hands over to the solver seam: mass-weighted
      cuboids carrying their `schaden` material, so every shard owns
      its own thresholds (honestly: the solver has no convex hulls yet
      — shape fidelity follows with its hull body). Gates: the same
      blow at the same seed stamps bit-identical, a different seed
      breaks differently; the volume sum holds at 1, 2, 5, 13 and 33
      pieces (nothing missing, none hair-thin); no corner escapes the
      box; speed falls with distance and never flies back at the blow;
      junk (NaN, negative) neither throws nor fractures. The fracture
      walk stamps bit-identical from run to run (`7e4b84400ee11c01`).
      Honestly: the debris-LOD (thinning old ruins) does not live here
      yet, and no door calls the fracture)*
- [ ] Trees: one saw cut sets hinge and felling direction; the trunk
      falls, cracks at the hinge, tears its roots out of the ground;
      explosives don't fell a tree — they shred it (trunk to
      splinters, crown to branch debris)
      *(first strike landed 2026-12-24: the core `re_physics::baum`
      — `faellig` reads the fate from notch, depth, back-cut height
      and wind: a clean fall along the notch (bit-exactly its normal),
      wind winning past `8·depth` m/s, a barber chair when the hinge
      line is too thin or the back cut sits below it, a jam with no
      bite; `wurzeln` weighs root hold ∝ radius³ against the tipping
      moment — when the ball tears, the hinge sits at ground level;
      `faellen` builds a real M22 world (ground, stump, trunk, hinge)
      and drops the tree until it lies — where the decision points,
      twins bit-identical; `explosion` shreds trunk and crown through
      `zerbruch::zerlege` — same seed, bit-identical splinters, force
      counts pieces, junk fractures to nothing. Gates: the fate splits
      across every threshold; the wind boundary holds at 2.6 and wins
      at 2.9; the notch direction is bit-exact; the fall lands and
      points at +x; roots hold at strength 10 and tear at 1; the blast
      stamps and more force shreds more. The felling walk stamps
      bit-identical from run to run (`edc3f0701f76b5fa`). Honestly:
      no door calls the tree; the trunk is a cuboid, not a tapered
      cylinder, and the crown a box; the chair simulates the hinge
      break as a harder kick — bouncing belongs to the contact seam)*
- [ ] Vehicles: damage walks from dent to total loss — doors rip off,
      axles break (M22's joints), a burning tank smokes and time-
      caps, and its burst is the next explosion in the chain
      *(first strike landed 2026-12-24: the core `re_physics::fahrzeug`
      — six parts (frame, two doors, two axles, tank) each carry their
      own `Schaden` account from box 1, mass per part: thin sheet takes
      more effect per blow; a ripped door (stage 3) still drives, a
      bent axle halves the speed, a broken front axle breaks the
      steering, two breaks or a frame break is total loss; the tank
      smokes from stage 1, ignites from stage 2 and counts down linearly
      at a fixed rate — at the bottom it bursts with a fixed pressure,
      and `uebergebe` makes the neighbour's tank the next explosion in
      the chain; a burst hull feasts on no more blows. Gates: the door
      tears and the wagon drives on; axles bend, break, hold; smoke,
      flame, bursting after ~20 seconds (1200 steps, twins bit-
      identical); the chain ignites B, nothing passes without a burst,
      and twins burn down bit-identical; junk (NaN, negative) stirs
      nothing; the report is ASCII and stable (`tuer_links=bruch`,
      `tank=geplatzt`). The vehicle walk stamps bit-identical from run
      to run (`8974072265f45e5a`). Honestly: the axles are not yet real
      M22 joints in the solver, and torn doors do not fly off — the
      handover to the solver seam follows; no smoke image, linear
      consumption)*
- [ ] Buildings: load paths are the model — every wall and beam
      knows what it carries; blast one wall out and only the span
      above falls, remove the stand and the progressive collapse
      walks the whole house down, floor over floor, into a rubble
      heap
      *(first strike landed 2026-12-24: the core `re_physics::gebaeude`
      — parts with own weight, load capacity and a support list;
      `lasten` passes load down in fixed Jacobi rounds (shared evenly
      across the living bearers, dead ones don't count) — bit-firm
      from run to run; `stuerze` blasts first, then counts round by
      round: whoever loses all supports or grows past its capacity
      falls, ordered by id — one wall out and only the span above
      falls, the stand removed and the progressive collapse walks the
      chain, floor over floor; `ueberlast` topples things even without
      a blast; ground-solid parts (junk or negative capacity) never
      break, junk weight counts 0, a support id into the void is no
      hold. Gates: every wall knows what it carries (105 on w2 at 60 —
      the overload names it); one wall out and only the span falls;
      the stand gone and the tower goes progressive [s1, s2, s3];
      overload without a blast throws the wall first, then the span;
      ground and junk don't break; the report is ASCII and stable
      (`e1=gestuerzt`). The building walk stamps bit-identical from
      run to run (`81a8150c12749c4b`). Honestly: no door calls the
      building yet; fallen elements are state, not flying bodies —
      `zerbruch` shreds them once the door arrives; there is no
      bending model here)*
- [ ] One explosion door: impulse with falloff, damage radii with
      material falloff, chain reaction into nearby tanks and
      stocks; the crater digs itself into M12's terrain through the
      very carving door the rivers already use
      *(first strike landed 2026-12-24: the core `re_physics::sprengung`
      plus the editor's crater door `sprengen.krater`. The wave:
      impulse `wucht/(1+d)` (rational falloff), damage radius scaled
      per material (glass 1.5 · wood 1.0 · stone 0.7 · metal 0.5),
      energy falling linearly — junk hits nothing. `detoniere` counts
      the chain: every tank whose hit would be stage 2 on its own
      damage account becomes the next wave itself, each target at most
      once, in wave order — `panzer_zuenden` strikes vehicle tanks
      directly (box 4), `traeger_sprengen` blasts building parts and
      leaves the collapse to `Gebaeude::stuerze` (box 5). The crater
      digs through the same carving machine as `wasser.carve`: etch
      profile `tiefe*(1-u^2)^2` over the distance to the impact,
      through the history, undo-safe; blast twice and you dig deeper;
      a dry crater writes no history. Gates: pressure falloff across
      every junk case; the material boundary — glass hit, metal not;
      the linear wave, impulse pointing away from the center; the
      chain lights A, B, C in wave order and dies below the
      threshold; the armor seam ignites only the neighbour; one blast
      takes out the stand and the tower follows; the walk stamps
      bit-identical (`7543126ade344ffc`). Editor gate: floor and slope
      parity with the river profile, a second blast deeper, double
      undo exact, dry crater and parameter junk answered honestly,
      twins leave a bit-identical relief stamp (535 gates).)*
- [ ] Rubble knows its material: stones stack and settle (coarse
      stage, honestly marked), splinters rot on a timer, metal
      parts stay where they lay; what falls into water becomes
      M25's problem — the splash, the wave and the wet are already
      M14's and M25's doors
      *(first strike landed 2026-12-24: the core `re_physics::truemmer`
      — the heap as the account of what stayed down. Stones stack:
      `hoehe` grows by `masse/flaeche`; at `SETZZEIT` (600 s) the heap
      settles exactly once by `SETZFARKTOR` (0.75) — a coarse stage,
      marked as such, not a creep model. Splinters rot on a timer:
      glass after 8 s, wood after 40 s (`rotzeit`), stone and metal
      never; metal lies where it came to rest, unmoved. Anything that
      falls below the waterline is handed to M25: `an_wasser` counts
      the hand-off and does not stack with the rest, while splash,
      wave and wet stay those doors. Junk still computes: non-finite
      mass or place lands nowhere, junk time steps leave ages alone,
      and `bericht` is ASCII and the same truth twice. Eight gates:
      every material knows its time, splinters rot on schedule, metal
      stays put, the stack and its single settlement, the water
      hand-off including junk, junk leaves the heap alone, the report
      is stable, and the walk stamps bit-identical (`08bbc55f8a02b2f4`).
      Honest gaps: the heap is an account, not a solver body pile —
      no contact geometry, no sliding; no door, the core sits in no
      scene yet; rot is counting, not strength lost in the material.)*
- [ ] Proof scenes: the demolition test — headless, deterministic —
      a tree falls toward the saw, the house walks down floor over
      floor, a tank chain goes off, a stone plunks into water and
      the surface answers with a rolling wave; run-to-run
      comparable stamp chains in every state
       *(first strike landed 2026-12-24: `re-editor` integration test
       `tests/abriss_beweis.rs` — six gates, twin runs bit-equal, pinned
       stamps: tree `7eb423f69ce8b2aa`, house `5ac3c0bcc8d66f05`, tank
       chain `2143325d924bb435`, wave `fc8e4c5ff20fc26a`, one chain over
       all four states `3db281740e89d7d8`. The stone hands off at M25
       (`an_wasser`) and M14 answers: the new adapter `FlachKarte::schlag`
       digs a crater into the sheet that springs back and rolls outward
       from the impact; dry land honestly refuses. Honest gaps: the
       windowed picture scene does not tap these numbers yet — it stays
       for the picture step, no image pin was touched; the strike is a
       volume crater, not a splash with foam or droplets.)*
- *Parked thoughts, not scheduled:* burning wrecks that stay
      burning, spreading fire, mud that sticks, deformation under
      tracks, re-usable structural frames for authored buildings —
      each becomes a box once the ground under it exists.

## M27 — Slow and sticky: fluids that refuse to splash ⬜

*Author's verdict 2026-12-12 (the paint bucket): some fluids refuse the
wave — paint moves even, slow and quiet, and thick oil piles up rather
than spreading thin. Physics sides with the observation: internal
friction (viscosity) turns every ripple into heat within milliseconds,
nothing survives the swing but the creep. Water is the borderline case
with hardly any friction, paint its opposite — so paint gets no
wave solver with a thickness knob but its own regime: creep flow as a
thin film, plus a substance table that also feeds colour, drying and
stickiness to materials. Scheduled behind M26 unless the author
decides otherwise.*

- [ ] Substance table as the source: water, oil, paint, honey, sludge —
      each with viscosity, density, surface tension, stickiness,
      drying time, colour; one door reads the set, one door applies
      it — mouse, agent and shader drink from the same source
       *(first strike landed 2026-12-24: `re_physics::substanz` carries
       the table — five substances with viscosity, density, surface
       tension, stickiness, drying time (null = never dries) and
       colour; every row is checked against its range and every
       refusal leaves the table untouched. In the editor it lives as
       one cell behind two doors: `substanz.lesen` reports the whole
       set with stamp `9d760f653e956f64`, `substanz.setzen` corrects
       one field (a negative `trocknet` declares it undrying). Eight
       gates. Honest gaps: the numbers are everyday approximations,
       not measurements; there is no panel yet, and the shader drinks
       once the thin-film solver follows.)*
- [ ] Thin-film solver (creep flow): layer depth as a field over wall
      and floor, spreading by h³ / viscosity — paint runs even and
      slow, honey noticeably slower, water sheers off at once;
      monotone decay is the test promise: no overshoot, no ringing,
      provable run to run
       *(first strike landed 2026-12-24: `re_physics::duennfilm`
       carries the solver — a field of layer depth over flat ground;
       per seam and step a fraction of the slope moves, and that
       fraction grows with the cube of the thickness (against a 1 mm
       scale) and falls with the viscosity. The quarter-per-seam cap
       is the whole promise: no crest rises above the highest before,
       roughness falls step by step, the amount stays bit-exact, and a
       pour never flows back. Five gates: amount fidelity, monotone
       decay, the viscosity ordering (water > paint > honey after 80
       steps), junk refusal, bit-identical twins. The table from box 1
       is the source — `Film::aus_substanz` drinks the same viscosity.
       Honest gaps: the film lies on the floor; the wall-and-floor
       field and the door into the scene follow with the drops (box
       3); the thickness scale is a house measure, not a measurement —
       in bare SI metres the cube would be numerically dead.)*
- [ ] Drops, runs, sticking: droplets crawl down walls, draw trails,
      gather in corners; splashes tint materials (M16), the skin
      dries over time and falls silent — what is dry stops flowing
      and holds what you touch
       *(first strike landed 2026-12-24: `re_physics::tropfen`
       carries the wall — a column of rows, each pushing at most half
       its flowing content one step down, speed growing with the cube
       of the thickness and falling with viscosity. Trails stick
       where liquid passed: a tenth of the highest level it ever
       carried, scaled by the table's stickiness, never washes away;
       paint draws a legible route, water almost none. The bottom
       corner gathers, and `in_film` hands off to the floor like M25.
       Rest brings skin: what went untouched for 120 s stops flowing
       and holds still what stands in it — fresh supply softens it
       again. Six gates: creep and amount fidelity, trail ordering,
       skins, corner gathering with floor hand-off, junk refusal,
       bit-identical twins. Measured, not invented: water crosses
       2.4 m of wall in 35 s, oil in 1618 s, honey in about ten
       hours — paint stalls on the way, because the cube of the
       thinning film brakes it out. Honest gaps: a single-lane
       column, no floor plan; splashes and tinting M16 materials
       follow with the door into the scene.)*
- [ ] The honest two-regime border: the lake makes waves (M14's
      solver), the film does not (this one); a bucket into the lake
      is an impact with a wave (M14's box 5c), a bucket onto the
      floor is a film with a rim; where they meet (paint into the
      puddle) they trade through source and sink doors, never a
      shared wave stock
       *(first strike landed 2026-12-24: `re_editor::ufer` sets the
       border — one lake and one film on the same footprint, two
       regimes, no shared stock. A bucket into the lake is M14's
       strike (trough, rolling wave); the same bucket onto the floor
       is box 2's film (creep, never a trough, the crest never grows).
       The trade runs through two doors that know only mass:
       `FlachKarte::giessen` (source door — no pulse, no faces, only
       the level rises, under the one-metre cap) and `FlachKarte::zapfen`
       (sink door — the level falls, the bed is never pierced);
       `Ufer::abfliessen` and `Ufer::schaepfen` run them: the receiver
       is asked first, the sender yields only then — every refusal
       leaves both worlds bit-identical. Six gates: one bucket two
       regimes, the source door quiet and true to the amount (only
       that one cell rises, faces stay zero), the sink with its bed
       guard, no shared stock (while the lake sloshes 400 steps after
       a strike, the film still holds exactly the poured litres),
       junk refusal, bit-identical twins. On the film side, new:
       `Film::leeren` — empty one cell, reporting its amount (a gate
       in re-physics). Honestly: the doors are explicit, no automatic
       flooding; the stamped proof scene follows as the last box.)*
- [ ] Proof scene: the paint test — headless, deterministic — poured
      paint spreads without a single ripple (energy decay monotone),
      a control drop of water rings on the same floor, paint from a
      height folds as it lands; stamp chain of film field and decal
      list, comparable run to run
       *(first strike landed 2026-12-24: `crates/re-editor/tests/
       farbe_beweis.rs` proves it headless — four gates on one footprint:
       the same bucket (2 litres) rings on the lake — at least four sign
       flips at the observer, crest and trough — while its twin creeps as
       a film on the land, its crest never growing past the rounding
       truce (1e-9 m); poured paint spreads without a single ripple —
       roughness and crest fall monotonically, the amount stays bit-true;
       a stream from a height folds — measured 2.6 mm against 1.0 mm for
       the timed trickle of the same 800 µl — and once it runs dry the
       fold decays monotonically, the film knows no ringing; plus the
       pinned stamp chain of the whole film field and the decal list
       (every cell over 10 µm, in footprint order) — `4f31d4e54f082af8`,
       identical run to run. Honestly: a core proof so far, no scene
       doors yet for film, wall or shore, and no picture scene in the
       window — no image pin touched; those follow with the doors.)*
- *Parked thoughts, not scheduled:* the rope-coiling effect (honey
      braids as it piles), oobleck (solid under a blow, liquid at
      rest), colour mixing on the floor, slime trails that grip,
      glowing lava cooling to stone, paint flaking with age — each
      becomes a box once the ground under it exists.

## Sound kit — the audio era ⬜

*Author's ask 2026-12-14, mid box 4: 3D objects have a door and a
forge — how do music and sound effects come to be? Everything below
is pure CPU-DSP (`re-audio`) and shares no pixel with the image
stamps; the three ways that already exist — synthesis events (sine,
sweep, deterministic noise), WAV import (`audio.sample.lade`) and
the agent doors (`audio.ai.generate`, `audio.ai.music`) — stay as
they are and only grow further. Runs after the material era (M16);
the exact slot picks itself before the tour (M28).*

- [ ] Waveforms and envelope: sawtooth, square and triangle beside
      the sine; a real ADSR (attack, decay, sustain, release) as
      named patch fields — deterministic f32 arithmetic, the same
      clamp discipline as `audio.event.add` *(first strike
      landed 2026-12-24: the core `re_audio::wellen` ships sawtooth,
      square and triangle as piecewise-linear pulses on phase 0..1
      and the four named fields as a piecewise-linear curve; `ton()`
      merges pulse, level and gate point by point in f32 — no
      transcendental at all, twin runs mix bit-identical.
      `audio.event.add` and `_set` take `attack`, `decay`, `sustain`
      and `release` (seconds clamp to 0..=10, sustain to 0..=1,
      non-finite values fall back to the pass-through curve), the
      patch (`audio.ai.*`) knows all eleven fields and `audio.get`
      reads the curve back; forms with a named curve swap the 5 ms
      edge ramp for the ADSR, while old documents without the four
      fields stay bit-identical on the legacy path — five core gates
      and four door gates stand watch. Honest leftovers: the shapes
      are not bandlimited — high frequencies alias as plain step
      functions — and the panel does not draw the curve yet.)*
- [ ] A note lattice: a `note` field (semitone → Hz) plus scale and
      quantization helpers, so `audio.ai.music` can write melodies
      and chords instead of bundles of single tones *(first strike
      landed 2026-12-24: the core `re_audio::noten` gives the comb
      teeth 0..=127 as Hz — 69 = A4 = 440 Hz, octaves are exact
      bit-pattern powers of two, twelfths sit in a learned table,
      and log and pow are never asked; `schnappe` snaps semitones
      into a scale (chromatic, major, minor, pentatonic, blues; ties
      snap down), `naechster_halbton` searches the nearest tooth, and
      `raster_zeit` rounds times onto steps. Five core gates watch
      anchors, monotony, snapping, the search and the twin-run
      ladder, three door gates the wiring: patch and doors
      (`audio.event.add`/`_set`, `audio.ai.*`) take `note` and let it
      overrule `freq`, `audio.get` reads the tooth back, and the
      music door can snap its whole bundle into a `skala` and raster
      lengths onto a `raster` — with no note given, the search finds
      the tooth. Honest leftovers: the tooth is carried, not drawn;
      chords stay bundles of single events, and the sequencer's note
      grid arrives with Kiste 3 (the tempo document).)*
- [ ] A tempo document: BPM and a step/bar grid as data — arranged
      music instead of tone bundles; the sequencer's audio keys
      ride the grid, twin-run determinism proofs as everywhere *(first strike
      landed 2026-12-24: the tempo core in `re_audio::noten` breathes
      without transcendentals — `schlag_zeit` divides 60 by the tempo
      (clamped to 20..=300, garbage falls back to the house tempo 120),
      `stufen_zeit` cuts the beat into 1..=16 parts,
      `schlag_zu_zeit` rides beat numbers onto the time axis, and
      `zeit_auf_stufe` planes times onto the next grid step; two core
      gates watch the anchors, the clamping and the twin run. The
      audio document carries the `tempo` field (bpm, beats, steps;
      default 120/4/4 — legacy documents without the field keep
      breathing like the house), the door `audio.tempo.set` sets each
      field singly, clamps, and reports the seconds (beat, step, bar
      length) back, `audio.get` reads the tempo along, and
      `audio.ai.music` may take the document's grid step as its
      length raster via `takt_raster`. The sequencer door
      `seq.key.set` rides along: `schlag` (a beat number) overrules
      `t`, and `rastern` planes the time onto the step — three
      editor gates watch the breathing, the undo and the riding.
      Honest leftovers: the panel does not show the tempo yet, the
      music door still writes single events (chords remain bundles),
      and a click-arranger is missing.)*
- [ ] Effects workbench: sound effects baked from recipes (tone and
      noise share, gliding frequency, damping, wobble, envelope) —
      the game calls named recipes, player and agent forge their own,
      and the same seed bakes the same sound *(user order 2026-12-24,
      after Kiste 3; first strike landed the same day: the core
      `re_audio::effekte` brews nine clamped numbers into frames —
      SplitMix64 rolls the noise, piecewise-linear oscillation,
      one-pole damping, wobble tremor and a triangle envelope, no
      transcendental in sight; five core gates watch the stock, the
      length and the bounds, the seed, the garbage and the damper.
      The audio document carries its own recipes as data (`rezepte`,
      legacy documents only know the stock); through the doors the
      game calls them: `audio.sfx.list` shows the stock (click, step,
      hit, explosion, hum, beep, splash, sweep) and the own recipes,
      `audio.sfx.set` bakes or revises one field by field — garbage
      becomes house measure, undo takes every step back —, and
      `audio.sfx.play` rides the voice live (the same seed bakes
      bit-identical). `audio.get` reads the own recipes along.
      A second strike landed the same day: the panel carries the
      workbench — the name field and the bake button go through
      `audio.sfx.set`, and clicking a recipe row rides it live
      through `audio.sfx.play`; one clicking gate watches the
      warning, the baking and the ringing. Honest leftovers: the
      recipes live as live doors and the panel workbench — the
      offline mix, the sequencer's audio keys and the AI patch
      track do not know them yet.)*
- [ ] The mixing desk: the mixer's knobs through the door — speed
      and pitch, a reverb send, a target bus, and delayed playback
      *(user's order 2026-12-24, after box 4; first strike landed
      the same day: the core gives every voice a pre-fade reverb
      tap with `VoiceCmd::hall` (0..=1, clamped, garbage falls dry;
      three core gates watch bit-identity at zero, an audible tail
      and the clamping). The editor's mixer boots with a reverb bus
      (house decay 1.2 s), and `audio.bus.add` and
      `audio.bus.gain.set` now mirror onto the live rail — document,
      desk and ear see the same names, and `audio.get` lists the
      living buses. `audio.sfx.play` takes the whole row of knobs:
      `speed` (0.25–4, pitch and tempo at once), `hall` (0–1),
      `bus` (unknown names are refused with the way named) and as
      an offset `verzoegerung` in seconds or `schlag` in beats,
      which the document's tempo mints into time (the baton
      outvotes the stopwatch) — the offset lies in as silent frames,
      so the mixer learns no new state. Two editor gates watch the
      knob row and the baton. Honest leftovers: the panel's
      workbench does not know the knobs yet; that the offline mix
      built no reverb bus and events still rang dry, box 7 takes
      up for the reverb.)*
- [ ] New arts for effects: reverse, echo, saturation and filters
      *(user's order 2026-12-24, landed the same day as the second
      strike: the core brews five arts over finished frames in
      `effekte.rs` — `ruckwaerts` (reversal), `echo` (a tail with its
      own delay, its length counted by an integer loop instead of a
      logarithm and capped at eight seconds), `saettige` (a
      piecewise soft-clipper with a knee), `tiefpass` and `hochpass`
      (a one-pole follower whose corner is `x/(1+x)`, no exponent).
      Every art leaves the frames untouched at its neutral number;
      three core gates watch the reversal, the darkening paths, the
      echo tail and garbage falling back to neutral. The door
      `audio.sfx.play` hands the arts through: `ruckwaerts`, `echo`
      (with `echo_zeit` and `echo_ruck`), `sat`, `pass`
      (`tief`/`hoch`) with `pass_hz` — in the order saturation,
      filter, echo, reverse, before the start offset; one editor gate
      checks that neutral arts leave the frame count and the peak
      bit-identical. Honest leftovers: the recipes do not carry the
      arts yet (nine numbers they remain), the panel does not show
      them, and the offline mix knows no arts — the reverb half of
      that follows with box 7.)*
- [ ] Tuning and sidechain: autotune as a grid in the recipes, reverb
      on document events, sidechain ducking on the buses
      *(user's order 2026-12-24, landed the same day as the third
      strike: the core gives a recipe a grid through `stimmton`
      (0..=1, clamped) and `stimmung` (a table from `noten::SKALEN`,
      None stays chromatic), applied by `backen` before it bakes —
      `schnappe` climbs the steps in integers, no transcendental; two
      core gates watch that 437 Hz at full tune bakes bit-identical
      to a plainly called 440, that half a tune still stands crooked,
      and that the major table pulls 466 Hz onto the 440. The
      editor's recipe carries the tune as data: `stimmton` and
      `stimmung` (a name, a table, house default chromatic),
      `audio.sfx.set` takes both and refuses invented names by name,
      and old paper without the fields stays free and chromatic.
      Second stroke: every event gains `hall` (0..=1) through
      `audio.event.add`, `_set` and the AI patch (thirteen fields),
      and the offline mix only raises the reverb zone when an event
      truly wants the room — dry old documents mix bit-identical.
      Third stroke: the bus carries the sidechain (`key`,
      `threshold`, `ratio`, `attack_ms`, `release_ms`), the new door
      `audio.bus.duck.set` mirrors it onto the live rail (the echo
      reports `live`), `audio.get` shows the ducking on the bus, and
      nobody is its own key. On the way, every new bus now hands its
      weighted self to the master — without that tap the sound used
      to vanish inside it. Four editor gates and two core gates
      watch; re-audio counts 108, re-editor 566. Honest leftovers:
      the tune works in the own recipes, not on the live throw
      (`audio.sfx.play` has no tune knob), the panel shows neither
      grid nor ducking, and the door's live mirror — like
      `audio.bus.add` (box 5) — does not roll back under undo.)*

## M28 — Final: the demo tour — a day in the port ⬜

*Honour box and the closing card of this era, booked December 2026
(user's wish) and moved to the close by the author on 2026-12-13: the
showcase is not raw-build work. It starts once the engine and the
content milestones are through, so it shows a finished house rather
than scaffolding. The tour is an interactive showcase — "a day in the
port" — that walks nearly every system end to end and proves the
parity doctrine with the same content: what the mouse shows, an
agent can rebuild door by door.*

- [ ] The opening: the project's intro sequence is written by
      `seq.ai.direct` from one sentence; crossed signal keys hand
      chapter changes to gameplay (`signal.poll`) *(first strike
      landed 2026-12-24: the whole chain runs door by door and is
      measured — a model writes the intro sequence from one sentence
      over `seq.ai.direct` (a camera track and a signal track with
      chapter marks), playback rides the marks, `signal.poll` hands
      each chapter change to the gameplay exactly once and leaves the
      box empty afterwards, and undo takes the whole opening back;
      one gate watches the chain. Honest leftover: this is the
      mechanism proof, not the show itself — the port's content
      (terrain, water, nav, VFX, material, score) and its chapters
      arrive with the following boxes.)*
- [ ] The world: one M12 terrain seed plus landscape paint and M14
      water — the same port on every machine
      *(first strike landed 2026-12-25: the core `re_editor::hafen`
      welds the three truths into one place — the real M11/M12 value
      noise (`terrain::rauschen`, four octaves) forms the land, a
      seed-independent bowl carves the harbour basin, and the quay
      ring stands planed at half a metre over the waterline on every
      seed alike; the real M14 solver (`flachwasser::FlachKarte`)
      fills the basin to the line and runs it — still water stays
      bit-exactly still, a source pulse walls, and every dry cell
      keeps its surface at exactly zero through the whole run
      because the solver knows land only as wall; landscape paint is
      the first matching rule in one list (Kai, Grund, Fels, Strand,
      Wiese), so the same seed paints the same port (`tests in
      hafen.rs`: 7 gates, byte-level re-runs identical). Honest
      leftover: this is the reckoning proof, not yet the tour's own
      scene — no editor door and no viewport wiring yet; the tour
      assembles world, locals and look in the following boxes)*
- [ ] The locals: nav patrols and behavior graphs; audio cues from
      the cutscene wake the watch
      *(first strike landed 2026-12-25: one gate chains the locals
      end to end on the real doors — a guard sleeps beside a nav grid
      whose wall the A* refuses to punch through, the opening's audio
      key fires through cutscene.tick into the live engine, gameplay
      hears it in `audio.get` and lights the blackboard, and from
      that tick on the behavior graph walks the patrol around the
      wall to the quay point; every sampled step keeps off blocked
      cells and two machines replay the round bit-identically, track
      included (re-editor lib: 574 gates). Honest leftover: one
      guard, one leg, one cue — patrol loops that alternate
      waypoints and hearing that decays with distance await the
      tour's own scene)*
- [ ] The look: VFX graph (sparks, fog) and the material node graph
      (varnished hull) edited live in the panels, on camera
      *(first strike landed 2026-12-25: one gate films the live
      re-edit on the moving shot — the camera rides its two-key track
      while the spark emitter is rewired to a ten-fold rate through
      `vfx.node.set` (preview restarted, the ledger shows more
      sparks), the hull is varnished by one `material.node.set`
      (evaluated roughness drops, the compiled WGSL changes, undo
      restores the old gloss), and the fog field is dialled denser
      through `nebel.strahl` (strictly lower transmittance, the stamp
      bit-stable); the camera never stalls for an edit and lands on
      the last key, and two machines log bit-identical ledgers
      (re-editor lib: 575 gates). Honest leftover: the panels and
      this chain share doors, not a screen — seeing the edits in the
      viewport (render pins of the tour shot) and fog fields carried
      by scene documents await later boxes)*
- [ ] The handoff: a mid-scene cutscene, Esc skips, gameplay resumes
      through the same doors; the profiler panel stays on screen
      *(first strike landed 2026-12-25: one gate plays the handoff on
      the real doors — a guard patrols while the profiler counts, a
      mid-game cutscene takes the camera and hides the surface, the
      world keeps ticking through the same doors behind the veil
      (profiler frames, behavior ticks, the hand-off signal waiting
      in the box), Esc lands the final pose, clears both locks and
      fires no edge afterwards, and gameplay resumes through those
      very doors: new waypoint, the guard walks, the game steers the
      camera again, the profiler honestly reports all eighteen frames;
      two machines log bit-identical handoff protocols (re-editor
      lib: 576 gates). Honest leftover: the app still surrenders the
      profiler panel to the cutscene's ui flag — keeping it pinned on
      screen during the veil is app-side polish; the in-game Esc key
      already routes through cutscene.skip)*
- [ ] The film: the very same sequence frame-baked through
      `re-offline` and cut to video — deterministic, byte-identical
      on rerun *(first strike landed 2026-12-25: `bake::schneiden`
      frames the raw images of every bake into an uncompressed AVI
      (RIFF, RGB24-`00db` chunks, `idx1` index) — pure byte
      arithmetic, no new dependency, so the cut is bit-identical on
      every machine; the `seq.bake` door takes a `film` order and
      `re-offline frames` grew `--video`, the manifest reports the
      strip under `video`; four lib gates prove head and pixel truth
      against the PNG frames, bit-faithful reruns and door-kernel
      parity down to the strip (re-editor lib: 580 gates), and one
      integration gate drives the real `re-offline` binary twice
      over a tour document: frames, manifest and `film.avi`
      byte-identical, and without the order no strip. Honest
      leftover: the strip is raw RGB24 — a compressed codec would
      need a real encoder and stays out — and it carries picture
      only, sound follows with the score)*
- [ ] The proof: an agent rebuilds the whole tour over the registry
      alone, no mouse — and the tour exports itself as a project
      sheet from the workspace *(first strike landed 2026-12-25: a
      `re-tour` plugin hangs three doors on the seam — `tour.bauen`
      paints the harbour from one seed through the Kiste-2 kernel
      (ground, paint, still basin depth, three FNV stamps),
      `tour.blatt` exports the built port and the active sequence
      into the project sheet as `tour.hafen` and `tour.folge` (a
      `project.save` lays them in the workspace), and `tour.reise`
      rebuilds the whole tour from the sheet alone, nailing each
      stamp against the sheet and failing honest on a stray one;
      three gates prove two independent agent runs write bit-identical
      protocols and byte-identical `.wbproj`, that a foreign world
      loads the sheet and re-runs the tour home to the very same
      sequence, and that every door refuses without its predecessor
      (re-editor lib: 583 gates). Honest leftover: the sheet carries
      world and sequence, not the people or the look — behaviour and
      material rides await their own tour keys; the agent here is the
      scripted door sequence, an LLM hand on the wheel awaits the
      system provider)*
- [ ] The score: adaptive music — layers and re-sequencing so the
      tour's mood follows the play (gap audit 2026-12-16) *(first
      strike landed 2026-12-25: a `re-partitur` plugin stacks mood
      **layers** of loop events over the live mixer — `partitur.setze`
      arranges layers (event, gain, signal, crossfade seconds),
      `partitur.start` throws the opening layer in, `partitur.signal`
      re-sequences on a gameplay signal and the mixer paints both
      ramps (fade-in and release, bit-identical on every machine),
      `partitur.stand` reports which layer sounds, and `partitur.blatt`
      exports the score into the project sheet (`partitur.schichten`)
      so `project.save` carries it in the `.wbproj`; four gates prove
      the stage answers signals, the score wanders home through a
      foreign world's sheet, two runs stand bit-identical, and every
      door refuses without its predecessor (re-editor lib: 587 gates).
      Honest leftover: the score is crossfade-only — no beat-synced
      re-sequencing (tempo-locked layer entry awaits the tempo
      document's beat clock inside the door), and the sheet carries
      the score's shape but not the audio document itself, so a
      foreign world must own the loop events)*


## M29 — The online build-out: matches that survive the internet ⬜

*Gap audit of 2026-12-16 against Game Engine Architecture (4th ed.),
author's course: M9 proved the wire and the dedicated server; what
competitive play still needs rides behind M28 as this era's tail —
every post keeps the doctrine, deterministic twins and registry
doors.*

- [ ] Client prediction and rollback: hide latency without touching
      determinism — twin runs replay one match byte-identical on
      both ends *(first strike landed 2026-12-24: `re_net::rollback`
      carries the mechanism — a tick-grid step over a foreign step
      function, ahead-predicting with last-known inputs counted as
      guesses, rewind-on-late-input re-stepping from the input's
      tick to the tip with the same mechanism, `confirm` healing a
      wrong tick and re-sealing forward past the tip, an honest
      `window` whose stale counter means a run never panics over a
      time-barred correction; truth tables are `BTreeMap`-sorted,
      so a re-run bakes bit-identical (`tests/rollback.rs`: host
      twin and rewind-carrying client twin end byte-identical at
      the tip; docs/netcode.md §8). Honest leftover: this is the
      mechanism proof — the input stream does not yet ride real
      `frame` packets in and out of a live session, and no game
      drives it yet)*
- [ ] Matchmaking and lobbies: session discovery, join and leave,
      encrypted sessions
      *(first strike landed 2026-12-24: `re_net::lobby` carries the
      mechanism — sessions in a `BTreeMap`, listings canonically
      sorted by (name, id) so a re-run bakes bit-identical answers,
      a monotonic-`seq` journal that rejected attempts never dirty,
      owner-departure closing the room, secrets compared in constant
      time but honest about what they are: a doorstep, not
      encryption (`tests/lobby.rs`: 8 gates; docs/netcode.md §10).
      Honest leftover: real session encryption is deliberately not
      hand-rolled here — it needs a crypto decision this crate
      cannot take under ADR-0006. Follow strike landed 2026-12-25:
      the skin rides the live wire — the `Host` owns a `Lobby` and
      serves `TYPE_LOBBY = 0x0A` frames from helloed clients, one
      JSONL line in, one stamped with the journal's `folge` out, so
      rejections never dirty the journal and a command sequence into
      two fresh hosts answers bit-identical (`tests/live.rs`;
      docs/netcode.md §12). Honest leftover: a Rust-host extension
      only — the Go `netd` has no lobby commands on its stdin yet,
      and a pre-hello anonymous matchmaking plane is not this box)*
- [ ] Gameplay replays: record the input stream, replay it
      byte-identical — M21's statistics seams feed the scoreboard
      *(first strike landed 2026-12-24: `re_net::replay` carries the
      `RPL1` container — magic, game name, tick rate, the §8 input
      stream canonically sorted by (player, tick), and a hand-made
      FNV-1a tail that catches corruption, not a forger; strict
      decoders (wrong magic, cuts, rest, lying lengths, duplicate
      rows, tick zero are errors), `fahren` steps a recording through
      a `Replica` punctual as a host, and the gates pin golden bytes,
      bit-identical re-bakes and the proof that the recording replays
      the live match's full state track, tick by tick
      (`tests/replay.rs`; docs/netcode.md §9). Follow strike landed
      2026-12-25: the recorder lives in the host — every accepted
      avatar move is kept as `(session, tick)` → frame body at the
      tick it drives, last move of a tick wins, `Host::aufnahme`
      hands out the sorted stream and `Host::nachspiel` bakes it as
      `RPL1`; replaying that recording through a `Replica` ends the
      two avatars at the host's exact positions, and
      `re-dedicated --record PFAD` writes the file at the run's end
      (`tests/live.rs`, e2e gate in `tests/e2e_dedicated.rs`;
      docs/netcode.md §12). Honest leftover: the M21 scoreboard
      seams are not wired yet — a recording carries no match
      results)*
- [ ] VoIP: voice over the session; capture already lives in
      `re-audio` (`mikro`)
      *(first strike landed 2026-12-24: `re_net::voice` carries the
      mechanism — a PCM16 `VoiceFrame` wire on the crate's varints
      (strict both ends) and a pull-driven `Empfang`: no clock, no
      thread, so a run replays bit-identical; reorder recovery in a
      `BTreeMap` window, `spaet`/`doppel`/`rand` discards counted, a
      missing frame concealed with a fade-out and the return faded
      in, double conceals silent, the run starting at the lowest
      arriving `seq` (`tests/voice.rs`: 9 gates; docs/netcode.md §11).
      Honest leftover: no audio codec by design — hand-rolling one
      breaks ADR-0006, and a codec choice (or a system service) must
      come from elsewhere; capture from `re-audio`'s `mikro` is not
      wired to the session yet, and echo cancellation and
      silence-suppression have no strike here)*


## M30 — Background kitchen: cooking shaders while the game plays ⬜

*Author's wish of 2026-12-23 (observed on a neighbouring PC: God of
War — Episode Day spends a good quarter hour compiling shaders on
first launch on a 16-core machine, and the number grows with every
title that leaves its PSO pre-cook to the player). The engine
builds its own share: roughly 64 shader entry points — yet every
pipeline is still created eagerly on the calling thread
(`deferred.rs` alone builds sixteen at init), and new material
variants are cooked by the frame thread itself (`pipe_graph` in
`lib.rs`). The kitchen takes over: at boot only what the first
picture needs — the rest simmers on the plates in the background
while the game is played.*

- [ ] Pipeline registry and async larder: register pipelines as
      specifications (WGSL + layout + priority) and compile them
      off the frame thread; the render path draws what is ready
      from the larder and otherwise draws the cheap fallback
      pipeline — switched in sharp at the next frame; priority
      queue: boot set, visible, predicted, rest. Idle image and
      evidence stamps stay bit-identical — pin runs drive the
      kitchen synchronously
      *(first strike landed 2026-12-24: `re_wgpu::kueche` carries the
      mechanism — a `Rezept` spec with a hand-made FNV-1a `praegung`,
      a stage-ordered queue (boot, visible, predicted, rest) cooked
      `budget` plates at a time in canonical order, `waehle` answering
      the render path with sharp-or-fallback, a `sync` pin-road that
      cooks a registered stamp immediately, and a carried-in cook
      step the kitchen never invents — so gates run without GPU and
      without a clock, and a poison counts `gescheitert` with its
      `grund` and never re-enters the queue (`tests/kueche.rs`: 8
      gates; docs/rendering.md §12). Honest leftover: the mechanism
      is not yet the wiring — `pipe_graph` and the eager init
      pipelines do not register through the kitchen yet, no
      background thread drives `abeite`, and the cheap fallback has
      no shader of its own yet; pin runs stay synchronous and
      bit-identical meanwhile)*
- [ ] Two-stage storage: anchor naga's WGSL→SPIR-V output above the
      shader stamp in a cache directory (second launch: no
      translation work of our own), and make the driver cache a
      deliberate choice (Mesa `MESA_SHADER_CACHE_DIR`, vendor
      Vulkan paths) — honestly documented for what the driver
      remembers and what it does not
      *(first strike landed 2026-12-24: `re_wgpu::einwecker` carries
      the mechanism — a stamp-keyed can in the cache dir whose strict
      format (magic, schema, marker, length, content, FNV-1a) makes a
      torn or corrupted can always a discard, never a lie; atomic
      writes via `.part` plus `rename`; plate misfortune counts
      `io_fehler` and still hands out the content — the kitchen must
      not fail at packing; cans above the cap translate but never
      store; and `setze_treiber_caches` bends Mesa's
      `MESA_SHADER_CACHE_DIR` into the chosen root
      (`tests/einwecker.rs`: 8 gates; docs/rendering.md §13). Honest
      leftover: the render path does not yet pass a real naga
      translator through — the translation step is carried in, and
      its wiring awaits the kitchen's own strike; vendor paths beyond
      Mesa are documented, not driven)*
- [ ] `grafik.vorwaerme` door: the game tells the kitchen what the
      next cell needs (materials, doors, weather); prediction is
      fed by streaming; opt-in, mouse and agent through the same
      door
      *(first strike landed 2026-12-24: `re_wgpu::vorwaerme` — one
      door, one command set, so mouse and agent press the same
      `Befehl`s; opt-in (closed until `Ein`, refusals change nothing
      but a counter); hard name/count/cell caps turn lying reports
      into a `Vorwand`, never a hint; reports per cell merge as
      sorted sets with last-weather-wins; `vorhersage` lays the need
      out canonically and `spuele` carries it into the kitchen at
      stage Vorhergesehen — behind the boot set, and never a stamp
      twice; `vergisst` caps old cells off as streaming moves on
      (`tests/vorwaerme.rs`: 8 gates; docs/rendering.md §14). Honest
      leftover: the door is the mechanism, not yet a caller —
      `re-editor` and the streaming layer do not press `Melde` yet)*

## Giants and parked thoughts — not scheduled ⬜

*Ideas from the notes with a feasibility verdict of 2026-12-10
but no date; each becomes its own milestone when the ground
carries it.*

- [ ] Seamless flight from surface to orbit: needs an anchoring
      rework for million-metre coordinates — big, possible, later
- [x] Destruction and fracture — left this list when M26 was booked
      (author's verdict 2026-12-12); a scheduled milestone now, not
      a giant
- [ ] Lip sync: viseme tracks in the sequencer fed by the voice
      doors — authoring work, pairs with the M16 era
- [ ] Genre hosting (RTS to MMO, space trade empires): the
      engine stays genre-neutral — this lives in scripting and
      netcode when multiplayer opens, not in engine features
- [ ] Rejected on purpose: MetaHuman-style digital humans — a
      content ecosystem, not an engine door


## Releases — the ladder to 0.9.0 ⬜

*Author's release course, decided 2026-12-10: every finished era
gets a version tag, and the last one is the first release people
can genuinely work with.*

- [x] v0.3.0 — tagged out 2026-12-13 when M14 came through: the
      water era complete, hardened by the security & bug phase
- [x] The security & bug phase fixed on top of v0.3.0 and shows
      itself on the front page — the fresh README (M16's front-page
      box) names the phase and its standing guards beside the
      running milestones; stability work deserves to be seen, not
      hidden in changelogs
- [ ] v0.4.0 through v0.8.0: the content-era milestones in between
      tag as they land, in number order (M16, M17, M18, M19, M20,
      M21 …), with M28 — the Final — as the era's own closing tag
- [ ] v0.9.0 — the first real release: the editor opens with base
      shapes, materials and surfaces carrying REAL base textures
      for every surface — authored assets (ComfyUI generates them
      upstream, the engine imports them through the doors,
      checksums pinned), deliberately NOT procedural; a newcomer
      can start working the day they boot


---

*Update discipline: every merged feature flips its checkbox in this
file and its twin [roadmap.de.md](roadmap.de.md) in the same commit.*
