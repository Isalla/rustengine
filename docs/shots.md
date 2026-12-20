# Screenshots & photo mode (M21)

The play-loop kit's picture-freeze door: `re-platform::photo` (planning)
plus `WgpuBackend::shoot_png` (pixels). The seam decides **when** to
shoot and **what the file is called**; the renderer that owns the pixels
does the capture.

## Photo mode (`Photo`)

A pure state machine the game drives:

* `toggle()` / `set_active` — while active, `hud_sichtbar()` goes false:
  menus and HUD keep out of the picture.
* `freeze()` — what to feed `Pace::set_paused` (box 4): by default the
  world stands while photographing; `set_freeze(false)` for live mode.
* `press()` arms one request (F12 works outside the mode too);
  `take_request()` names it — `shot-0001`, `shot-0002`, … (slot-safe
  names, monotonic counter, saveable via `set_zaehler`).
* `meldet(&shot, ok)` — the renderer reports; `letzter()` drives the
  HUD toast, and with `set_one_shot(true)` a successful shot leaves the
  mode automatically.

The engine never reads a clock here: names count up, and any timestamp
the game wants in the filename it appends itself.

## Capture (`WgpuBackend`)

`backend.shoot_png(path)` arms the next genuinely rendered frame; just
before present the color target (swapchain piece or offscreen target)
is read back, BGRA-swizzled if needed and written as a PNG through
`re-io`. `take_shot_report()` answers once with
`Ok(path)`/`Err(reason)`. Frames the compositor skips (hidden window,
outdated swapchain) cost nothing: the order stays armed until a frame
actually paints.

Game-side wiring, three lines per frame:

```rust
if let Some(shot) = photo.take_request() {
    backend.shoot_png(shot_dir.join(shot.datei()));
    armed = Some(shot);
}
if let Some(report) = backend.take_shot_report() {
    if let Some(shot) = armed.take() { photo.meldet(&shot, report.is_ok()); }
}
```

Headless games and the CI pins use the same idea through
`readback_rgba` + `re_io::png::write_png_rgba8` directly.

## Proven on GPU

`crates/re-wgpu/tests/schuss.rs` renders through the software adapter,
shoots a real PNG, checks signature, dimensions and a red core pixel,
and asserts the report is one-shot — the same adapter that produces the
image pins.
