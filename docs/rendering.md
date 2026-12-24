# Rendering and effects pipeline

English | [Deutsch](rendering.de.md)

Plan of the visual engine: from the current rasterization (M1) through
modern pipelines to ray/path tracing. All under one roof: HDR pipeline
throughout, every stage swappable, the fallback chain downward always
playable — even in the browser. Quality decisions are designed for the
primary target — current desktop PCs with 8–16 GB VRAM
([ADR-0005](adr/0005-primary-target-desktop.md)) — and scaled down
from there, never up from a weak device.

## 0. Foundations carried by every stage

* **HDR pipeline:** scene values physical (nits), tonemapping (ACES,
  AgX as alternative curve) as its own post pass, exposure automatic
  with eye adaptation and manual override.
* **Temporal data mandatory from M5:** depth and motion-vector buffers
  are part of the pipeline because upscalers, GI, reflections and
  reconstruction build on them.
* **Quality-tier system:** every feature reports which tier (WebGPU /
  deck/integrated / desktop / desktop+RT) it needs; the project
  renderer assembles a pipeline profile from that.

## 1. State M1/M2 (rasterization V1) — ✅

* Forward+ with clustered lights, cascaded shadows, post chain (bloom,
  tonemap), glTF materials; offscreen and window over
  `GfxBackend`/wgpu (Vulkan/Metal/WebGPU, DirectX via wgpu).

## 2. Pipeline V2 (M5) — deferred HDR and shadows 2.0

* G-buffer deferred lighting (albedo, normal, material IDs,
  depth+motion) for many dynamic lights; forward patch for
  transparent/emissive objects.
* **G-buffer layout — decided ([ADR-0003](adr/0003-gbuffer-first-visibility-buffer.md)):**
  Box 1 ships the classic MRT G-buffer (albedo+metallic, octahedral
  normals, roughness/material, depth+motion) — the only surface source
  every tier including WebGPU can run. The lighting pass reads through
  one abstract surface-fetch interface; the **visibility buffer**
  (instance+primitive ID, materials from bindless arrays) joins later
  as a second, desktop-tier surface source — the GPU-driven path
  below is implemented since M5 — same lighting, ~60 MB → ~8 MB
  geometry traffic at 1080p under the strategy camera.
* **Render graph (implemented, M5):** the pass chain (cull → G-buffer →
  lighting → post → FSR1) is declared once as data in `re_render::graph`;
  `re-wgpu` compiles it per configuration and its executor follows the
  compiled order — the code no longer hardcodes the chain (the sorter
  runs light culling before geometry; both are independent).
  Transitions ship with the plan: implicit on wgpu (the backend derives
  them from attachment and bind use), explicit data for later backends.
  Texture aliasing follows with a dedicated target pool — the
  lifetimes are computed, wgpu still allocates. The shadow pass joined
  as a conditional node with Shadows 2.0 (present only when shadows
  are configured; the executor addresses passes by resolved name, not
  fixed index).
* **Shadows 2.0 — cascaded (implemented, M5):** one depth layer per
  cascade in a `Depth32Float` 2D-array texture, sphere-fitted with
  texel snapping, matrices computed per frame by the CPU core
  (`re_render::shadow` — the tap-for-tap reference). The lighting pass
  reconstructs world positions from depth and samples 3x3 PCF through
  a hardware comparison sampler (`LessEqual`: reference ≤ texel —
  exactly the core's `compare_bilinear` direction; the map is stored
  in the core's row convention via a flipped light matrix). The test
  gate proves map depths against the analytic projection and every
  floor pixel against core PCF on the readback map. Screen-space
  shadow-map atlas and virtual-shadow-map-style refinements remain
  later stages (they need mesh streaming from M3).
* **Shadow 2.0 — clustered (implemented, M5):** shadow-casting point
  lights render six faces into one `Depth32Float` 2D-array atlas
  (layer = slot · 6 + face, up to four lights, far plane = the light's
  range). The CPU core `re_render::pointshadow` is the tap-for-tap
  reference: dominant-axis face selection (x, then y, then z — the
  WGSL mirrors the exact tie-break cascade), 90° perspective per face,
  slope-scaled bias against the light direction, 3x3 box PCF through
  the same `LessEqual` comparison sampler as the sun pass. The
  clustered lighting pass multiplies each light's contribution by its
  atlas visibility (`sh = [slot+1, world xyz]` in the GPU light struct;
  slot 0 stays unshadowed). The test gate probes atlas depths against
  the analytic face projection and every floor pixel against core PCF
  on the readback atlas, umbra included — the shadowed region is
  provably darker than the lit one.
* **GPU-driven draw path (implemented, M5):** compute culling
  (`cs_gdr` in `deferred.wgsl`) mirrors the CPU core
  `re_render::gdr::cull` — Gribb/Hartmann frustum test plus the Hi-Z
  occlusion proof — and compacts visible instance IDs into per-mesh
  drawer lists and indirect draw args (`DrawIndexedIndirectArgs`,
  dense 20-byte records) that one multi-draw consumes. *Deviation,
  stated honestly:* bindless texture/material arrays were planned;
  wgpu 30 has no bindless, so the portable variant ships — one
  per-instance storage table (world matrix, AABB, material values
  inline) that the geometry pipeline indexes via `instance_index`
  (the drawer's `first_instance` carries the list base,
  `INDIRECT_FIRST_INSTANCE`), with materials riding to the fragment
  stage as flat interpolators. All batched meshes share one packed
  vertex/index buffer per frame. The Hi-Z pyramid (R32Float mip
  chain, 2×2 min, mip 0 a 1:1 depth copy) is built at the *end* of
  the frame — the occlusion decision sees last frame's depth, the
  UE4-style trade: one frame late, never falsely occluded (mip 0
  starts at 1.0, so the first frame culls nothing). The proof descends
  from the window's size level to mip 0 (pixel-exact); windows over
  4096 pixels skip the proof and stay visible.
  `MULTI_DRAW_INDIRECT_COUNT` and `INDIRECT_FIRST_INSTANCE` are
  requested by intersection with the adapter — without them the
  executor draws one indirect call per drawer, and without a
  GPU-driven frame at all the classic per-batch path is unchanged.
  Up to 16 mesh drawers (`GDR_MAX_MESHES`). The CPU core is the test
  reference tap-for-tap: the integration gate verifies the pass order,
  frame-1 conservative visibility, frame-2 culling with per-drawer
  list and args comparison against the CPU mirror (atomicAdd fills the
  list nondeterministically — the match is per-drawer as a set), and
  that the GPU-driven G-buffer matches the classic path channel for
  channel.
* The meshlet tier (M19, desktop only) drives the same chain one
  granularity finer. `re-render::meshlet` clusters the meshes' index
  space into ballen of ≤ 32 triangles / ≤ 64 vertices — deterministic
  frontier growth with a spatial fallback, per-mesh ranges and
  world-space bounding spheres that provably enclose the cluster's
  transformed vertices. On the GPU a graph node `d-msl` (`cs_msl`)
  decides per (instance, meshlet) pair: instance-level frustum on the
  world sphere, occlusion at meshlet granularity only, through the
  same one-frame-late Hi-Z; visible instance ids are compacted
  per-meshlet (atomicAdd) and one indirect row per meshlet is filled.
  The geometry shaders are shared with the mesh-drawer path
  unchanged, so channel parity is structural. Opt-in through
  `GdrFrame::with_meshlets` (mutually exclusive with the mesh-drawer
  configuration). The proof gate (`re-wgpu/tests/meshlet.rs`) shows
  the split the mesh tier cannot express: 7 of a grid's 25 ballen
  cull behind an occluder inside a single instance while 18 stay
  open, the CPU mirror `meshlet::cull` agrees tap-for-tap on counts,
  arg rows and per-meshlet visible sets, and the G-buffer stays
  byte-identical to the classic path.
* The visibility-buffer tier (M19, desktop only) keeps the lighting
  pass and swaps the surface source (ADR-0003). With
  `GdrFrame::with_meshlets(..).with_vis()` the geometry pass writes
  one packed u32 word per pixel — meshlet (15) | drawer slot (12) |
  triangle (5), free pixels 0xFFFFFFFF — plus depth, through the
  same indirect rows as the meshlet tier; a new node `d-vis`
  (`cs_vis`, after `d-hiz`, before `d-light`) materialises the
  G-buffer full-screen from the word: it re-resolves the winning
  triangle from the key pool, interpolates with the raster's own
  screen-space weights and fetches the surface from a plate of
  64-byte records (albedo+metallic, roughness+material id, uv
  transform, palette layer, graph mix) plus a bindless-style RGBA8
  texture array sampled through one linear sampler — no texture
  traffic on the hot geometry path. The velocity target rides along
  in the geometry pass at the meshlet path's static 0 (wgpu forbids
  storage bindings on RG16F, so `cs_vis` carries gb0 and gb1).
  `re_render::sichtpuffer` is the CPU mirror — same key format,
  cull order, Less depth test, barycentrics and fetch/pack chain —
  and a bound material program (M11 compiler) blends record→graph
  per drawer through the same `graph_mix` the interpreter computes;
  without a bound program the mix honestly counts for nothing.
  Opt-in requires the meshlet chain. Proof gates
  (`re-wgpu/tests/sichtpuffer.rs`,
  `re-editor/tests/sichtpuffer_graph.rs`) hold word-exact
  visibility and depth against the mirror, byte-exact G-buffer
  channels including palette routing, channel parity with the
  meshlet path when unconfigured, and the compiled document against
  its own interpretation — all on the software adapter.
