# Build farm & launcher tools (M9)

`services/buildkit` is the Go side of asset build farms and launcher
updates. It ships no server, no queue and no network calls — those
would be invented infrastructure. It ships one honest contract, the
manifest JSONL, that every tool (farm planner today, Rust importer and
launcher tomorrow) can consume deterministically.

## The contract: manifest JSONL

A manifest describes a directory tree (typically the project asset
cache, hash → file, per `docs/architecture.md` §4). It is UTF-8 JSONL
with LF endings:

1. One record line per regular file, sorted by `path` (byte-wise):
   `{"path":"<rel/path>","sha256":"<hex>","size":<bytes>}`
   Field order is part of the contract. Paths are slash-separated and
   relative to the tree root; only regular files are entries.
2. One footer line that commits to everything above:
   `{"kind":"manifest","version":1,"count":<n>,"digest":"<hex>"}`
   `digest` = SHA-256 over every record line plus one trailing LF,
   concatenated in order; `count` = number of record lines.

A reader MUST re-derive `count` and `digest` from the records and
reject a manifest whose footer does not match: a lying manifest is an
error, never a hint.

## Tools

```
buildkit manifest <dir> [-o out.jsonl]        # hash the tree
buildkit verify   <dir> <manifest.jsonl>      # recheck a tree (exit 1 on drift)
buildkit plan     <dir> [-stamp last.jsonl]   # farm plan: skip unchanged, rebuild new/changed
buildkit diff     <a.jsonl> <b.jsonl>         # launcher update list: added/removed/changed
```

- `plan` emits one `{"path","sha256","size","action"}` line per file,
  `action` ∈ `skip|rebuild`. Without `-stamp` everything rebuilds.
  Removed files are absent from the plan — the farm gets no work for
  them; cleanups come from `diff`.
- `verify` emits `{"path","problem"}` lines (`missing|not-a-file|size|
  sha256`) and exits 1 if any; an extra file in the tree is not a
  problem (additions are plan/diff business).
- `diff` emits `{"path","change"}` lines (`added|removed|changed`),
  unchanged paths stay silent.

Everything is deterministic: the same tree always produces byte-
identical output, on every machine and every run (parity doctrine —
mirrors must reproduce step by step, and a golden test pins the exact
bytes).

## Roles

- **Build farm (Go, later):** a worker pool plans with
  `buildkit plan -stamp last-good.jsonl`, imports the `rebuild` rows
  through the Rust import pipeline (the engine stays the reference,
  ADR-0001 capability calls), writes a fresh manifest as the build's
  truth. The stamp is the previous manifest — no database between
  processes (`docs/architecture.md` §4).
- **Launcher (consumer):** `verify` before launch to detect a corrupt
  or partial install; `diff old.jsonl new.jsonl` as the update list.
  Telemetry, if ever wanted, appends JSONL lines — same style, still
  no phone-home (ADR-0004).

## Tests

`go test ./...` (stdlib-only, offline, `GOPROXY=off`):
walk order, golden manifest bytes (the contract, pinned), footer
tamper rejection, all verify drift kinds, plan skip/rebuild, diff
classification and determinism across runs. CI runs every module
under `services/` in the `go` job.
