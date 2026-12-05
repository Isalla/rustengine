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

- **Fenster über winit**: winit-Web-Loop lässt sich nur `spawn`en, darum
  steuert das Web-Bin DOM und rAF selbst. Das `window`-Feature
  (winit/X11) bleibt aus dem wasm-Bau draußen.
- Editor, Audio (`cpal`), natives Backend (`re-native`/Vulkan),
  Netcode-Demos — außerhalb des Browser-Bins.
- Ein gefälschter Pixelbeweis: ein Screenshot zählt nur, wenn ein
  Browser wirklich gemalt hat. Seit M10 fährt der CI-Job
  `web-pixel-proof` einen Headless-Chrome mit Software-GPU
  (SwiftShader; die Runtime reitet WEBGPU oder ihren WebGL-Fallback),
  liest das Boot-Log der Konsole und misst gemalte
  Geometrie mit `tools/webproof`; PNG und Chrome-Log bleiben als
  Artefakt-Beweis liegen. Für Hardware-Beweise `trunk serve` in
  einem echten Browser öffnen (Chrome/Edge ≥ 113, Firefox ≥ 141,
  Safari ≥ 18).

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

## Pixelbeweis (M10)

Der Job `web-pixel-proof` im `web`-Workflow liefert das Artefakt
`web-bundle` aus, bedient einen Headless-Chrome mit
`--use-angle=swiftshader --enable-unsafe-swiftshader`
(Software-GPU — keine Hardware nötig). wgpu ist mit dem Feature
`webgl` gebaut, darum fährt die Runtime über WEBGPU, wenn der Browser
es hergibt, und sonst über den WebGL2-Fallback; beide Wege sind
echtes Browser-Raster. Per Virtual-Time-Budget wartet der Job
wasm-Boot und erste Frames ab und macht dann einen Screenshot.
SwiftShader kompiliert Shaders in echter Zeit, der virtuelle Takt
kann davonlaufen — deshalb fahren bis zu drei ehrliche Versuche,
jeder ein kompletter Boot mit `--run-all-compositor-stages-before-draw`;
nur wenn alle drei scheitern, scheitert das Tor. Drei unabhängige
Beweise müssen in einem Versuch halten:

1. das Chrome-Console-Log enthält `web-demo:` (Boot, samt
   Backend-Pfad `webgpu` oder `webgl`) und kein `WEBGPU nicht`
   (Fehlerzeile);
2. das Log enthält `frame 1 gemalt` — die Runtime meldet den ersten
   durchgewunkenen Rahmen;
3. `tools/webproof -png shot.png` klassifiziert den Screenshot und
   findet mindestens 5 Prozent gemalte Pixel — Seitenhintergrund
   und Himmel zählen nicht, die Ziegel-/Boden-/Metalltöne der Szene
   tun es.

PNG und Chrome-Log des erfolgreichen Versuchs laden als Artefakt
`web-pixel-proof` hoch (die übrigen Versuche mit Nummern daneben):
der Beweis überlebt den Lauf, das Tor bleibt ehrlich.