* Watchlist: mesh shaders (Nanite-style, task/mesh stages) are still
  experimental in wgpu — the compute-meshlet tier above is the honest
  stand-in; the VSM refinement is the entry point once they mature.
* SMAA + optional TAA; everything in WGSL over wgpu. Debug path:
  RenderDoc frame capture works out of the box on the native
  Vulkan/DX12/Metal paths.
* **TAA quality doctrine (product requirement: no blur, no ghosts).**
  TAA is the pass where sloppy work is paid for twice — too much
  accumulation makes ghosts, too hard a clamp makes mush. Binding
  rules for the GPU implementation (CPU reference:
  `re-render::temporal`):
  * Cap the accumulation window (≤ 8–16 effective samples) and reset
    fully on disocclusion — an unbounded history is blur source no. 1.
  * History fetch must not blur: dithered or bicubic resampling, never
    plain bilinear (double-blur is the classic TAA mush).
  * Clamp in YCoCg with a variance box plus extension toward the
    history (Jimenez 2014) — hard RGB boxes shimmer on contrast edges.
  * Velocity must be sub-pixel accurate (object + camera motion,
    reverse Z); wrong velocity ghosts in a way no clamp can hide.
  * A sharpening pass (CAS-style) after the temporal resolve restores
    edge contrast — sharpening belongs to TAA, not to the optional
    extras.
  * Quality gates before any TAA version ships: reference scenes
    (pan, rotation, fine geometry — fence/grass/powerline) measured
    against a supersampled ground truth; no ghost pixels above a
    delta threshold, sharpness within a few percent of the ground
    truth. The concrete numbers are set by the first implementation
    and stay in this file.
* **Upscaling adapter (`re-upscale`)** — trait, backends as modules:
  * **FSR 1 (EASU + RCAS) — implemented** (M5): CPU core
    `re_render::fsr` (port of AMD `ffx_fsr1.h`, MIT) + WGSL mirror in
    the deferred chain behind the tone map. Low-tier path: internal
    1/scale render, EASU + RCAS to display, 8-bit intermediate exactly
    like AMD's. The WGSL mirrors the CPU core tap-for-tap (pixel-diff
    gate); the quality gate requires FSR1's MAE against the native
    frame to beat bilinear.
  * **Temporal upscaler (in-house, FSR2-style) — implemented** (M5):
    the desktop-tier path between lighting and tone map. The internal
    HDR render (1/scale, Halton jitter from `re_render::jitter`) is
    accumulated in the display-sized `d-temporal` pass against an
    unjittered RGBA32F history; the chain ends display-sized in tone
    map + RCAS (shared with the FSR1 stage). CPU core
    `re_render::tupscale` — mirrored tap-for-tap by the WGSL pass
    (multi-frame gate): each frame's tap is phase-corrected with the
    frame's absolute jitter offset onto the accumulation grid and
    sampled at the nearest internal texel (the accumulation itself is
    the filter — averaging 16 sub-pixel phases beats any single-phase
    upsample), history reprojection carries object velocity only,
    clamped by the YCoCg variance box (Jimenez extension), blended
    0.1 exponential; velocity-free static scenes stay ghost-free by
    construction. Quality gate on a diagonal-edge scene: temporal MAE
    ≈ 0.24 vs bilinear ≈ 0.26 against the native frame (48-frame
    accumulation; sharpening stays mild at 2 stops — hard RCAS
    overshoot counts against the unsharpened native reference).
  * **FSR 2/3** (temporal + frame generation): AMD ships MIT-licensed
    shaders; ported to WGSL for all platforms, native timing on
    desktop. Until an SDK integration lands the vendor slots
    (`DesktopTier` in `re_render::tupscale`) report `available() ==
    false` — the in-house temporal upscaler above is the shipping
    desktop-tier path.
  * **FSR 4 / „Redstone“** (ML super resolution, ray regeneration, frame
    generation): open source (MIT) but hardware-locked to RDNA 4; native
    backend only.
  * **XeSS**: runs via the shipped SPIR-V dispatcher; native backend
    only, not WebGPU. XeSS 2's frame generation is Arc-locked.
  * **DLSS (super resolution, ray reconstruction, frame generation)**:
    proprietary NVIDIA SDK, native backend only (`re-native`), optional
    feature build; the SDK's license terms remain the user's concern.
    Current generation: DLSS 4/4.5 (RTX, multi-frame generation);
    reference integration: `dlss_wgpu` (bevyengine) shows the wgpu
    route works.
  * No vendor approval is required for any adapter — the constraints
    are license type, hardware lock-in and platform. Proprietary
    binaries are never vendored in this repo: game projects supply the
    SDK path themselves (as UE/Unity handle it).
  * No upscaler is required: native 1:1 rendering stays a mode.
