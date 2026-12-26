# RTS vertical slice: the round trip as a playable spine

The engine's signature is the seamless glance-change: strategy
overview and unit first-person over the same world, no loading
screen. This slice is the first thing that *plays* that promise end
to end — select, command, march, dive into a unit, come back — as a
pure CPU core behind the `rts.` doors (`re-editor`, module `rts`).

## The core

A `Scheibe` (slice) holds a navigation grid (`re-editor::nav`), a
roster of units, a selection set, and the handoff itself
(`re-world::ego`). One door each for the classic loop:

```
rts.aufbau    → lay the scene: grid, bars (blocked rects), roster
rts.waehle    → select: ids, point+radius, rectangle, or group slot
rts.gruppe    → stash the selection in slot 1..=9 (the hotkeys)
rts.befehl    → order: nav A* plans a path for everyone selected —
                over a chain of waypoints, optionally holding formation
rts.halt      → stop: selected units lay their paths down
rts.takt      → step the world: paths walk off, arrivals are logged
rts.tauche    → dive: the camera glides from overview to a unit
rts.faden     → spin the transition on: emits `angesetzt`/`entlassen`
rts.ueberblick→ release: the camera glides back to the free anchor
rts.schau     → showcase: a scripted piece marches and dives on its own
rts.klick     → mouse: a viewport pixel (or drag-box) picks on the ground
rts.stand     → the whole state: grid, roster, selection, view, log
```

The view word is the round trip made visible: `ueberblick` →
`ueberblendung` → `ego` → `ueberblendung` → `ueberblick`, and with it
who owns input that frame (`kamera` or `einheit`) — exactly what
`re_world::ego`'s `ControlMode` and `InputOwner` say. No scene
rebuild happens anywhere: the same units keep marching while the
camera dives and returns.

Above the loop sits the command depth: selection groups on slots
1..=9, waypoint chains (`folge`) that stitch several legs into one
path, and `formation: true`, which keeps every unit its offset to the
selection centroid — with an honest fall back to the bare waypoint
where formation slots land in a wall. The roster plans, a BTreeMap
stores: no coin flips anywhere in the chain of command.

On top sits the showcase (`rts.schau`): a piece is a script of
timestamped door calls — `{zeit, tuer, argumente}` — started with
`start` (a list, or `true` for the built-in eight-step Muster choreography
that plays the whole round trip). While a piece runs, the editor's
frame loop pumps `rahmen` each frame; the pump walks the world in a
fixed 1/60 s step regardless of frame rate and fires every matured
step in time order. A failed step logs honestly and the piece plays
on — choreography is data. When the last step has fired and the world
comes to rest (no open paths, no open blend), the curtain falls by
itself.

The mouse reaches the slice through `rts.klick`: the door takes the
editor camera and the viewport size, drops a pixel ray onto the
ground with the very kernel the editor's click-picking uses, and
selects the nearest unit within a radius — or, for a drag, everything
inside the box's ground rectangle. The same door with `modus:
"befehl"` is the right-click: the selection marches to the point
struck (or to the unit hit), holding formation. The editor's frame
loop routes both buttons through this door while a slice lives — a
left click or drag-box selects (the camera look holds still for the
box's duration), a right click commands — and the digit keys are the
group slots: with a selection they stash it via `rts.gruppe`, without
one they recall the slot (`rufen`). While a drag runs, the box is
drawn as a rubber-band over the viewport — cyan for a select drag,
red for a command drag, clipped to the field, from the same corners
the release will pick. Mouse and keys say exactly what the agent
says to the world, through the same doors.

## Determinism

The roster walks in id order, A* plans in roster order, the event
ring is a fixed 32-slot FIFO — the same `dt` sequence replays
byte-identically (`zwei_laeufe_sind_bytegleich` pins it, and
`zwei_schau_laeufe_sind_bytegleich` pins the showcase under an uneven
frame sequence). Like `behavior.*` and `prof.*`, the core is runtime:
it never writes history, and a test guards that too.

## What is deliberately not here

- **A player panel** — the mouse (left select, right command, with
  its rubber-band) and the digit keys (group slots) reach the slice,
  but there is no panel to pause the showcase or show the event ring;
  the showcase still runs itself through the doors (`rts.schau`).
- **Combat, economy, fog** — the slice exercises the *round trip*,
  not genre balance. Speed is one shared constant.
- **Ross games** — this spine lives in the editor crate; shipping it
  into `.rex` games is the `re-agent`/Ross docking path, not here.

## Doors

| Door | Contract |
|---|---|
| `rts.aufbau` {raster, einheiten} | rebuild the slice (default: 64×64, 3 units) |
| `rts.stand` {} | grid, roster, selection, groups, view, last 32 events |
| `rts.waehle` {ids \| punkt+radius \| rechteck \| gruppe} | replace the selection |
| `rts.klick` {kamera, feld, pixel \| rechteck, radius?, modus?} | mouse pick on the ground: nearest unit or box select; `modus` `"befehl"` = right-click march order |
| `rts.gruppe` {nr} / {nr, rufen} / {} | stash selection in slot 1..=9 / recall a slot / list slots |
| `rts.befehl` {ziel, folge?, formation?} | A* march order for everyone selected |
| `rts.halt` {} | selected units lay their paths down |
| `rts.takt` {dt} | one step: paths walk, arrivals logged |
| `rts.tauche` {id} | attach the ego camera to a unit (blend starts) |
| `rts.faden` {dt} | advance the blend; reports `angesetzt`/`entlassen` |
| `rts.ueberblick` {} | release back to the strategy camera |
| `rts.schau` {start \| rahmen \| stop} | scripted showcase: start the piece, spin one frame (fixed 1/60 world step), close the curtain; bare {} reports |
