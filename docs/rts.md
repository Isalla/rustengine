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
rts.waehle    → select: ids, point+radius, or rectangle
rts.befehl    → order: nav A* plans a path for every selected unit
rts.takt      → step the world: paths walk off, arrivals are logged
rts.tauche    → dive: the camera glides from overview to a unit
rts.faden     → spin the transition on: emits `angesetzt`/`entlassen`
rts.ueberblick→ release: the camera glides back to the free anchor
rts.stand     → the whole state: grid, roster, selection, view, log
```

The view word is the round trip made visible: `ueberblick` →
`ueberblendung` → `ego` → `ueberblendung` → `ueberblick`, and with it
who owns input that frame (`kamera` or `einheit`) — exactly what
`re_world::ego`'s `ControlMode` and `InputOwner` say. No scene
rebuild happens anywhere: the same units keep marching while the
camera dives and returns.

## Determinism

The roster walks in id order, A* plans in roster order, the event
ring is a fixed 32-slot FIFO — the same `dt` sequence replays
byte-identically (`zwei_laeufe_sind_bytegleich` pins it). Like
`behavior.*` and `prof.*`, the core is runtime: it never writes
history, and a test guards that too.

## What is deliberately not here

- **Mouse in the viewport** — click-picking and drag-boxes need the
  GUI layer's input routing; until then `rts.waehle` is the door the
  panel will call. This is the honest half left open.
- **A demo binary** — the loop above is scripted through the doors;
  a playable `re-editor --rts` showcase mode is the next box.
- **Combat, economy, fog** — the slice exercises the *round trip*,
  not genre balance. Speed is one shared constant.
- **Ross games** — this spine lives in the editor crate; shipping it
  into `.rex` games is the `re-agent`/Ross docking path, not here.

## Doors

| Door | Contract |
|---|---|
| `rts.aufbau` {raster, einheiten} | rebuild the slice (default: 64×64, 3 units) |
| `rts.stand` {} | grid, roster, selection, view, last 32 events |
| `rts.waehle` {ids \| punkt+radius \| rechteck} | replace the selection |
| `rts.befehl` {ziel} | A* march order for everyone selected |
| `rts.takt` {dt} | one step: paths walk, arrivals logged |
| `rts.tauche` {id} | attach the ego camera to a unit (blend starts) |
| `rts.faden` {dt} | advance the blend; reports `angesetzt`/`entlassen` |
| `rts.ueberblick` {} | release back to the strategy camera |