* Motion-vector and depth formats kept compatible with FSR2/3 from the
  start (reverse-Z convention documented).
* **Texture compression is an offline decision (asset bake):** GPUs never read raw RGBA — they read
  block-compressed formats, and which block family a GPU decodes in
  hardware is platform law: desktop ships **BC7/BC3** (the DXT/S3TC
  line) — DXT is the desktop family — modern mobile ships **ETC2** in
  hardware and also **ASTC** (not everywhere). One source asset, one
  baked variant per target tier; **Basis
  Universal** as the optional single-source route (one file, transcode
  to the target format at load). Compressed textures stay compressed
  in RAM/VRAM and decode free on read — on a bandwidth-starved GPU
  this is a frame-rate feature, not just a memory one.
  Uncompressed or wrongly-targeted textures are a review finding;
  the low-tier upscaler pairing is FSR1 (see above).

## 3. Dynamic GI and reflections (M6) — "Lumen-like"

Two paths sharing one hookup to the surface data:

* **Software ray tracing (default, runs everywhere):** mesh distance
  fields per object + a global SDF clipmap around the camera; a
  surface cache (texel binding) keeps lit surface data ready.
  Diffuse GI via raymarching against SDFs, screenspace supplement for
  near details. The core landed first (M6): `re_render::sdf` —
  analytic distance primitives (sphere, axis-aligned box, capsule,
  half-space plane) with bounding-sphere early-out, sphere tracing
  with gradient normals and a one-bounce hemisphere gather (radical-
  inverse directions, self-hits black, misses ambient). The WGSL
  compute mirror `sdf.wgsl` (`re_wgpu::SdfGpu`) is checked tap-for-tap
  against the CPU core (`re-wgpu/tests/sdf.rs`) — the same parity
  doctrine as shadows, FSR1 and Radiance Cascades. The stage is also
  live in the deferred chain: the `d-sdfgi` compute pass gathers one
  irradiance texel per low-resolution grid cell — world position and
  normal reconstructed from the G-buffer exactly as the lighting pass
  does, origins offset along the normal instead of per-pixel self-hit
  masking — and `d-light` mixes the grid in bilinearly as
  `albedo · (1 − metallic) · strength`. The marching kernel is shared:
  `sdf_common.wgsl` is stitched by `build.rs` into both `sdf.wgsl` and
  `deferred.wgsl`, so the parity gate certifies the very bytes the
  frame runs (`re-wgpu/tests/sdfgi.rs`; without a requested stage the
  term is exactly zero and old frames stay bit-identical). Mesh-DF
  baking landed on this core: `re_render::meshdf` bakes a triangle soup
  into a KD brick whose nodes carry a conservative lower bound — the
  hull of all triangles below plus the min exact distance from the cell
  center (`max(dist(p, hull), center_d − |p − c|)` prunes by the
  triangle inequality, so traversal can only discard losers and the
  field distance is the brute-force minimum bit-for-bit) — with exact
  Ericsson point–triangle distance and two-sided Möller–Trumbore hits
  on the leaves. The WGSL mirror `meshdf.wgsl` (`re_wgpu::MeshDfGpu`)
  packs nodes, leaf pool and triangles into ONE u32 word buffer to stay
  inside the downlevel storage budget, and the gate
  (`re-wgpu/tests/meshdf.rs`) checks distance and rays tap-for-tap; this
  core is also the CPU reference the hardware-RT branch will parity
  against. The world field and the surface cache build on this, and both
  landed: `re_render::clipmap` composes the global clipmap around an
  anchor quantized to the finest voxel — a `res³` texel cube per level
  with the voxel edge doubling each step, addressed toroidally (anchor
  steps roll the content ring-wise, streaming needs no copies) — holding
  the conservative minimum over all baked sources per texel centre,
  ties won by the lower source number so CPU and GPU always see the same
  winner. Every index quantization runs through `gi::qidx` (a
  power-of-two boundary nudge neither FMA contraction nor vendor
  transcendentals can shift — the BUG-002 lesson). The surface cache
  picks level-0 texels hugging a surface as probes; position, normal and
  the `sdf::hemi_dir` direction bundle arrive at the mirror as data —
  the shader never re-derives directions, it only marches: sphere
  tracing with the half voxel edge as both step floor and hit threshold,
  one bounce of hit emission, sky on escape. The WGSL mirror
  `clipmap.wgsl` (`re_wgpu::ClipGpu`) stitches the conservative search
  from `meshdf_common.wgsl` — one source with the mesh-DF pass — and the
  gate (`re-wgpu/tests/clipmap.rs`) checks composition (distance within
  op-path tolerance, source id exact) and the gather march tap-for-tap.
  For the branch's gather stage the core also carries
  `MeshDF::gather` — one hemisphere of `sdf::hemi_dir` rays per point,
  hit triangles' emission averaged over the direction count — the CPU
  twin of `re_native::rt::Scene::gather`, so the gate compares two ray
  backends over one kernel.
