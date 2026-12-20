# In-game options (M21)

The play-loop kit's options door: `re-platform::options`. A game's menu
reads and writes **the very settings document the editor edits** —
`rustengine/engine.json`, same path rule, same file format, same key
boundaries. No second source of truth.

## The document

```json
{
  "felder":   { "audio.master": 0.4, … },
  "provider": { … }
}
```

`felder` is the flat key→value sheet (`[a-z…].[a-z…]` keys, ≤ 64 chars,
no control characters — the editor's one gate for all write paths);
`provider` is the agent's reserved block. `OptionsDoc` keeps the whole
tree as a JSON value model, so **everything the menu doesn't know
survives every save round-trip untouched** — the residue-preserving
doctrine.

The module carries its own strict JSON reader and canonical writer (no
serde in the seam layer): pretty, two spaces, sorted keys — byte-shaping
the same file serde_json produces, so editor and game alternate writes
without churn.

## Typed view

`doc.options()` answers an `Options` struct: `gfx` (vsync, fullscreen,
resolution scale 0.25..=1, max fps), `audio` (master/music/sfx 0..=1),
`controls` (deadzone, invert-y, and the M21-1 `ActionMap` binding text —
the remap seam lives in the same sheet). Missing or wild values become
clamped defaults: a broken slider can't break the boot.

Writing back is `doc.set_options(&opts)`, which touches **only its own
keys**, and only those that already existed or deviate from default —
a game that never opened its menu never pollutes the shared document.

## File door

* `standard_pfad()` — `$RE_ENGINE_SETTINGS` (empty = off) beats
  `$XDG_CONFIG_HOME` / `$HOME/.config`, under `rustengine/engine.json`;
  without any of them persistence stays honestly off (`None`).
* `laden(path)` — missing file: empty boot, no alarm; broken file: empty
  boot **with the `kaputt` flag** (tolerant boot, same as the editor).
* `speichern(path, doc)` — atomic temp+rename, parents created.

## Testability

All of it is pure except the two file calls: JSON round-trips, escape
and surrogate handling, strict rejection (trailing, dangling comma,
non-object root), clamping, residue survival (an authentic editor file
with a provider block passes through byte-faithfully), default
silence, binding round-trip, and twin-save byte-equality.
