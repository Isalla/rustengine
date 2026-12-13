# Console port contract

[English](console-porting.md) | [Deutsch](console-porting.de.md)

The industry pattern this project follows (see the README's Consoles
section and [ADR-0005](adr/0005-primary-target-desktop.md)): **this
repo defines the public traits; SDK-dependent implementations live in
the private repo of the respective NDA holder and are built against
them.** This document is the contract half of that split — the
complete inventory of seams a vendor module must dock to, the feature
switches that keep forbidden loaders out of a console build, and the
gate ladder a port must stay green on.

## 1. The seams

| Seam | What to dock | Where it lives | Reference module already in-tree |
|---|---|---|---|
| Platform | `re_platform::PlatformApi` — four calls per frame: `pump_events`, `window_size`, `should_close`, `now_secs` — plus `App::on_event` over `PlatformEvent`; the window handle reaches the app through `App::attach_window` (`WindowHandleSource`) | `crates/re-platform` | `Headless` (no display, finite frames) and the winit module behind feature `window` |
| Graphics | `re_render::backend::GfxBackend` — lifecycle `name`/`init`/`resize`/`render`/`present` plus texture upload; the CPU reference in `re-render` defines what "correct" means, pixel-exact | `crates/re-render`, `crates/re-wgpu` | `re_wgpu::WgpuBackend` (Vulkan/Metal/WebGPU via wgpu; a vendor GL driver implements `GfxBackend` directly instead) |
| Audio | the mixer core is dependency-free; a backend feeds it. Backends only validate and pull blocks — the mixer never touches a device | `crates/re-audio` | `Silent` (deterministic, headless, test-grade) and `Device` (cpal) behind feature `device` — a vendor opens its own output ring and pumps in the same shape |
| Storage & shipping | mount `RPAK1` archives through the plain file API (seek table, per-block zstd, overlay patches); releases ride the sealed `.rpak` + buildkit-conform sidecar manifest | `crates/re-pack` | the whole chain is SDK-free by construction |
| Network | the `re-net` UDP contract — byte-identical to `services/netd`, proven by cross-language golden tests | `crates/re-net` | any vendor socket layer delivering std-equivalent UDP |

## 2. Feature switches (what a console build leaves out)

Every seam with an optional host dependency is opt-in **by design**,
so a console product simply does not compile it in:

- `re-platform/window` — winit and the window server stay out of a
  headless or vendor-loop build;
- `re-plugin/dynamic` and `re-plugin/wasm` — ADR-0007 tier ladder:
  consoles ship the static tier, the product contains no loader;
- `re-audio/device` — cpal is one backend choice, not a dependency.

## 3. The gate ladder (what must stay green on the port)

1. **Core suites headless**: `cargo test --workspace` is proven
   without any window system — the same run must pass on the devkit.
2. **Registry audit**: `re-editor --registry-audit` keeps the whole
   door shelf (252 tools / 17 panels, and everything that grows
   after it) machine-auditable on the port.
3. **Determinism proofs**: bit-exact physics replay, byte-identical
   frame bake (`re-offline frames`) — they must hold per vendor
   hardware, same seed, same result.
4. **Paint proof**: the web build is the standing template for
   "engine paints on a foreign host" — a fixed scene, headless
   browser, and `tools/webproof` measures painted geometry in CI.
   A console port adopts the same shape: fixed scene, N frames,
   pixel gate against the CPU reference.

## 4. Responsibility split

| Side | Owns | State |
|---|---|---|
| This repo | traits, reference modules, this contract, gates, release chain | done — the in-repo half of M10 |
| NDA holder's private repo | vendor SDK calls inside a module built against these traits, TRC checklists, kit delivery | external standing duty by industry pattern — deliberately not a checkbox of this milestone |
| Homebrew targets | fully tracked in this repo (README Consoles) | waiting for hardware, not for contract |

Related: [architecture](architecture.md) · [packagefs](packagefs.md) ·
[web](web.md) · [netcode](netcode.md) ·
[ADR-0005](adr/0005-primary-target-desktop.md) ·
[ADR-0007](adr/0007-plugin-architecture.md)