* **Hardware ray tracing (optional quality switch, desktop+RT):** the
  native branch lives in its own crate `re-native`: ash over
  `libvulkan` (loaded at runtime like libGL — no linked SDK, ADR-0004
  clean), a private `VkDevice` on the best RT-capable adapter,
  `VK_KHR_acceleration_structure` + `VK_KHR_ray_query` in compute
  shaders. Triangle soups build one BLAS/TLAS pair; the kernels
  (`shaders/rt_cast.glsl`, `shaders/rt_render.glsl`) are precompiled to
  checked-in SPIR-V (Naga cannot express ray queries — the build never
  needs a shader compiler). Ray semantics follow the spec: candidate
  triangle hits must be confirmed (`rayQueryConfirmIntersectionEXT`)
  or every query misses. Exchange with wgpu is honest CPU staging over
  host-coherent memory (the collect grid is low-resolution by design;
  zero-copy interop is the Phase-3 option). In the deferred chain the
  switch is `d-rthw`: the ordered stage keeps `d-sdfgi`'s grid, the RT
  branch gathers it on its own device (direction kernel shared with the
  CPU cores via `re_render::sdf::hemi_dir`), `render_deferred_rthw`
  uploads the RGBA32F grid and `cs_sdfgi` steps aside (`rt_on`).
  Without a requested stage — or where `re_native::rt::available()`
  says false (CI, any non-RT adapter) — old frames stay
  bit-identical. Gates: `re-native/tests/rt_spike.rs` (BLAS/TLAS,
  mirror bounce, probes), `re-native/tests/rt_parity.rs` (`RE_RTHW=1`:
  RT hits against `re_render::meshdf::MeshDF::ray_hit`, ray-for-ray,
  `1e-3 + 1e-5·max`), `re-wgpu/tests/rthw.rs` (`RE_RTHW=1`, feature
  `rthw`: grid tap-for-tap against `MeshDF::gather`, upload reaches the
  chain, software frames stay reproducible). All report `skip` with a
  reason where no RT adapter exists — never a false green.
* Reflections: chain of screenspace → SDF/RT rays → light-probe share;
  every hit lands in the surface cache so GI and reflection share the
  same energy.
* Volumetric fog & light shafts: a froxel grid (a 2D array texture, one
  layer per depth slice) injected per cluster by compute — atmosphere on
  every tier, low-resolution on WebGPU. The core and its live stage
  landed: `re_render::froxel` spans quadratic depth slices
  (`bound(i) = far·(i/fz)²`, no transcendentals on the boundary track),
  exponential height-falloff density, and gathers sun, point lights and
  ambient per cell with a Henyey-Greenstein phase along the camera ray
  (the usual single-direction froxel approximation). The compute pass
  `d-froxel` mirrors it tap-for-tap (`cs_froxel`), and `d-light` marches
  the grid front-to-back per pixel (`march_fog`): one midpoint sample
  per intersected slice, `T ← T·exp(−σ·Δ)`, blending `c·T + in-scatter`;
  background pixels march to `far`, so atmosphere works without
  geometry, and optical depth (T < 1/255) ends the march — not pixels.
  Without an ordered stage the branch stays untaken and old frames stay
  bit-identical (`re-wgpu/tests/froxel.rs`). The cone producer for
  light shafts landed on top: `FogSpot` carries an axis and two
  aperture cosines, its aperture is a smoothstep off the axis
  (`fog_cone`), and `cs_froxel` gathers it like a point light times
  aperture — test frame D proves grid and march with cones tap-for-tap
  and the shaft brightening the frame centre. A temporal accumulator
  blends each injection into the previous frame on a ping-pong grid
  (`FroxelGrid::accumulate` — hard takeover on reset, shafts ghost as
  they fade; test frames E–G prove that tap-for-tap too).
  Fog and clouds share one volumetrics core (density
  injection, a single ray integrator, the temporal accumulator —
  same doctrine as the upscaler: quarter resolution, optical depth
  decides the steps, not pixels); producers differ per feature.
  The M18 stair is now codified (`re_render::froxel::stufe_fuer`):
  desktop gets the full grid, the browser the half grid with a
  quarter-weight temporal blend, and where storage texture arrays
  are out of reach the floor drops to a cheap screen-space god-ray
  march — `re_render::godrays` walks a sun visibility mask radially
  (nearest texel, geometric falloff, only `+ - * /`), mirrored
  tap-for-tap by `cs_glow` (`re-wgpu::GlowGpu`, parity green on the
  software adapter, so the floor keeps a bit-referenced core). Five
  stateless doors (`nebel.stufe/.feld/.strahl/.schacht/.godrays`)
  address stair, field, a single ray march, cone shafts (each
  reports its gain against the bare field) and the glow — and a
  strahl given world seconds borrows its sun from the world clock,
  so inscatter from the sun dies to bit-exact zero at midnight.
  Cost, by technique: injection is one compute dispatch over the
  grid (the desktop tier is 120×68×32; the single-core CPU reference
  needs 8.0 ms there — a ceiling, not the GPU number), the march is
  folded into the light pass, and the floor glow is one dispatch of
  ≤65 taps per pixel; per-pass GPU timestamps stay an M19 item.
* Clouds as a traversable volume (producer on the shared core) —
  *live in the deferred chain:* the CPU core `re_render::clouds`
  provides a global shell (`CloudLayer`) between `base_y` and `top_y`
  with soft band edges; its density is a bilinear value-noise FBM over
  a bit-exact integer lattice hash (three octaves, identical u32 op
  chain in Rust and WGSL) blended through a coverage aperture, with a
  forward-scattering HG phase and a multi-scatter add term.
  `FroxelGrid::inject_with_clouds` folds fog, spots and the cloud into
  one injection — `cs_froxel` mirrors it tap-for-tap, and
  `re-wgpu/tests/clouds.rs` proves grid parity, march parity and the
  brightened sky (frame B), plus a dormant branch without a producer
  (frame C). No skybox painting: the shell is real volume you can fly
  into; layer parameters arrive as plain frame inputs, so `re-world`
  cells stream them.
* Radiance Cascades (shipped, 2D): compute-only soft GI and shadows as a
  cheap tier beside the SDF path — no ray tracing, browser-capable. The
  reference kernel `re_render::gi` (Li & Eisemann 2023) traces each
  cascade level (steps doubling per level, level 0 finest) to the coarse
  lookup: rays terminate in extinction-weighted coarse radiance, the
  last level in emission plus ambient; direction to coarse-angle mapping
  mixes linearly between neighbours, updates run coarse→fine. The WGSL
  compute mirror `rc.wgsl` (`re_wgpu::RcGpu`) is verified tap-for-tap
  against the CPU core — the same doctrine as shadows, FSR1 and the
  GPU-driven draw path (`re-wgpu/tests/gi.rs`). Vendor-neutral by
  construction: the shader never evaluates its own transcendentals
  (direction vectors arrive as a CPU-computed table) and index
  quantization uses a shared power-of-two boundary nudge (`qidx`), so
  neither a vendor `cos` approximation nor FMA contraction can flip a
  tap onto the neighbouring cell (BUG-002). One shared deviation by
  design: the GPU keeps one flat cascade buffer with per-level base
  offsets while the CPU core holds a vector per level. 3D world GI is
  covered by the Lumen path above.
