# Web-Build (M9)

Die Runtime läuft im Browser: `re-wgpu` erhält das Feature `web`, das
dieselbe Deferred-Kette (Kamera, `DrawBatch`, `WgpuBackend`) nach
`wasm32-unknown-unknown` baut und über wgpus WEBGPU-Backend in ein
`<canvas>` zeichnet. Die Paritäts-Doktrin bleibt unverletzt: Der
CPU-Kern ist die Referenz, der Web-Build ist ein Spiegel, der dieselben
Draw-Batches erzeugen muss — er fälscht nie ein Ergebnis.

## Was liefert

- `web-demo` — zweites Bin in `crates/re-wgpu` (nur mit
  `required-features = ["web"]` gebaut; native Builds sehen es nie).
  Dieselbe Orbit-Kamera-Mathematik wie im nativen Live-Modus,
  requestAnimationFrame-Takt, Ziehen = Orbit, Rad = Zoom, sanfte
  Drehung in Ruhe.
- `web/index.html` + `web/Trunk.toml` — die statische Hülle. Trunk setzt
  den wasm-Lader ein und bündelt alles nach `web/dist/`.
- `.github/workflows/web.yml` — baut das wasm-Release, bündelt die Seite
  mit Trunk und lädt `web-bundle` als Artefakt hoch.

## Was (noch) nicht liefert

- **Fenster über winit**: winitWeb-Loop lässt sich nur `spawn`en, darum
  steuert das Web-Bin DOM und rAF selbst. Das `window`-Feature
  (winit/X11) bleibt aus dem wasm-Bau draußen.
- Editor, Audio (`cpal`), natives Backend (`re-native`/Vulkan),
  Netcode-Demos — außerhalb des Browser-Bins.
- Ein lebender Browser-Bildbeweis: Headless-Browser mit WEBGPU sind
  nicht Teil der CI. Der CI-Job beweist *Bau und Bündel*; Pixelbeweise
  liefert ein echter WEBGPU-Browser (Chrome/Edge ≥ 113, Firefox ≥ 141,
  Safari ≥ 18) auf `web/dist` oder `trunk serve`.

## Lokal bauen

Das Ziel muss im Sysroot liegen (`lib/rustlib/wasm32-unknown-unknown`):

```sh
rustup target add wasm32-unknown-unknown    # oder: passende
                                            # rust-std-Komponente einsetzen
cargo build --release --target wasm32-unknown-unknown \
  -p re-wgpu --no-default-features --features web --bin web-demo
```

Fürs Bündel [trunk](https://trunkrs.dev/) installieren und:

```sh
cd web && trunk serve             # entwickeln mit Auto-Reload
cd web && trunk build --release   # statisches Bündel in web/dist/
```

`trunk build` lädt außerdem ein `wasm-bindgen`-CLI passend zur
`Cargo.lock` herunter; diese Lock-Datei bei Umbauten mitziehen.

## Ausliefern

Ein beliebiger Static-Host genügt, z. B. `python3 -m http.server` in
`web/dist`. WEBGPU verlangt einen sicheren Kontext: localhost oder
HTTPS. Ohne WEBGPU meldet `web-demo` den Grund in Konsole und
Hinweiszeile — kein Bild ist ehrlicher als ein gefälschtes.
