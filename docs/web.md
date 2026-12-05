# Web build (M9)

The runtime runs in the browser: `re-wgpu` gains a `web` feature that
compiles the same deferred chain (camera, `DrawBatch`, `WgpuBackend`) to
`wasm32-unknown-unknown` and draws into a `<canvas>` over wgpu's WEBGPU
backend. The parity doctrine stays intact: the CPU core is the
reference, the web build is a mirror that must produce the same draw
batches — it never fakes a result.

## What ships

- `web-demo` — a second binary in `crates/re-wgpu` (built only with
  `required-features = ["web"]`; native builds never see it). Same
  orbit-camera math as the native live mode, requestAnimationFrame
  cadence, drag = orbit, wheel = zoom, gentle idle rotation.
- `web/index.html` + `web/Trunk.toml` — the static shell. Trunk injects
  the wasm loader and bundles everything under `web/dist/`.
- `.github/workflows/web.yml` — builds the wasm release, bundles the
  page with trunk and uploads `web-bundle` as an artifact.

## What does not ship (yet)

- **Windowing via winit**: winit's web loop can only be `spawn`ed, so
  the web binary drives DOM and rAF itself instead. The `window`
  feature (winit/X11) stays out of the wasm build.
- Editor, audio (`cpal`), native backend (`re-native`/Vulkan),
  netcode demos — all out of scope for the browser binary.
- A fake pixel gate: a screenshot only counts when a browser really
  painted. Since M10 the `web-pixel-proof` CI job runs a headless
  Chrome with a software GPU (SwiftShader; the runtime rides WEBGPU
  or its WebGL fallback), greps the console boot log and measures
  painted geometry with `tools/webproof`; the PNG and the Chrome log
  stay as artifact evidence. For hardware WEBGPU evidence, open
  `trunk serve` in a real browser (Chrome/Edge ≥ 113, Firefox ≥ 141,
  Safari ≥ 18).

## Building locally

The target must exist in the sysroot (`lib/rustlib/wasm32-unknown-unknown`):

```sh
rustup target add wasm32-unknown-unknown    # or: install the matching
                                            # rust-std component tarball
cargo build --release --target wasm32-unknown-unknown \
  -p re-wgpu --no-default-features --features web --bin web-demo
```

For the bundle, install [trunk](https://trunkrs.dev/) and run:

```sh
cd web && trunk serve     # develop with auto-reload
cd web && trunk build --release   # static bundle in web/dist/
```

`trunk build` also downloads a `wasm-bindgen` CLI matching the
`Cargo.lock` version; keep that lock in sync if the dependency moves.

## Serving

Anything that serves static files works, e.g. `python3 -m http.server`
inside `web/dist`. WEBGPU requires a secure context: localhost or
HTTPS. If the browser has no WEBGPU, `web-demo` logs the reason to the
console and into the hint line — a missing picture beats a fake one.

## Pixel proof (M10)

The `web` workflow's `web-pixel-proof` job serves the `web-bundle`
artifact, drives headless Chrome with
`--use-angle=swiftshader --enable-unsafe-swiftshader` (software GPU —
no hardware needed). wgpu was built with the `webgl` feature, so the
runtime uses WEBGPU when the browser exposes it and falls back to
WebGL2 otherwise; either path is a real browser raster. It waits out a
virtual-time budget so wasm boots and renders, then takes a
screenshot. SwiftShader compiles shaders in *real* time while the
virtual clock can outrun it, so the job drives up to three honest
attempts — each a full boot with
`--run-all-compositor-stages-before-draw` — and only fails the gate
when all three do. Three independent proofs must hold in one attempt:

1. the Chrome console log contains `web-demo:` (boot, including the
   backend path `webgpu` or `webgl`) and no `WEBGPU nicht` (German
   failure line);
2. the log contains `frame 1 gemalt` — the runtime reports its first
   presented frame;
3. `tools/webproof -png shot.png` classifies the screenshot and finds
   at least 5% painted pixels — page background and sky do not
   count, the brick/floor/metal tones of the scene do.

The winning attempt's PNG and Chrome log upload as the
`web-pixel-proof` artifact (numbered siblings keep the other
attempts): the evidence survives the run, the gate stays honest.