* Screen-space glare (M18): the stair codified in
  `re_render::glanz::stufe_fuer` — desktop marches reflections and
  one-bounce SSGI over the full screen, the browser keeps SSGI + AO
  up to one megapixel and drops to AO alone above it (the floor
  needs nothing but the depth buffer). `spiegelung` traces the
  reflection ray through the projection with nearest-texel taps, a
  four-step binary refinement at the hit and angle/edge/distance
  masks; `ausleuchtung` reuses the same march as a PCG-spread
  bounce at half weight; `dmpfen` is the soft tier — PCG disc taps
  on the depth track with a linear falloff and not a single
  transcendental. All three run f32 in a fixed evaluation order and
  are mirrored tap-for-tap by `cs_glantz`/`cs_daempfen`
  (`re-wgpu::GlanzGpu`, buffer-only, downlevel limits; parity green
  on the software adapter, `re-wgpu/tests/glanz.rs`), addressed by
  five stateless doors (`glanz.*`) over one canonical scene — floor
  plus sphere, analytic in view coordinates, so door, core and GPU
  all walk the identical world.
* Clustered Forward+ at scale (M18): the compute cull (`cs_cull`)
  keeps seven lights per cluster — `re_render::clustered` moves that
  cap from a test-side trick into the core: `cull_lichter` truncates
  tap-for-tap like the pass (first seven in index order) and logs
  what it cut (`gekappte` clusters, `verworfene` lights) instead of
  swallowing it, `dichte` grades occupancy, and `bedeckung` proves
  culling only shifts cost, never the image — every reaching light is
  in the raw list, every listed non-covering light adds exactly zero.
  Both profile tiers share one kernel: `faktoren_fuer` answers tile
  16 / slice 4 / cap 7 for desktop and browser alike. The hundreds
  gate (`re-wgpu/tests/deferred.rs`) runs 200 deterministic lights
  through the production pass and compares GPU lists with the capped
  CPU reference cluster by cluster, cut cells included. Five
  stateless doors (`cluster.*`) address factors, swarm, occupancy,
  the cap protocol and the per-pixel verdict.
* Virtual shadow maps (M18): the successor of the cascades lives in
  `re_render::vsm` — a page table over a physical tile pool with a
  deterministic LRU draw (`einziehen` logs every eviction),
  tile-addressed fetches and a tile-clamped 3×3 page PCF. Pages are
  drawn per object, so texel density stays constant where a
  cascade's falls with the square (`dichte_karte` against
  `dichte_kaskade`); an unplaced page answers full brightness — no
  shadow, honestly reported. The stateless half (addressing, page
  PCF) has a tap-for-tap WGSL mirror (`cs_vsm`, `re-wgpu::VsmGpu`,
  parity gate `re-wgpu/tests/vsm.rs` green on the software adapter:
  address words equal exactly, visibility within doctrine
  tolerance); the draw itself stays core-side — the GPU renders
  only what the core placed. Doors `vsm.stufe/.einzug/.sicht`
  address measures, the draw protocol and the per-pixel verdict.
* Probe volumes (M18): the baked sibling of the M7 offline modes,
  `re_render::sonde` — L1 probes on a grid over the canonical hall,
  each baked with one Fibonacci fan through the very SDF ray
  (`re_render::sdf::trace`) the offline modes ride; query weights
  the eight neighbours trilinearly and evaluates L1 in the view
  direction. Inference offline, three mul per pixel at runtime —
  and like the offline modes it carries no WGSL mirror: baking is
  not per-frame work. Doors `sonde.feld/.abfrage` report the baked
  field's energy statistics and the value at a point.
* The film kit (M18): the look of the post chain lives in
  `re_render::film` — five stateless pixel passes over a canonical
  HDR image. The bloom is a bright-pass (luma against a threshold)
  through a separable tent cross, strengthened onto the original;
  depth of field floors `|tiefe − fokus| · skala` to an integer
  disc radius and box-averages it — inside the focal plane every
  texel stays bit-identical. Motion blur walks `steps + 1` equal
  bilinear taps back along the velocity; the edge treatment
  resamples the channels radially apart (chromatic aberration),
  dims the corners (vignette) and adds a bijective `hash32` grain
  the GPU replays word for word. The web floor is a console-class
  FXAA: five luma neighbours measure the edge span, and wherever
  it sleeps the pass answers bit-identically — smoothed, never
  smeared. `stufe_fuer` is the honest ladder: desktop runs the
  full kit without FXAA, the browser the narrow bloom plus the
  floor — one kernel, two settings. Every path has a Zug-für-Zug
  WGSL mirror (`film.wgsl`, `re-wgpu::FilmGpu`; parity gate
  `re-wgpu/tests/film.rs` green on the software adapter, the
    grain hash and both passthroughs word-exact). Doors `film.stufe/
  .bloom/.schaerfe/.zug/.korn/.fxaa` address the ladder, the four
  passes and the staircase verdict.
* Decals (M18): box volumes throw blood, scorch and graffiti onto
  a G-buffer-like wall. `re_render::belag` computes the coverage
  per texel as a Chebyshev edge fade over x, y and depth (mortar
  joints lie deeper than the stone faces and measurably take less
  colour), times a deterministic `hash32` pattern (blood blob with
  spatter rim, scorch ring with grained inner edge, graffiti blocks
  with overspray), times the freshness `1 - alter/lebensdauer` -
  expired decals are deleted, honestly reported. Both tiers share
  one kernel; `stufe_fuer` differs only in pattern subdivision and
  the per-wall cap, which `fuellen` reports instead of swallowing.
  The coverage card and the albedo blend have a tap-for-tap WGSL
  mirror (`belag.wgsl`, `re-wgpu::BelagGpu`; parity gate
  `re-wgpu/tests/belag.rs` green on the software adapter - box
  locality and the passthrough word-exact). Doors `belag.stufe/
  .kanne/.abdruck/.muster/.alter/.heilen` address the ladder, the
  projector, the blend, the three-art verdict, the aging and the
  repair of the canonical nine-ring.
* WebGPU tier: probes + SSAO/SSR, no rays; identical materials, lower
  effect resolution.
* References: "Unreal Engine 5 Best Practices" and the "UE5
  Performance Optimization Cookbook" for operating parameters; paper
  knowledge (The Order: Real-time Global Illumination) enters as
  technique.

## 4. Path tracing and reconstruction (M7)

* **Progressive path tracer (Box 1 landed):** the CPU reference core
  `re_render::pt` runs over the SDF field — the same search loop as
  the GI path, albedo as a parallel per-primitive table, emission
  straight from the primitives. Cosine-weighted bounce directions
  without transcendental functions (lowbias32 stream, Malley
  projection with a rejection disk; the loop is capped at 64 attempts
  on both sides — the BUG-007 lesson), sky radiance on escape, a hard
  depth cap instead of Russian roulette. The WGSL mirror `pt.wgsl`
  (`re_wgpu::PtGpu`) advances one progressive pass per dispatch and
  keeps the running mean in the storage field, marching tap-for-tap —
  verified through `re-wgpu/tests/pt.rs` (series of 1/3/10 passes,
  hardened across depths 1–6, scene asserts for direct and bounce
  light). Camera, sky and search conditions enter as uniform data;
  the mean divides by the pass number on both sides.
