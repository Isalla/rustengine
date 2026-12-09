# ADR-0005: Primary target platform — modern desktop PCs

English | [Deutsch](0005-primary-target-desktop.de.md)

- **Status:** Accepted — amended 2026-12-09 (amendment at the end)
- **Date:** 2026-12-01
- **Deciders:** Waldemar Friesen (product), RE engine team
- **Relates to:** [architecture.md](../architecture.md),
  [rendering.md](../rendering.md), [roadmap.md](../roadmap.md) (M13),
  [vram.md](../vram.md), [ADR-0004](0004-no-telemetry-no-phone-home.md)

## Context

The engine competes with modern Unreal-class engines, and Unreal's
system requirements define the market: current desktop GPUs with
**8–16 GB VRAM**. The roadmap so far carried "the MMO client must also
run on Raspberry Pi hardware" as the product-owner test case, and tools
and gates grew up keeping the Pi a first-class target (downlevel limits,
tight storage budgets, software-adapter CI). The product owner now
states the ordering explicitly: the engine is built for current PC
hardware; the Pi is a side effect — a useful proof of the downscale
chain and a cheap gate runner, not the target.

## Decision

1. **Primary target: desktop PC with 8–16 GB VRAM** — NVIDIA Ampere or
   newer, AMD RDNA2 or newer, Intel Arc or newer, via Vulkan; Linux is
   the development platform, Windows ships as equal client platform.
   Quality decisions (GI, ray tracing, VRAM budgets, BC7/BC6H texture
   formats, FSR2/3/DLSS-class upscaling) are designed here first.
2. **Hardware RT is a primary-tier feature, not an experiment.** The
   `re-native` ray-query path is the flagship GI/reflection route; the
   software paths (SDF, mesh-DF) remain the fallback tier *and* the CPU
   parity reference.
3. **Downlevel, browser and Pi stay fallback tiers, not design inputs**
   (M13 rule: build right, then scale down). Two binding rules: no
   *feature* is designed backwards from a weak device; and the downlevel
   path must stay buildable and gate-green (CI proves it) — but where a
   downlevel constraint visibly costs the primary tier performance
   (binding budgets, sampler precision, index widths), the primary tier
   wins and the weak tier gets an honest downgrade, not a
   smallest-common-denominator design.
4. **Vendor hardware is a primary test platform.** The RTX bench PC is a
   first-class runner, not an add-on: NVIDIA-only findings (BUG-002,
   BUG-003) are top-queue because they sit on the target hardware. The
   Pi keeps its role as deterministic gate runner and skip-honesty
   proof.

## Consequences

* VRAM budgeting ([vram.md](../vram.md)) plans in 8–16 GB units; ETC2/
  Basis and the Pi profile become the low tier's story, not the default.
* Compute drivers may request non-downlevel limits for primary-tier
  pipelines where beneficial; parity gates keep running on software
  adapters and stay green.
* M13 device profiles now describe how far the engine scales *down from
  the primary tier*; the top profile is the design case.
* Earlier Pi-first accommodations (packed single-buffer field layouts,
  downlevel sampler choices) are kept but reclassified as fallback-tier
  constraints — a later audit may lift them for desktop pipelines.

## Amendment (2026-12-09): the Pi target is withdrawn

The product owner pulled the last Pi obligations out of the project:
the engine now designs, gates and ships for the desktop tier only.
Concretely:

* M13 (device profiles, downgrade chain, Pi proof loop) is withdrawn —
  see the roadmap entry. Weak hardware is no longer a tier this engine
  scales down to.
* The Pi remains what it physically always was during development: a
  cheap deterministic gate runner. Logs and comments that name it as
  hardware are history and stay.
* Fallback assets that exist today (FSR1, the ETC2/ASTC/Basis decoders,
  the downlevel path) keep shipping as web/mobile fallback — they were
  built for the WebGPU build and the software-adapter CI, never as Pi
  promises.
* If Pi hardware ever ships again, it happens as a separate product —
  not as a tier of this engine.

The text above stands unchanged as the decision of 2026-12-01; this
amendment supersedes only the Pi-as-target parts (decisions 3 and the
Pi clauses of decision 4, consequence 1 and 3).
