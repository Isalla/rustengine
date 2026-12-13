# Bug hunt — checklist, conventions, findings log

English | [Deutsch](bugs.de.md)

Purpose: hunt bugs in the engine **on purpose** — systematic passes
over the known fragile corners — and keep one curated list of what was
found. GitHub Issues is the intake channel; this file is the engine's
truth: every confirmed bug gets an ID here, and no fix ships without a
regression test in the same commit.

## Conventions

- **ID:** `BUG-###`, assigned when confirmed, never reused.
- **Severity:** `crash` · `wrong-result` (silent — the dangerous kind)
  · `perf` · `cosmetic`.
- **Status:** `open` → `fixing` → `fixed(<commit>)` · `wontfix(reason)`.
- Every row needs a minimal reproduction — a failing test counts and is
  preferred.

## Hunt checklist (systematic passes)

Run per milestone, or when a subsystem gets touched. Each line is a
question to ask of the code, not a vibe.

**Determinism (`re-world`, `re-render` math)**
- [ ] Same input twice → byte-identical output? (run any demo twice,
      diff the artifacts)
- [ ] Any hidden iteration order over `HashMap`/set that leaks into
      output or draw order?

**Streaming & IO**
- [ ] Zero-size inputs: 0×0 render target, empty cell file, truncated
      file mid-table
- [ ] Budget exhaustion: does eviction make progress or thrash?
- [ ] Slow-disk simulation (telemetry spike): degrade, never stall the
      render loop

**Renderer**
- [ ] NaN/Inf pixels under extremes: exposure 0 and 1e9, degenerate
      triangles (zero area), normals at the octahedral poles
- [ ] Resize storms: window to 1×1 and back mid-frame, no panic, no
      stale history (TAA must reset, see rendering.md doctrine)
- [ ] Motion vectors on first frame (no previous view-proj)

**Editor & undo**
- [ ] Undo across boundaries: undo after import, after project switch,
      after crash-recovery load — stack must stay consistent
- [ ] Redo truncation on new command after partial undo

**Scale & limits**
- [ ] 10k entities, 1k lights, 64 clusters/slice: no O(n²) surprises in
      per-frame paths
- [ ] Large world coordinates (1e6 m): float precision — is anything
      subtracting big positions without anchoring?

**API misuse**
- [ ] Caller errors are `Result`, never panics in library code;
      panics reserved for invariant violations with a message

## Findings log