* **Ray reconstruction (Box 2 landed):** the CPU reference core
  `re_render::rr` denoises in image space — an à-Trous wavelet chain
  (five levels, dilated 3×3 taps, fixed `[1,2,1]⊗[1,2,1]/4` bell)
  with edge-avoiding weights from a first-hit guide field (position,
  normal, plane offset, albedo); every range weight is rational
  (`s²/(s² + d²)`), so the kernel needs no transcendentals, and the
  detail threshold scales with `1/sqrt(pass)` — a young progress is
  smoothed hard, a converged one barely changes. The guide draws its
  jitter from the very same lowbias32 stream as the tracer's pass,
  so it sits exactly on the image it filters. The WGSL mirror
  `rr.wgsl` (`re_wgpu::RrGpu`) runs a guide kernel plus one level
  kernel over a double buffer split into two halves, stitched to the
  same SDF kernel — verified tap-for-tap through `re-wgpu/tests/rr.rs`
  (real 8-pass tracer progress plus a hard two-surface edge case).
  This is the open fallback below, without any ML component: every
  step mirrors tap-for-tap.
* **Offline & bake modes (Box 3 landed):** the still track
  `re_render::offline` runs a tracer progress to a pass count
  (`PtAccum`), optionally denoises it with the Box 2 reconstructor,
  and encodes through the known HDR pipeline (M5) — exposure, curve,
  sRGB; the encoder runs on the host on both sides, so the still
  output never depends on mirroring the tone curve. The GPU
  composition `re_wgpu::OfflineGpu` chains the two landed mirrors
  (tracer, then reconstructor) and is verified tap-for-tap through
  `re-wgpu/tests/offline.rs`. The bake core `re_render::bake`
  computes incident irradiance on virtual flat patches:
  cosine-weighted primary rays (same Malley throw, same lowbias32
  stream), first-hit emission else sky, unbiased estimator
  `π · mean(L)` — direct light first; bounce-in-lightmaps follows
  with the full path loop. Its WGSL mirror `bake.wgsl`
  (`re_wgpu::BakeGpu`, stitched to the same SDF kernel) backs this
  through `re-wgpu/tests/bake.rs`. The CLI `re-offline` turns both
  into files: `still` renders a deterministic PNG, `bake` writes
  little-endian f32 triples from the CPU reference core —
  bit-identical across platforms, the base the build farm below will
  reuse. In the game the M6 path keeps running.
* **ReSTIR-like importance reuse** and temporal accumulation against
  noise; **ray reconstruction** as a denoiser stage landed with
  Box 2 as the open fallback:
  * NVIDIA SDK (DLSS-SR/RR) as optional native backend (open),
  * The self-built reconstructor is the open fallback — landed with
    Box 2, its temporal extension follows with the reuse above.
* Bulk bake outputs (lightmaps, SDFs, HLODs) are produced by a Go
  build farm (section 2 in [architecture.md](architecture.md)) so
  the engine UI stays responsive while computing — reusing the same
  bake core the engine ships; the at-engine bake (Box 3) is the
  single-field first stage.

## 5. VFX: particles and effects (M8)

* GPU particles (compute): emission, forces, collision against SDFs and
  heightfield, ribbon and mesh renderers; effects as an editable node
  graph in the editor (Niagara-like, data-driven).
* Screen-space effects library: distortion, heat shimmer, explosions,
  hit flashes — a recipe collection from the "UE5 VFX Cookbook"
  translated into the engine's own renderer terms.
* Budgets per effect class (count, VRAM, fill) run through the
  capability registry so AI and tools respect them.

## 6. Audio and SFX (M8)

* Rust runtime mixer: buses, sidechaining, reverb zones, 3D
  spatialization; sample playback with streaming from the asset DB.
* **SFX as events, not files:** events (tree/graph) trigger layers,
  random variants, pitch-volume spread — editable like particle
  graphs, fired by animation events and gameplay signals.
