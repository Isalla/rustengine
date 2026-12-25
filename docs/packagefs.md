# Package filesystem (M10)

`crates/re-pack` is the mountable, compressed game-data archive — the
MPQE/.pak idea in one honest file format called **RPAK1**. One archive
holds a whole tree in a single blob with a seek table on top, so
loaders can read one file — or one byte range of one file — without
unpacking anything else. Patches are just more archives: a mount
stacks them, the topmost wins.

The crate ships the library and the `re-pack` tool
(`create|list|extract|verify|patch|delta|falte`).

## File layout

```
[ data region ][ seek table ][ footer (64 B) ]
```

All integers little-endian. No timestamps anywhere: the same tree
packs to byte-identical archives (the parity doctrine).

### Footer (exactly 64 bytes, at end of file)

| Off | Size | Meaning |
|----:|-----:|---------|
| 0   | 8    | magic `RPAK1\0\0\0` |
| 8   | 4    | format version, currently `1` |
| 12  | 4    | `block_size` (plain bytes per block; 0 = one block per file) |
| 16  | 8    | `entry_count` |
| 24  | 8    | `index_offset` |
| 32  | 8    | `index_len` |
| 40  | 8    | `data_end` (must equal `index_offset`) |
| 48  | 8    | reserved, must be 0 |
| 56  | 8    | padding, must be 0 |

### Seek table record (per file, sorted by path, byte-wise)

| Size | Field |
|-----:|-------|
| 2    | `path_len` (u16) |
| n    | `path` — UTF-8, slash-separated, relative, no leading `/` |
| 1    | `method`: `0` = stored, `1` = zstd |
| 1    | flags, reserved, must be 0 |
| 2    | reserved, must be 0 |
| 8    | `size` (plain bytes; must equal the sum of block sizes) |
| 4    | `block_count` (≥ 1; an empty file has one block of size 0) |
| 12·n | per block: `comp` (u64), `plain` (u32) |
| 32   | SHA-256 of the complete plain content |

Block payloads sit in the data region in table order, back to back; a
file's `data_start` is the cumulative sum of preceding `comp` values.

## Reader contract

`Archive::open` verifies the magic, version, footer arithmetic
(`index_offset + index_len == len − 64`, `data_end == index_offset`,
reserved bytes zero), record self-consistency (size = Σ block sizes),
full table consumption and the sort order. A lying archive is
rejected at open time, never trusted as a hint.

Reads always check the SHA-256 of the reassembled content.
`read_range(path, off, len)` decompresses only the blocks the range
touches — that is the random-access promise. The reader is
`ruzstd` (pure Rust, same decoder as `re-io`); the writer is `zstd`
level 3, single-threaded.

## Mounts and patches

`Mount::open([base, patch1, patch2])` stacks archives; on path
collisions the last-mounted archive wins. `Mount::extract` writes the
visible union. Deletions are not encoded in patches: the launcher
decides the final file set from `buildkit diff` manifests
(`docs/buildfarm.md`) and mounts accordingly.

`re-pack patch <tree> -base <base.rpak> -o <patch.rpak>` packs only
files that are new or whose SHA-256 differs from the base — a patch
carries no unchanged baggage.

## Tool

```
re-pack create   <tree> -o <out.rpak> [-stored] [-block <bytes>]
re-pack list     <archive.rpak>...
re-pack extract  <archive.rpak>... -o <dir>
re-pack verify   <archive.rpak>...          # exit 1 on any damage
re-pack patch    <tree> -base <base.rpak> -o <patch.rpak> [-stored] [-block <bytes>]
re-pack seal     <archive.rpak>...          # sidecar manifest
re-pack check    <archive.rpak>...          # recheck sidecars (exit 1 on drift)
re-pack assemble <release.toml> -o <staging># build the release staging tree
re-pack doctor   <staging> [-strict]        # certification hygiene audit
re-pack update   plan|apply|check <staging> [-from http://…] [-max <bytes>]  # M24
re-pack kette    pruefe|zeige|weg <kette.jsonl> [-stand <hex>|-auslage <dir>] [-nach <hex>|-version x.y.z]  # M24
```

Multiple archives at `list`/`extract`/`verify` are one overlay stack
(last wins). `-stored` writes method 0 (golden tests, tiny data),
`-block` sets the plain block size (default 1 MiB).

## Certification helpers & publishing pipeline (M10)