| ID | Date | Area | Severity | Symptom | Root cause | Status |
|----|------|------|----------|---------|------------|--------|
| BUG-001 | 2026-11-29 | re-wgpu deferred (`d-hiz`) | crash | Deferred init fails on non-power-of-two sizes: `create_texture 'd-hiz': mip level count 11 is invalid` (640×360 on llvmpipe); at 512×288 the hiz sentinel upload runs over the mip edge (`write_texture` Y 0..5 vs height 4) | The hiz level chain and its init copies halve by ceil; wgpu sizes mips by floor halving (max `floor(log2(max(w,h)))+1`) — sizes like 360/288 end up one level/one row too big. Fix: the whole GPU chain now halves by floor — level count, sentinel uploads, dispatch bounds and the WGSL `hiz_level_dim` all match the sizes wgpu really allocates (and shader stores can no longer land past a level edge); power-of-two sizes follow both rules identically, so every existing golden stayed bit-exact. The CPU mirror `HiZPyramid` keeps ceil (own storage; where the floor pyramid drops an edge row, culling reads miss and stay conservatively visible) | fixed (test `hiz_kette_laeuft_in_nicht_potenz_formaten`) |
| BUG-002 | 2026-11-30 | re-wgpu GI radiance cache (`rc.wgsl`) | wrong-result | `rc_gpu_spiegelt_den_cpu_kern_tap_fuer_tap` fails on an NVIDIA RTX 3080 Ti ICD (passes on lavapipe and the Pi): far-field tap quantizes to the lower texel value (`cpu [20.1, 20.2, 20.3] gpu [20.0, 20.0, 20.0]`) | Root cause: the WGSL mirror computed `cos`/`sin` on its own — vendor approximations differ from Rust by a few ulp, and grid-index quantization on an exact integer boundary then jumps to the neighbouring cell (ulp noise after all — llvmpipe just happened to round like Rust). Fix: `gi::direction` is the single source for both sides and the driver uploads the (cos,sin) table (binding 3); every index quantization runs through `qidx` — a power-of-two boundary nudge (2^-18) that no FMA contraction can shift, applied identically in kernel and mirror. Gate green on llvmpipe/Pi; NVIDIA retest on the bench RTX 3080 Ti green (2026-12-01) — the direction-table solution is vendor-neutral | fixed |
| BUG-003 | 2026-11-30 | re-wgpu UI pass (`ui.wgsl`) | wrong-result | `gpu_ui_pass_spiegelt_die_cpu_referenz` fails on the same NVIDIA ICD (passes on lavapipe): glyph coverage rows render darker (`cpu 30 gpu 22` at fixed pixels) | Root cause: the textured pass sampled with rasterizer-interpolated UVs — vendor hardware quantizes interpolation weights (coarser than any ulp), moving the bilinear glyph tap onto the neighbouring texel, while the CPU reference derives UV analytically per pixel centre. Fix: the fragment shader reconstructs UV from `@builtin(position)` (guaranteed exact pixel centre) plus flat per-vertex `rect`/`span` quad geometry (new `UiVertex` fields, bit-identical to the derivation `rasterize` does, debug-asserted); the CPU path is untouched bit-for-bit. Follow-up after the NVIDIA retest (2026-12-01): the bench failure was actually BUG-006 — solid panels missing under the text made glyph rows read darker; the UV reconstruction stands as justified vendor-neutral hardening and the gate went green on NVIDIA with both fixes in | fixed |
| BUG-004 | 2026-11-30 | re-wgpu clouds gate (`tests/clouds.rs`) | wrong-result | The tap-for-tap gate failed on NVIDIA hardware in three far cells (channel 3, ~320–440 m): GPU and CPU reconstruct the cell centre differently there, and the noise field turns that into per-cent deltas | Depth cancellation (zn ≈ 1) carries centimetre-to-decimetre error into the centre in the far band — the gate header knew the limit, the scene just happened to sit inside it on llvmpipe; the gate now checks the near band tap-exact and the far band with a documented 5% cap | fixed |
| BUG-005 | 2026-12-01 | Vulkan RT stack (`re-native`, `tests/rthw.rs`) | crash | With `RE_RTHW=1` on the Raspberry Pi (aarch64, Mesa 26.2.7-rpt1) lavapipe segfaults inside its LLVM JIT while running the ray-query compute kernels — the same code passes on the NVIDIA RTX 3080 Ti and on lavapipe x86_64 (Mesa 26.0.8); no validation findings on either vendor | Driver bug outside the supported RT test matrix ([ADR-0005](adr/0005-primary-target-desktop.md)): the opt-in RT gates run on vendor hardware and the bench PC's software adapter, never on the Pi (features default off, the Pi's 41-suite workspace run is green); retest when the Pi OS ships a newer Mesa | wontfix (Pi-Tier) |
| BUG-006 | 2026-12-01 | re-wgpu UI pass (`src/ui.rs`) | wrong-result | NVIDIA retest of the BUG-003 fix: whole SOLID batches (panels, blend stacks, lines) missing from the GPU image as soon as any textured batch had drawn before (164,651 px over tolerance, max 208/255) — the gate stayed green on llvmpipe | `layout_solid` declared group 0 as an empty slot (`bind_group_layouts: &[None, …]`) while the atlas bind group stayed bound there — a descriptor-signature mismatch at draw time is undefined behaviour; NVIDIA silently discards such draws, llvmpipe ignores them, and wgpu validation cannot see it (the solid shader never references slot 0). Fix: both pipelines share the atlas layout signature, the solid pass binds a 1×1 dummy atlas, and pipeline + group 0 are set per batch (the `last_textured` switch optimisation had opened the UB window). Found and fixed by the bench-PC instance during the NVIDIA retest. Likely also the true cause of the original BUG-003 report — solid panels missing under text made glyph rows read darker | fixed (NVIDIA + llvmpipe retest green) |
| BUG-007 | 2026-12-01 | re-wgpu path tracer (`pt.wgsl`) | wrong-result | Path-tracer parity gate (`tests/pt.rs`): the GPU mirror collects different colours than the CPU core from the first bounce onward (~20 of 256 pixels off, e.g. `gpu 0.12 cpu 3.6`) — passes at `max_depth = 1`; primary rays, hits, normals and the random stream match bit-for-bit. Localised with a diagnostic kernel that dumped stream, disk point and direction stage by stage | Root cause: the unbounded `loop` with `break` in Malley rejection sampling inside `cos_dir` — a function whose break condition reads loop variables coming from side-effecting calls was collapsed by Naga/Mesa so that the first disk point came from a look-ahead state of the stream (one hash advance too many) while the stream itself ran correctly. Neither pointer parameters nor a private slot for the stream changed anything; an inline duplicate of the same sequence marched cleanly. Fix: a bounded `for` of 64 attempts on both sides (the chain never statistically runs off — at most (1−π/4)⁶⁴ ≈ 3·10⁻¹² per call) plus `z = sqrt(max(0, …))` so the cap stays defined on both sides; the draw sequence is unchanged | fixed (NVIDIA + llvmpipe retest green — Pi/llvmpipe: gates green at depth 1, 2, 3, 4, 6; RTX 3080 Ti 2026-12-02: green at depth 2, 3, 4, 6, tap for tap) |
| BUG-008 | 2026-12-13 | re-pack (`lib.rs` reader) | wrong-result | Security sweep: `Mount::extract` writes Seek-Table entry paths unsanitised into the target directory — a crafted `.rpak` writes wherever the process may reach (`..` components, absolute paths via `join`); `Vec::with_capacity(count)` also trusts the footer's `u64` blindly (a count lie aborts the process at allocation before the table parse can refuse) | The reader checked structure (magic, version, offsets, SHA, sums) but never name or count claims — the writer had exactly those rules (`release.rs` destination rules), so honest archives could never hit it (validation asymmetry, the textbook bypass). Fix: shared `pfad_zulaessig` gate (relative slash paths, no `.`/`..`/empty components, no `\` or `:`) enforced at open and mirrored into `create`; count capped by `index_len / 51` (a table record is ≥ 51 bytes) before any allocation; whole-file reads reserve against the real file (32 MiB cap, final length check unchanged) | fixed (tests: `ausbrech_pfade_werden_beim_oeffnen_abgewiesen`, `count_luege_stoppt_vor_der_allokation`, `unpackbare_namen_erreichen_die_tabelle_nicht`) |
| BUG-009 | 2026-12-13 | re-pack (`lib.rs` random reads) | crash | `read_range` slices by the table's claimed `plain` sizes, but a Stored block only carries `comp` bytes — a crafted entry with `comp < plain` panics out-of-bounds on any random read (the whole-file `read` merely errs later via the sum check) | The parser never enforced byte-equality for Stored blocks and the reader trusted the table over the data. Fix: open now refuses `Stored` with `comp != plain`; `read_range` additionally clamps bounds to the real block length; the zstd side got the same treatment (reserve capped at 8 MiB, ratio brake `plain ≤ 1 MiB + 1024·comp` refuses decompression bombs at open) | fixed (tests: `stored_widerspruch_wird_abgewiesen`, `zstd_bremse_wird_abgewiesen`, `sauberes_roharchiv_offnet_und_liefert`) |
| BUG-010 | 2026-12-13 | re-editor door (`level.array`) | crash | Door fuzz (new `tueren_fuzz`: all 252 registry doors × a battery of adversarial arguments — junk whole, wrong types field by field, edge numbers): `level.array` panics on non-object arguments (`cannot access key "anzahl" in JSON array/string/number/boolean`) | The runner clones the caller's args and writes its default with `args["anzahl"] = json!(2)` before delegating — serde_json's `IndexMut` panics on non-objects, and `.get()` returning `None` had hidden the case (caller args are untrusted: an agent speaks the same door as the mouse). Fix: refuse non-object arguments with a clean Err; sibling mutation sites (`script.rs`, `panels.rs`) audited — they only mutate literals, safe | fixed (test `array_verweigert_nicht_objekte`) |
| BUG-011 | 2026-12-13 | re-editor door (`schwimmen.auftrieb`) | crash | `schritte: 0` — a documented value (0..=4096) — panics (`index out of bounds: the len is 0 but the index is 0`) | The read-tier tail builds `end` from the last three floats of the trail via `saturating_sub`, which still yields index 0 into an empty vec when no step ran; "saturating" masked the assumption instead of handling it. Fix: empty trail means rest — `end` reports the body's start pose (the way `schwimmen.aufschlag` already ends); the two sibling kernels audited, neither indexes its trail unconditionally. The fuzzer's 10,509 calls now finish panic-free over all doors | fixed (test `auftrieb_null_schritte_ist_ruhe`) |
| BUG-012 | 2026-12-13 | re-editor test (`audio::geraet_tueren_melden_die_wahrheit`) | wrong-result | With feature `sound` on a device-less box the suite went red: `Absage ohne Grund: Werkzeug 'audio.geraet.an' fehlgeschlagen: device: Grundkonfiguration: …` — the door refused honestly, the test refused to see it | The assertion demanded `starts_with("device:")`, but the capability registry wraps every runner error (`Werkzeug '…' fehlgeschlagen: …`), so the door's reason never starts the string the test inspects — it only passed on machines that opened a device (Ok branch) or lacked the feature. Fix: containment check for the reason (`device:` or `sound`), matching what the registry contract actually guarantees; the door itself was audited and is honest | fixed (suite green 372/372 with `--features sound` on the headless VM) |
| BUG-013 | 2026-12-13 | re-io texture decoders (`tex.rs` dds/ktx2, `etc1s.rs`) | wrong-result | Decoder hardening (allocation class, found on the read-after-re-pack sweep): the mip loops skipped the data-length gate for level 0 (`if i > 0 && off + need > b.len()`), so a 128/80-byte header claiming 16384×16384 reached `vec![0u8; pixels * 4]` — up to 1 GiB allocated from a postage-stamp file before the inner data check bailed (import doors take arbitrary files; the 16384 dimension cap bounded but did not remove the amplification) | The writer-side formats are honest, so only crafted inputs hit it — the same validation-asymmetry pattern as BUG-008. Fix: level 0 must fit in the file before anything decodes (clean bail, truncated chains still degrade for i > 0); `etc1s::transcode` now fetches and checks both slice windows before dedicating the block buffer. `decode_exr` audited — it already caps dimensions and uses checked arithmetic | fixed (tests: `dds_stufe0_luege_bailed_vor_der_allokation`, `ktx2_stufe0_luege_bailed_vor_der_allokation`; re-io 48/48 green) |
| BUG-014 | 2026-12-13 | re-native rt spike (`ops.rs` render) | crash | `let px = (width * height) as usize` multiplied in u32: 65536×65537 wraps to a tiny px, so the image buffer was allocated undersized while the dispatch wrote 16×16 pixels per thread — out-of-bounds writes into host-visible memory (operator-facing sizes only, no door reaches it, hence low severity but real) | A spike crate's convenience arithmetic kept the product of two operator u32s inside u32. Fix: compute px in usize, empty format (any zero edge) is a documented quiet `Ok(vec![])`, and beyond 2^28 pixels refuse cleanly before any device allocation | fixed (test `phasengroessen_unmoeglicher_formate`, rt suite green under feature `rt`) |

*The log stays honest: `fixed` rows keep their root cause — the next
milestone's hunt pass reads them as candidate patterns.*
