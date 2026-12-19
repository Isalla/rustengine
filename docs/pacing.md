# Pacing (M21)

The pause seam and time scaling for players: `re-platform::pace`. Pure
arithmetic on the `dt` that `PlatformEvent::Tick` delivers — the
fixed-step core of a game's simulation stays untouched; the seam only
bends how much world time flows per wall tick.

## Contract

`Pace::tick(wall_dt)` answers a `PaceTick`:

* **`game_dt`** — world time for the simulation: scaled by the current
  factor, `0` in the picture freeze. Feed the fixed-step accumulator
  from this.
* **`wall_dt`** — raw wall time: menus breathe, particles in the HUD
  spin, and the pause overlay animates while the world stands.
* **`scale`** — the live factor, for a „0,25×" hint on screen.

Controls: `set_paused` / `toggle_pause`, `set_scale` (target, clamped to
`0..=8`), `set_scale_now` (hard cut), `set_ramp` (seconds per factor
unit — the cinematic slide into slow motion), and `step` for a
single-frame nudge out of the pause menu. `game_elapsed` tracks how much
world time passed since birth — reset it for a new game, persist it as a
save stamp if the game wants.

## Doctrine

The engine never reads a clock: `wall_dt` is poured in, everything else
is arithmetic. Same call sequence ⇒ same numbers on every machine — the
twin test in CI proves it. Negative `dt` is straightened, wild scales
are clamped; a broken options slider cannot break the world.
