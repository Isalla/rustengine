# Package filesystem (M10)

`crates/re-pack` is the mountable, compressed game-data archive — the
MPQE/.pak idea in one honest file format called **RPAK1**. One archive
holds a whole tree in a single blob with a seek table on top, so
loaders can read one file — or one byte range of one file — without
unpacking anything else. Patches are just more archives: a mount
stacks them, the topmost wins.

The crate ships the library and the `re-pack` tool
(`create|list|extract|verify|patch`).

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
re-pack create  <tree> -o <out.rpak> [-stored] [-block <bytes>]
re-pack list    <archive.rpak>...
re-pack extract <archive.rpak>... -o <dir>
re-pack verify  <archive.rpak>...          # exit 1 on any damage
re-pack patch   <tree> -base <base.rpak> -o <patch.rpak> [-stored] [-block <bytes>]
```

Multiple archives at `list`/`extract`/`verify` are one overlay stack
(last wins). `-stored` writes method 0 (golden tests, tiny data),
`-block` sets the plain block size (default 1 MiB).

## Guarantees the tests pin

`crates/re-pack/tests/packagefs.rs`: golden bytes for a stored
archive (layout changes cannot slip in unnoticed), byte-identical
double packing, range reads across block and EOF boundaries, overlay
precedence, SHA detection of a flipped data byte, footer tamper
rejection, empty trees.
