# Save games (M21)

The play-loop kit's persistence door: **slots**, **autosave** and a
**versioned envelope** — deterministic to the byte. Module:
`re-platform::saves`.

## The envelope (`RSAV1`)

```text
magic   8 B   "RSAV1\0\0\0"
version u32   envelope version (engine's own; currently 1)
schema  u32   payload version (the game's own; migration is the game's door)
stamp   u64   caller-supplied mark (ticks, unix seconds, whatever the game
              compares) — the engine never reads a clock itself
len     u64   payload length (capped at 64 MiB)
payload n B   opaque game state
sha     32 B  SHA-256 over all preceding bytes
```

Little-endian throughout, strict reader: wrong magic, a newer envelope
version, trailing bytes or a flipped bit all answer with an honest
rejection — the reader never guesses (house idiom, same as `re-pack`).

Two version layers, cleanly separated: the **envelope** version belongs to
the engine and only ever gets rejected when unknown; the **schema** version
rides along untouched so the game can migrate its own payload upward.

## Determinism doctrine

Same inputs ⇒ same bytes. The stamp is handed in, never fetched; the
autosave runs on `dt` poured by the game. Twin runs are proven in CI:
encoding the same document twice yields byte-identical files, and a golden
byte fixture pins the format on every machine.

## Slots (`Saves`)

A slot is a file `<root>/<slot>.rsav`. Slot names stay escape-free
(`[A-Za-z0-9_-]`, 1..=48) so paths, menus and text never need quoting.
Writes are **atomic** (temp file + rename) — a crash mid-autosave leaves
the old slot intact. `list()` returns slots sorted by name and silently
skips unreadable files; `remove()` treats "wasn't there" as success.

`Saves::for_app` finds the root the house way: `$RE_SAVES_ROOT` (test
escape hatch) beats `$XDG_DATA_HOME/rustengine` beats
`$HOME/.local/share/rustengine`, then `<app>`. Without any of the
variables, persistence stays honestly off (`None`). Web and consoles will
later hand their own root through `Saves::at` — same door, other backend.

## Autosave (`Autosave`)

Pure logic, no filesystem, no clock: `tick(dt)` collects time and hands
out a slot name every `interval` units — at most one per call, catch-up
ratchets down over later ticks. Names ring through
`autosave-0 .. autosave-(keep-1)`, so the last `keep` rescues survive
without the slot folder ever growing.

The game's loop: `if let Some(slot) = autosave.tick(dt) {
saves.save(&slot, &doc)? }` — done.

## Same door as settings

The binding text from `re-platform::actions` (`name=atom;atom`) and future
options documents are plain bytes to `Saves`: games ship them as payload
or save them beside the slots, whichever they prefer.

## Testability

Everything but `Saves`' filesystem calls is pure: SHA-256 against its
canonical vectors, the golden envelope, twin byte-equality, every rejection
path (magic, version, checksum, trailing, size), slot-name gates, and the
autosave ring — all without a display, pad or disk (the disk test runs
under `TMPDIR` only).
