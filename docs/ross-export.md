# Ross export — the `.rpp` install package (re-pack)

The engine targets the operating system Ross (`Projekt/os/ross`,
github.com/Isalla/RosS) from tag 1 on: the export takes over the
package format Ross itself uses. Ross calls its install container
**`.rpp` (Ross Program Package)** — `manifest.toml` + files + signature
block, format `RPP1`, implemented on the Ross side by
`rossmod::container` and `rossmod::manifest`.

This does not replace the house format: `.rpak` (RPAK1,
[packagefs](packagefs.md)) stays the mountable game-data archive. The
`.rpp` is the *install* package around it — a Ross release is one
`.rpp` holding the manifest plus the staging built by
`re-pack assemble` (Rpaks, executable, icon).

## Format mirror (`re_pack::ross`)

The module mirrors Ross' container byte for byte (little-endian):

```text
"RPP1" | manifest_len u32 | manifest | n_files u32 |
  [ path_len u16 | path | data_len u32 | data ]* |
  sig_block_len u32 | sig_block
sig_block = key_id_len u16 | key_id | sig
```

The signature covers everything before the `sig_block_len` field. The
caps are Ross' own (1 MiB manifest, 10 000 files, 4 KiB signature
block), the path rules too (relative printable ASCII, no `..`, no `.`,
no leading `/`, ≤ 255 bytes). `inspect` re-reads strictly and refuses
duplicate paths; `verify_signature` checks the signature *before*
anyone evaluates the structure — Ross made that order a security
decision and the export keeps it.

## Manifest grammar

Ross' M1 parser accepts a strict, *flat* TOML subset: `name`,
`version`, `class`, `abi`, optionally `capabilities` — no `[sections]`,
no unknown keys, no duplicates. The `[id] [iface] [role] [grant]`
sections from the target picture (docs/00 §3) are future Ross stages;
writing them today would seal a package Ross rejects. So `Manifest`
validates every field against Ross' exact rules (reverse-dotted
lowercase names, `x.y.z` without leading zeros, `abi = "ross/1"`,
capability charset) and `to_toml` writes what Ross accepts *today*.
`manifest_parse` mirrors the same grammar in the reading direction.

## Crypto hooks

Like Ross itself, the container is crypto-backend-free: `Digester`,
`Signer` and `SignatureVerifier` are traits. Ross runs placeholder
backends until its crypto release (docs/08: ed25519 + BLAKE3); the
engine ships matching placeholders — `Sha256` as digest, `DevSigner`
echoes the digest as signature. That is *mechanics without trust*:
`ross-check` honestly reports foreign keys as "foreign or open — the
publisher list decides". Swapping in the production backend is one
impl block once Ross freezes its crypto.

## The tool

```text
re-pack ross <baum> -name game.raider -version 0.1.0 \
        [-o paket.rpp] [-class optional] [-cap display]... [-key-id k]
re-pack ross-check <paket.rpp>... [-key-id k]
```

`ross` packs a whole tree deterministically (same sort discipline as
`.rpak`: no timestamps, fixed order — two runs are byte-identical).
`ross-check` reads structure + manifest and reports the signature
standing honestly. Default key id is `re-pack-dev`.

## Interop proof

`crates/re-pack/tests/ross.rs` pins the layout against a hand-built
`RPP1` golden image (field widths and order cannot drift), sends a
tampered byte through the rejection path and parses the manifest
grammar against Ross' acceptance and refusal cases. Against a live
Ross checkout the two directions were both verified once
(2026-12-20): an engine-packed `.rpp` went through
`rossmod::container::Package::inspect` and `rossmod::manifest::parse`
— accepted; a `Package::pack` output from Ross went through
`ross::inspect` and `manifest_parse` — accepted, its toy signature
honestly flagged as foreign. That probe lives in `.tmp` (it
path-depends on the Ross checkout) and is not part of CI, which
builds the engine alone.

## Honest edges

Ross' `verify_signature` expects *its* digest backend; with the engine
`Sha256` the echo signatures cross-verify only within the engine side.
The executable inside a game package is a `.rex` on Ross (docs/00 §17)
— producing `.rex` binaries is Ross' loader story, not this module's.
And a package's own output file must not lie inside the tree being
packed — `doctor` already watches staging hygiene.

Related: [packagefs](packagefs.md) · [console-porting](console-porting.md) ·
[Ross docking](ross-docking.md)