The NDA part of console certification (SDK-required TRCs, kit
delivery) lives in private repos. Everything that does not need an
NDA ships here:

**Sealed packages.** `re-pack seal` writes a sidecar
`<name>.rpak.manifest.jsonl` — one record line plus footer, exactly
the manifest JSONL contract from `docs/buildfarm.md`, so
`buildkit verify` accepts it unchanged (cross-tool gate: Go verifies
Rust's staging manifests). `re-pack check` re-reads the sidecar and
exits 1 if the archive drifted or was swapped. The launcher verifies
a package before mounting; the mount itself then re-checks per file.

**Release staging.** A `release.toml` is a flat description of the
shipping tree:

```toml
name = "unser-spiel"        # lowercase [a-z0-9.-], segments on . and -
version = "1.4.2-rc.1"      # Semver 2.0, no leading zeros
file = readme.txt -> readme.txt
file = core.rpak -> packages/core.rpak
```

`re-pack assemble` copies each source to its destination (targets
must be relative, slash-separated, no escapes, no duplicates), seals
every `.rpak`, writes `release.info` (`<name> <version>`) and emits
`launcher.manifest.jsonl` over the visible file set (not the
manifest itself, not the sidecars). The build is deterministic: same
sources, byte-identical staging.

**Doctor.** `re-pack doctor` audits a staging tree the way
certification day does: every file must be UTF-8 text unless it is a
`.rpak`, no file may leak absolute build-machine paths (NAS device
roots, `nas/`-project roots, Unix or Windows home directories — the
patterns are assembled at runtime so this repository never carries
them), manifests must withstand the reader contract, archives must
verify. Findings print as `<path>: <reason>`; `-strict` exits 1 on
any finding.

## The update chain (M24)

The delivery cycle lives in `re-pack::update` and is launcher-side,
never engine-side: the engine only opens stacks. Four pieces:

- **Diff as a plan.** `update::diff(old, new)` takes two manifest
  states (footer verified first — a lying manifest is an error,
  never a hint) and classifies each row with the same three words
  as `buildkit diff`: added, removed, changed. The plan names the
  bytes to fetch — that is the honest patch size.
- **Fetch.** `update::hole` speaks HTTP/1.1 through the standard
  library (the same pattern as `re-agent/src/http.rs`): plain
  `http://` only, human-set endpoints only, no chunked streaming,
  one honest size cap. ADR-0004 leaves no other choice — update
  checks that phone home are forbidden; a human sets the source.
- **Run.** `update::anwende` fetches the target manifest
  (`launcher.manifest.jsonl`), diffs it against the local state,
  loads every added/changed file and writes each one only after
  its SHA-256 checked out. The new manifest lands last: a failed
  run leaves the old state untouched and falling back to it stays
  clean.
- **Deletion semantics.** Whatever left the target manifest is
  deleted from the staging tree — patches deliberately never carry
  deletions; the manifest decides. `update::pruefe_auslage` checks
  the files against the manifest (SHA per file),
  `update::pruefe_stapel` casts the same eye over a mount stack
  without unpacking it (SHA from the seek table); a path the
  manifest no longer knows is a finding there.

The tool shows it:

```
re-pack update plan  <staging> -from http://host/path   # show only
re-pack update apply <staging> -from http://host/path [-deltas]  # fetch, verify, delete
re-pack update check <staging>                          # staging vs its manifest
```

## Binary delta (RDIF1, M24)

The update chain thinks in file grain: `changed` means fetching
the whole new file. On a multi-megabyte mesh blob that turns one
moved line of vertex data into a full download — measured, that
is too coarse (see below). `re-pack::delta` is the finer path.
Its container, **RDIF1**, is a fixed head plus two compressed
streams:

| Size | Field |
|-----:|-------|
| 8 | magic `RDEL1\0\0\0` |
| 8 | new file length |
| 8 | control stream length (compressed) |
| 8 | data stream length (compressed) |
| 32 | SHA-256 of the base file |
| 32 | SHA-256 of the target file |

- **Control stream.** LEB128 instructions, one opcode byte each:
  `0 len` takes `len` literal bytes from the data stream;
  `1 len off` copies `len` bytes from the old file at `off` —
  and the data stream carries the *difference* to those base
  bytes, so untouched runs become runs of zeroes.
- **Both streams** ride zstd level 3, the same level the
  archive blocks use.
- **Matches** come from a suffix array over the base (prefix
  doubling with stable counting sorts — ties resolve without
  comparing data, so the table, and with it the delta, is
  bit-identical on every re-bake). Greedy cover: longest match
  at the current position, else one more literal.
- **Both ends are checked.** `delta::anwende` refuses a base
  whose SHA differs from the head, refuses a result whose SHA
  differs, and survives torn or lying streams as errors — a
  wrong delta never becomes a half picture.

Delivery is a side-by-side offer: the delta lies at
`<path>.rdif` next to the file. `update::anwende_deltas` (tool:
`update apply … -deltas`) tries it per changed file against the
locally held old file and falls back to the whole file whenever
the offer is absent, built on another base, or fails to apply —
`Lauf::gezogene_bytes` counts what truly crossed the wire.
Plain `update::anwende` never asks for a delta: the defaults
from boxes 1–4 stay bit-identical. A delta binds exactly one
base; longer routes still walk the chain edge by edge.
The publishing side lays the offers itself: `assemble … -vorher
<old-shelf>` (library: `release::lege_delta_angebote`) bakes a
`<path>.rdif` beside every file that also stood in the previous
shelf and changed — new, unchanged and meta files get none, and
the manifest deliberately does not list offers. `doctor` verifies
what a shelf can prove about an offer: magic, header, and the
promised target SHA against the neighbouring file.

```
re-pack delta <old> <new> -o <out.rdif>   # bake, deterministic
re-pack falte <old> <in.rdif> -o <new>    # apply, both ends verified
```

The measurement that earns this section is gated too:
`tests/koernung.rs` runs it on real bytes — a 2 MB blob with
one byte changed every 20,000 moves 2,097,152 B through the
chain and 1,018 B through the delta; two edits in a 577 KB
blob: 179 B; 100 KB prepended to a 622 KB blob: 84% off.

## The version chain (M24)

Which patch applies to which build is a map, not a guess, and the
map lives in `re-pack::kette`: a JSONL book, one edge per line. An
edge carries *both* ends as chain digests — the manifest state it
pulls on (`from`) and the state it leaves behind (`to`). The version
number is a label; two staging trees can share a number and still be
different states, so only the hash bracket decides.

```
{"patch":"1.1.0","base":"1.0.0","archive":"patches/game-1.1.0.rpak","from":"<64 hex>","to":"<64 hex>"}
```

`base` is the number the patch was sold for; `"*"` means any number
— the `from` hash decides anyway. `kette::weg` searches the shortest
edge path from state to state; `kette::weg_nach_version` to the
state a version produces. Several edges may build one version (forks
happen): the shortest path wins, on a tie the lexicographically
smaller target state, so the answer is fixed. No path is an error
that names the known map — there is no silent fallback to a nearby
number. `kette::folge` compares numbers through the same Semver gate
as `release.toml`: prereleases order before releases, build metadata
is equal.

```
re-pack kette pruefe <kette.jsonl>                                  # contract check
re-pack kette zeige  <kette.jsonl>                                  # the map as text
re-pack kette weg    <kette.jsonl> -stand <hex> -version 1.2.0      # resolve the route
re-pack kette weg    <kette.jsonl> -auslage <dir> -nach <hex>       # state from a tree
```

Downloading and applying each step of a route is `update`'s job (the
section above); the chain book only answers which edge pulls at the
current state.

## Guarantees the tests pin

`crates/re-pack/tests/packagefs.rs`: golden bytes for a stored
archive (layout changes cannot slip in unnoticed), byte-identical
double packing, range reads across block and EOF boundaries, overlay
precedence, SHA detection of a flipped data byte, footer tamper
rejection, empty trees.

`crates/re-pack/tests/release.rs`: the chain digest re-derived by
hand from the contract text (language-neutral golden), a manifest
reader rejecting lying footers and records, seal/check round trip
plus swap detection, deterministic staging whose records and footer
match the tree byte-for-byte, release.toml rejecting bad names, bad
Semver and escaping targets, doctor finding path leaks, binary
intruders and tampered manifests.

`crates/re-pack/tests/delta.rs`: the RDIF1 round trip over the
awkward cases (empty ends, disjoint data, moved runs), bit-identical
re-bakes, wrong-base rejection, and a corruption battery that must
always end in an error, never in a half picture;
`tests/koernung.rs` pins the grain measurement itself on real
bytes.

Related: [ross-export](ross-export.md) · [buildfarm](buildfarm.md) · [console-porting](console-porting.md)
