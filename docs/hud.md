# Player HUD & widget kit (M21)

The editor frontend's toolkit (M3, `re-render::ui`) was always
platform-free — but a game should not re-collect mouse edges every
frame. `re-hud` is that toolkit reduced to a runtime the player can
hold: a thin crate that turns platform events into widget input and
ships the three pieces a player's everyday needs on top.

## Architecture rule

`re-hud` knows no window and no GPU. It reads `InputEvent`s from
re-platform's `input` module (pure data — works on native and wasm
alike) and paints into a
`DrawList` the driver (e.g. `WgpuBackend::render_with_ui`) lays over
the same color target the editor uses. Same door, smaller room.

## `HudFeed` — events in, `UiInput` out

`apply(ev)` per event, `input(&state)` once per frame; every edge is
consumed exactly once (the pointer *position* persists, presses do
not). It maps:

* mouse move / left button / wheel (±1 notch → 24 px, the editor's
  factor) / Shift & Ctrl for scrubbing,
* keyboard: Tab (Shift reverses), Space and Enter fire only while a
  widget holds the keyboard focus — jumping stays the game's,
* touch: began → press, ended/canceled → release outside,
* **gamepad**: D-pad and left stick walk the tab ring (stick edges
  fire once and re-arm at center — no scrolling machine-gun at the
  ends), South (A/Cross) activates the focused widget like Space,
  `PadLost` forgets the stick zones.

## `kit` — anchors, bars, lists

* `anchor_rect(Anchor, size, screen, pad)` — nine screen anchors,
  resolution-ratio agnostic, non-finite input falls flat instead of
  panicking.
* `bar(ui, rect, frac)` — themed progress bar, clamped (a broken
  counter cannot paint over the picture).
* `list(ui, id, area, row_h, items, selected)` — scrollable fixed-row
  list; only visible rows paint, ids (`<id>#<n>`) are position-stable
  so hover/drag/focus survive scrolling. Every row is a `selectable`,
  hence tab-ring and gamepad traversable; returns the clicked row.

Buttons, selection and drag themselves are plain `Ui` widgets from M3,
unchanged and borrowed.

## `Hud` — the grabbable shell

```rust
// per tick:
for ev in events { hud.apply(ev); }
let mut ui = hud.frame(Rect::new(0.0, 0.0, w, h), &theme, &atlas, None);
if re_hud::kit::list(&mut ui, "pause", panel, 24.0, &items, sel).is_some() { /* … */ }
ui.end();
backend.render_with_ui(&camera, &batches, Some((&ui.draw, &atlas)))?;
```

The photo-mode HUD switch (box 6) plugs in in front: while
`Photo::hud_sichtbar()` is false, simply skip the frame call.

## Proven

`feed.rs` tests pin edge-once semantics, repeat-filtering, the
stick re-arm and touch mapping; `kit.rs` tests pin the nine anchors,
bar clamping, clicked-row hits across scrolling and the honest
end-to-end path: D-pad rings the focus, South fires the focused row.
