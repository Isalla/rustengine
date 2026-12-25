# Crash reporting: a fall that leaves evidence

When a process dies, the most valuable witness is the process itself —
if it thought to leave notes. The engine carries a small crash trail
(`re-editor`, module `absturz`) that turns "it crashed" into "it
crashed *here*, doing *this*, for *this* reason".

## The trail

`absturz` keeps a rolling ring of 64 breadcrumbs (roughly one second
at 60 fps). Each crumb is a number and a note: the editor's main loop
pushes one per frame (`Rahmen 16.7 ms`), and any code — panels,
scripts, games — can push its own via the `absturz.notiz` door. The
ring is pure runtime telemetry: no clock inside, so the trail is
byte-identical across ARM and x86, and it never writes history.

## The hook

`absturz.haken` (opt-in — nothing is installed by default) sets a
panic hook. On a real panic it writes `absturz-<epoch>-<pid>.txt` into
the chosen directory and then chains to the previous hook. The report
is plain text and reads top-down:

```
RE1 Absturz-Bericht
Zeit: 1766704123
Meldung: index out of bounds: the len is 3 but the index is 7
Ort: crates/.../sand.rs:412:9
Letzte Spuren (aelteste zuerst):
  #571 Rahmen 16.7 ms
  #572 ebnet die duene
  ...
Rueckverfolgung:
  <std::backtrace::Backtrace — force-captured, always present>
```

`absturz.fall` rehearses the same report without dying: it composes
(and, if the hook sits, writes) a report from the live trail. That is
how the trail is proven green in CI — a gate should not have to crash
to show its work. `absturz.spur` reads the ring, `absturz.vergess`
clears it, `absturz.haken` with `aus: true` removes the hook again.

## What is deliberately not here

- **Minidumps** — a real `.dmp` needs a breakpad/minidump-writer
  crate. The project adds no dependency crates without a decision;
  the text report is the decided floor. Revisit when the dependency
  gate opens.
- **Hard crashes (SIGSEGV, SIGABRT)** — catching signals means an
  `unsafe` handler in an undefined world; the engine's doctrine keeps
  that out. Panics are the catchable half, and the doc says so.
- **`wasm32`** — the hook exists on native targets only.
- **Ross `.rex` games** — shipped executables die on Ross, where
  crash reporting is the OS's job (`ai.inference` era); this trail is
  the dev-time and editor-time proof.

## Doors

| Door | Contract |
|---|---|
| `absturz.notiz` {notiz} | push a crumb (1..=120 chars), ring holds 64 |
| `absturz.spur` {} | read the ring (oldest first) + hook state |
| `absturz.vergess` {} | clear the ring (runtime — never history) |
| `absturz.haken` {ordner} / {aus} | install / remove the panic hook |
| `absturz.fall` {meldung} | rehearse a fall; writes a file only when the hook sits |