* **Output layouts and spatial audio:** the mixer renders to an
  announced layout — stereo, 5.1 bed, first-order ambisonics (FOA,
  the open rotation-friendly format) or plain objects; headphones
  get binaural panning (HRTF or the cheaper vector-based intensity
  panning), speakers get bed panning (VBAP), objects travel as
  position + radius metadata. Vendor encoders (Dolby Atmos, DTS:X)
  are licensed SDKs and live behind the private NDA-backend pattern
  (ADR-0002's split, same as console SDKs) — the open core stays
  royalty-free end to end. Creative's EAX (up to 5) follows the same
  route as an optional effect *sink*: OpenAL Soft already ships an
  LGPL software reimplementation (EAX-compatible), a vendor/hardware
  path would dock at the private backend pattern — and the reverb
  bus already carries the dry send to its output, so an EAX sink can
  tap it while the open Schroeder chain stays the default. The sink
  is chosen by capability: classic EAX-RDSP cards (Sound Blaster
  Audigy/X-Fi class, XP era) do hardware reverb via the legacy
  Creative SDK; current SB models emulate EAX as software driver
  DSP, where the open software chain is the equivalent route. Both
  vendor and open paths are sinks on the same dry send — the mixer
  never needs to know which one answers. Channel count is a
  per-device capability
  the cpal backend queries at startup; the silent backend renders
  the same graph in any layout.
* **AI voices are just another source:** a voice is a streaming
  sample source (TTS chunk → ring buffer → voice); voice engines —
  local or behind a provider trait — follow ADR-0004: the engine
  binary only ever contacts a human-configured endpoint. Latency
  budget: first chunk to speaker via the ring buffer; lip-sync and
  the budget/safety layer ride with M11, Box A/B only owe the
  streaming-source rail it plugs into.
* Console/headless tests: a silent backend that only validates graphs.

## 7. Water: rivers, ocean and storms (M14)

*Water that flows around bends, not along grid lines — and an ocean
that piles up swell when the weather turns bad.*

* **Rivers as splines, not cell paths:** the authored centreline
  (Catmull-Rom, resampled to uniform arc length) carries per-node
  width, depth and flow speed; the cell grid stays a mere index for
  streaming (which cells the curve crosses). Terrain carving is
  continuous — the exact distance to the curve polyline per cell
  minus the bank profile, so no 90° stair-stepping. The water surface
  is a ribbon along the spline, UV in flow direction; flow direction
  is the tangent everywhere. Deterministic by M12's rule: the curve
  parameters are part of the authored description, the seed derives
  from them.
* **Ocean by FFT spectral simulation** (Phillips/Tessendorf): a
  scrolling spectral patch around the camera inside the clipmap
  streamer; height and normals from the inverse transform, storm as a
  parameter set (wind speed and direction, significant wave height
  `Hs`, Phillips `k²`- and capillar ranges) rather than a separate
  code path. *Landed 2026-12-12 (M14 boxes 4a–4c): the deterministic
  core behind the `meer.*` doors, `re_render::ocean` mirrored tap for
  tap by `re_wgpu::MeerGpu`, the picture binding opt-in via `--meer`;
  the shown tile stands on a fixed 200 m around the world origin —
  the camera-chasing clipmap patch is still open.*
* **Breaking where physics breaks it:** deep-water whitecaps read the
  crest fold from the trace of the displacement Jacobian — where it
  collapses, foam and spray appear; shore break runs a shallow-water
  heightfield/flow solver on a coarse local map around coastlines,
  where waves steepen and break as `√(g·h)` falls below the swell
  speed. Foam feeds the M8 particle path (spray, whitewater), wetness
  feeds the materials. *Whitecap half landed 2026-12-12 (M14 box 5a):
  on the open-ocean tile the Jacobian trace folds crests into a foam
  sheet — `meer.brecher` bakes it with the fold bounds, `meer.schaum`
  samples it (on-grid parity with the bake), `meer.schaumnetz` bakes
  the net; the f32 sampler shares `re_wgpu::MeerGpu`'s kernel with the
  height, and `--meer-schaum` rides the net into the picture as its
  own white mesh (opt-in). Note: on the Nyquist lines the displacement
  axis sign is undecidable, so there the component stays zero —
  documented, like the Nyquist corners. Shore-break half landed
  2026-12-12 (M14 box 5b, a data box, honestly without a picture): a
  linear long-wave leapfrog solver on a staggered grid rides a ramp
  beach bed — `meer.flachwasser` runs it parametrically (polynomial
  source bump, CFL-chosen timestep with refusal above the limit, eta
  and foam stamps), `meer.kueste` reports the resting coast line,
  `meer.brandung` the breaking ledger; breaking is a read criterion
  (depth < 0.78·crest) without feedback, and the gold stamps are
  pinned from the first real run. The M8 spray feed, the wetness
  materials and the terrain-linked coastline (M25) stay open.*
* **Physics couples in two tiers — a ship displaces, a wader does
  not:** on the open-ocean FFT water, bodies only ever read
  (buoyancy from submersion, drift from the flow field) — the
  spectral patch is never written back, budgets stay predictable.
  Where water runs the shallow-water/river solver (shore, canals,
  lakes, river stretches), displacement-capable bodies feed source
  terms into it: the hull's submerged area times its velocity adds
  height and momentum — a ship gets a bow wave and a wake that
  travels, reflects off the bank and slaps it; a wading character,
  small in displacement and slow, produces only tiny ripples that
  dissipate on the grid. Source energy and grid stay budget-capped;
  the low tier falls back to the read-only path (Gerstner sum without
  FFT, no solver). *Landed 2026-12-12 (M14 box 5c, a data box — no
  picture, coupling only): four `schwimmen.*` doors run the coupling
  loop outside `World::step`, re-physics bit-untouched — the read
  tier floats bodies on the scrolling FFT tile (linear draft law,
  wind drift, the spectral field never written back), the coupling
  tier feeds displacement into the 5b shallow-water sheet as a capped
  eta source (0.5 m³/step, facet take-along capped at 0.25 m/s,
  overages report `cap_aktiv`); `ufer_max` proves the ship's bow wave
  reaches the shore with tenfold the wading ripple's amplitude —
  arrival time alone would be credited even to the ramp's own initial
  settling — and a splash splits its fall energy into an
  energy-conserving eta crater under a 2 kJ cap, the remainder
  counted as spray particles; no solver means refusal, the sea stays
  rigid. The Gerstner-without-FFT downgrade, the breaker-ledger event
  of ship waves at the bank (M25 coastline) and the M8 spray and
  wetness feeds stay open.*
* **Weather integration:** the M12 feature rules ("river from the
  mountains to the southern sea") and weather maps drive the storm
  parameter set, so seas and rivers are world description, not
  level dressing.
* **Registry tools throughout (M11):** author a curve, carve a bank,
  set a storm — every water edit is a registry tool for humans and
  agents alike (double addressability).

## 8. World clock (M18 box 1) — the world keeps time

* **One function, many consumers:** `re-editor::weltuhr` bakes a sun
  ray (east/up/north, unit length), a sky colour, the season's tent
  weights and a PCG colour dress from world seconds — house
  trigonometry on f64, no state, no libm: twice the same parameters,
  twice the bit-identical world. Day and year phases roll over
  `rem_euclid`, so the year turns bit-identically onto itself.
* **Five stateless doors (`weltuhr.*`):** `abfrage` (the whole world
  situation plus a stamp), `sonnenstand`, `jahreszeit`,
  `himmelsfarbe`, `farbkleid` — the agent and the mouse read the same
  clock the editor window runs on (double addressability).
* **Opt-in through the project sheet:** the live loop asks
  `weltuhr.stellung` every 32 ticks; without the key the frame stays
  bit-identical to the pre-M18 pipeline (all four image pins
  unchanged). With a Satz the clock paints the window's clear colour,
  turns the light (`WgpuBackend::set_light_dir` — direction plus day
  phase in the camera uniform's free `w`) and re-tints the terrain's
  colour sheet and scatter palette in the seasonal dress whenever the
  year phase crosses a 1/128 step.
* **Weather rides along:** the M14 box's time cap rose from 30 days
  to the leap year (366 days), so the clock feeds a full year of
  pressure maps through the weather doors without a wrap; calm hours
  now report calm — the storm calibration no longer breaks where the
  wind dies down into underflow.

## 9. Animation and character (M8)

* Skeletal animation (accelerated, GPU skinning), blend trees and state
  machines as editable graphs; "UE5 Character Creation, Animation and
  Cinematics" as workflow reference.
* For the signature feature: the same unit must exist as squad
  billboard, game mesh and first-person camera carrier — the tiers
  share transform and state machine.

## 10. Web path (M9, continuously testable)

* wgpu→WebGPU: pipeline V2 with SMAA/TAA and spatial upscale, GI probes
  instead of rays; the target is a playable strategy-game prototype
  including the camera flight (quality tiers work there too).
* Go services stay server-side; the browser is a client like any other.

## 11. Milestones of this pipeline

| Stage | Content | Gate |
|---|---|---|
| M5 | deferred HDR, shadows 2.0, `re-upscale` (NIS + FSR2/3 port), motion/depth, render graph, GPU-driven draw path | identical scene playable on deck and desktop |
| M6 | GI/reflections (SDF + surface cache, HW-RT option), volumetric fog, light editor | interior scene lit correctly without bakes |
| M7 | path tracer + reconstruction, bake outputs | still image in offline quality from the game scene |
| M8 | GPU particles + effect graphs, audio mixer + SFX events | test scene: gunfire with light, smoke, sound |
| M9 | WebGPU build of the signature feature | strategy→first-person camera flight in the browser |

## 12. Background kitchen (M30 box 1) — shaders simmer

`re_wgpu::kueche` is the registry and larder: a `Rezept` describes a
pipeline as a specification (name, shader bytes, layout id) and
carries a `praegung` — a hand-made FNV-1a over all fields, so the
same spec bakes a bit-identical stamp and the larder is a map, not
hash luck. `anmelden` queues recipes with a `Stufe` — boot set,
visible, predicted, rest — and `abeite` cooks at most `budget` plates
per call in canonical order (stage, then registration order). The
cook itself is carried in: a `FnMut(&Rezept) -> Result<(), String>`
the kitchen never invents, so the gate world runs without a GPU and
without a clock. A failed cook counts `gescheitert`, carries its
`grund`, and never re-enters the queue — blind retry would cheat the
frame; a fresh `anmelden` is the new attempt.

The render path asks `waehle`: a finished stamp draws sharp, anything
else draws the cheap fallback pipeline — switched sharp at the next
frame once the kitchen delivered. `sync` is the pin road: a registered
stamp cooks immediately, queue notwithstanding, so pin runs drive the
kitchen synchronously and image stamps stay bit-identical.

`tests/kueche.rs` (8 gates) pins the canonical stamp (every field
contributes, boundaries too), the stage-ordered queue, re-register
lifting but never lowering, budgeting, the poison path (counted,
grounded, gone), the `sync` road with its `fremd` error, and a
re-run baking a bit-identical kitchen.

Honest leftovers of the box: the kitchen is the mechanism — the
renderer's `pipe_graph` and the eager init pipelines do not yet
register through it, no background thread drives `abeite` yet, and
the cheap fallback pipeline has no shader of its own yet. Those are
the follow-up strikes; the doctrine holds: pin runs stay synchronous
and bit-identical.

## 13. Two-stage storage (M30 box 2) — shaders in cans

The kitchen's second stage is `re_wgpu::einwecker`: translation
(WGSL→SPIR-V) is carried in like the kitchen's cook step — a `FnMut`
the module never invents, so gates run without naga while the render
path later passes the real translator through. `hole` answers for a
stamp: a matching can in the cache dir returns its content without a
gram of translation work (`treff`), anything else translates and
cans the result (`arbeit`, `gelegt`).

The can format is strict like the rest of the house: magic, schema,
marker, length, content, an FNV-1a checksum over the content. A torn
write, a corrupted body or trailing bytes are always a discard — the
canner throws away what it cannot prove and re-bakes; it never lies
about its content. A foreign marker (other translator, other target)
is a plain miss, no suspicion. Writes are atomic — `.part` first,
then `rename` — so a boot in the middle of a write never sees half a
can. And write misfortune is never fatal: when the plate refuses
(no directory, full, whatever), `io_fehler` counts and the picture
still gets its content from the hand, not the larder — the kitchen
must not fail at packing. Cans above `max_dose` translate but never
get stored (`zu_gross`), so a lying translator costs work, not disk.

Stage two is making the driver cache a deliberate choice:
`treiber_caches` names the paths (Mesa `MESA_SHADER_CACHE_DIR` on
Linux — where RADV and ANV keep translated shaders), and
`setze_treiber_caches` bends them into a chosen root. Honest: the
engine's discard only checks its own cans; whatever the driver does
internally beyond that stays outside its control and stays
documented, not claimed. On the honest ledger of what the driver
remembers: Mesa's disk cache survives restarts and is keyed by driver
version — a driver update empties it by definition; NVIDIA's driver
keeps its own binary caches (`~/.cache/nvidia`) that the engine
neither reads nor invalidates; a wipe of the chosen root is always
allowed and always safe, the next boot simply translates again.

`tests/einwecker.rs` (8 gates) pins the no-work second start, the
five ways a can gets destroyed and every one lands as a discard, the
foreign marker without suspicion, the size cap and non-fatal plate
misfortune, the atomic road leaving no `.part` behind, failed
translation leaving no half can, and a re-run baking bit-identical
cans in two larders.

Honest leftovers: the render path does not yet pass a real naga
translator (the wiring awaits the kitchen's own strike), and the
vendor paths beyond Mesa are documented, not driven.

## 14. The prewarm door (M30 box 3) — `grafik.vorwaerme`

The kitchen takes orders through one door: `re_wgpu::vorwaerme`.
The game (or the streaming layer) reports what the next cell needs —
materials, feature doors like `godrays`, a weather keyword — per cell
id, and the kitchen is told to simmer the matching recipes at stage
`Vorhergesehen`, behind everything the boot set and the visible
already demand. Prewarm is never urgent; it only ever queues.

One door, one command set: mouse and agent press the same `Befehl`s —
there is no second lever to cook past quietly. The door is **opt-in**:
closed until `Ein`, every report against a closed door is a refusal
that changes nothing but a counter. Reports are checked hard (name
and count caps, a cell-list cap): lying or overflowing reports are a
`Vorwand`, never a hint.

Reports for the same cell **merge**: materials and doors grow as
sorted sets (a `BTreeSet`, no hash lottery), and the last report's
weather wins — the newest word about the sky replaces the old.
`vorhersage` lays the need out canonically (cell first, then name),
so the same report plan yields bit-identical predictions;
`spuele` carries them into the kitchen, and because each row's
`praegung` is deterministic, re-spilling the same need is a no-op —
the kitchen never queues a stamp twice. `vergisst` caps old cells off
when streaming moves on; what the door forgets stays in the larder —
the kitchen throws nothing back.

`tests/vorwaerme.rs` (8 gates) pins the opt-in insistence, the full
refusal battery (nothing rejected ever filled the door), merging
with last-weather-wins, canonical prediction and stamp equality,
spilling into the kitchen behind the boot set without double
stamps, `vergisst` as the streaming cap, the hard cell ceiling that
lets known cells keep reporting, and a re-run whose door,
prediction and kitchen all draw bit-identically.

Honest leftovers: the door is the mechanism, not yet a caller —
`re-editor` and the streaming layer do not yet press `Melde`, and
the prediction is fed by whoever reports, not by the terrain
streamer itself.

## 15. Realistic limits

* The DLSS/XeSS SDKs are hardware- and license-dependent — they are
  adapters, never a precondition; the engine works fully without them.
* Hardware RT under wgpu is a moving target; the SDF path is
  deliberately not a stopgap but the portable base solution.
* Large scenes cost memory: the VRAM-budget rules from
  [vram.md](vram.md) also apply to GI intermediate buffers.
