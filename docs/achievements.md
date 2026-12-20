# Achievements & statistics (M21)

The certification neighbours' ledger (M10): `re-platform::achievements`.
Pure bookkeeping — no console SDK, no display, no clock. Console
backends later read this sheet and push it into their trophy systems;
the engine already uses the same unlock moment for toasts, HUD and
haptics.

## `Stats`

Named numeric cells (`add`/`set`/`get`, missing reads `0.0`). A
BTreeMap keeps everything in name order ⇒ canonical bytes; non-finite
values are straightened to `0.0`, names go through one gate (≤ 128
bytes, no control characters).

## `Achievements`

Definitions come from game code (`Definition::schalter` for a flip
switch, `Definition::balken` for a bar with a target, `.versteckt(true)`
for surprises). State travels separately:

* `erreiche(id)` / `setze(id, wert)` / `mehre(id, menge)` answer an
  `Aenderung { bekannt, entsperrt, neu }` — `neu` fires **exactly
  once**, in the frame the bar crosses its target. That is the toast/
  haptics/console-pop signal.
* Trophies never relock: once free, lower progress keeps them free
  (console doctrine). `zuruecksetzen()` is for New Game+.
* `speise_aus(&stats)` feeds every bar from the stats cell of the same
  name — the bridge that makes statistics drive achievements.
* `abholen()` drains the queue of freshly unlocked ids for pollers
  (overlays, adapters); `prozent(id)` and `fortschritts_grad()` answer
  0..=1 for bars and the overall "gamerscore".

## Persistence

`encode()`/`decode()` store **state only** (progress values + unlocked
flags, strict little-endian `RACH`/`RSTA` blocks) — definitions are
code. Unknown ids survive decoding untouched, so a save can load before
the game registered its definitions and the values meet the
definitions at boot. Both ledgers are byte-deterministic twins:
same state ⇒ same bytes, and the payload rides happily inside an
`RSAV1` save slot (box 3).
