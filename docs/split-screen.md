# Split-screen (M21)

The play-loop kit's last door: two players, one machine. It grows in
two seams — the pure camera math in `re-render::camera` (which stays
GPU-API-free, as always) and the frame cycle in `re-wgpu` (which is
where viewports actually paint).

## The math seam

`Viewport { x, y, width, height }` is a pixel rectangle on the target,
origin top-left, Y down — the same convention as image buffers and
wgpu. `split_views(n, w, h)` tiles the target: 1 = whole; 2 = left and
right halves; 3 = whole-height left plus a right column split top and
bottom; 4 = quadrants in reading order. The seam lands so the
lower-numbered part gets the extra pixel on odd measures, so layouts
reproduce exactly on every platform. The parts tile gapless and
overlap-free (a 1-pixel axis may legitimately hand one player an empty
part — more honest than a halved pixel).

Each part reports its own `aspect()` — feed it to `Camera::perspective`
and every player sees proportional geometry, not a squeezed wide-angle.
`view_at(views, x, y)` is the input door: a cursor, a click or a touch
belongs to whichever player's rectangle holds the point (`None`
outside all parts).

## The GPU seam

`WgpuBackend::render_splits(&[SplitView])` paints each `SplitView`
(viewport, camera, batches) into its own rectangle of one shared
target, in one submit. View 0 clears the color target; each later view
loads the color and clears only the depth — a pass clear covers the
whole attachment, not just the scissor, so the honest rule is: holes a
view does not paint show the *first* view's clear color.

Why does every view need its own camera uniform? All uniform writes
ride *before* the submit, and one buffer only keeps the last one — so
views 1..4 draw from freshly built camera slots (`Inner::cam_slot`),
mirroring the camera bind group with its own buffer at binding 0.
View 0 keeps the classic `cam_bind` untouched, and the single-view
path (`render`, `render_with_ui`) still records the exact same command
stream as before the split existed — the image pins never notice.

Per view the pass sets viewport and scissor (only when there is more
than one view), then runs the ordinary batch loop — opaque first,
blended after, terrain and graph programs included. The GPU clock
stamps view 0's scene pass; the UI overlay rides over the whole target
afterwards, HUD panels spanning players as usual. An empty view list
is refused honestly.

```rust
let vp = split_views(2, size.0, size.1);
let views = [
    SplitView { viewport: vp[0], camera: cam_p1(vp[0].aspect()), batches: &b1 },
    SplitView { viewport: vp[1], camera: cam_p2(vp[1].aspect()), batches: &b2 },
];
be.render_splits(&views)?;
let spieler = view_at(&vp, mouse.x, mouse.y); // wer bekam den Klick?
```

## Honest edges

Splits live on the forward path — the deferred chain stays one
full-frame camera (its G-buffer and light passes would need per-view
scissor discipline, a later box). The split count tops out at four,
the local-play convention. Depth clears per view are global, which is
fine because views draw sequentially. And two players sharing one
machine now need what the seam never had to give: per-player input
routing (`view_at` above) and per-player save slots — both live
upstream of this door, in the game.
