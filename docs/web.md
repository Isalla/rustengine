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
- A live browser screenshot gate: headless browsers with WEBGPU are not
  part of CI. The CI job proves *build and bundle*; pixel evidence comes
  from a real WEBGPU browser (Chrome/Edge ≥ 113, Firefox ≥ 141,
  Safari ≥ 18) opened on `web/dist` or `trunk serve`.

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
