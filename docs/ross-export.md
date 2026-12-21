# Ross export — `.rpp` install packages and `.rex` payloads (re-pack)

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
`re-pack assemble` (Rpaks, a signed `spiel.rex`, icon).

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

## Publisher certification

`PublisherList` mirrors Ross' `Verlegerliste`: keys are 1..=32 bytes of
printable ASCII, publisher names are 1..=48 bytes of printable ASCII, and a
duplicate key is rejected. `publisher(key_id)` returns a name only for an
exact certified key; an unknown key stays `None`. `PublisherVerifier` wraps
another `SignatureVerifier`, checks this certification first, and only then
calls the crypto backend. It works for both RPP1 and the engine's REX1
trailer.

For the CLI, `-publishers <file>` reads a deliberately local, strict text
configuration — not a field in a Ross package:

```text
key_id<TAB>publisher name
```

There is one entry per line; empty lines are ignored and CRLF is accepted.
There are no comments, quoting, or trimming: a tab is the only separator,
and every other character must satisfy the limits above. The file is an
engine-side trust configuration and must be protected/authenticated by the
operator; it is never read from the package being checked.

## Crypto hooks

Like Ross itself, the container is crypto-backend-free: `Digester`,
`Signer` and `SignatureVerifier` are traits. Ross runs placeholder
backends until its crypto release (docs/08: ed25519 + BLAKE3); the
engine ships matching placeholders — `Sha256` as digest, `DevSigner`
echoes the digest as signature. That is *mechanics without trust*:
`ross-check` honestly reports foreign keys as "foreign or open — the
publisher list decides". With `-publishers`, `DevEchoVerifier` checks only
the echo and `PublisherVerifier` supplies the certification gate; neither
makes the placeholder a production signature. Swapping in the production
backend is one impl block once Ross freezes its crypto.

## The `.rex` payload (Ross §17)

`.rpp` is the install package — the launchable file inside it is
`.rex`: **ELF64 + signature**, always 64-bit (Ross has no 32-bit
loader), and the extension is display and association only, never a
trust anchor (`bild.pdf.rex` trick). Ross' target picture defines this
but its loader code does not exist yet — so `re_pack::rex` builds the
manufacturing side and stays honest about what is frozen:

* `elf64_pruefen` enforces the launch rules exactly: ELF magic, class
  64, little-endian, EV_VERSION 1, `ET_EXEC` or `ET_DYN` (PIE),
  machine x86_64, program headers inside the image. A binary Ross
  could never load does not leave the export.
* `signiere` appends a signature trailer mirroring the RPP1
  conventions (same caps, same "sign everything before the block"
  rule), readable backwards and losslessly strippable:

  ```text
  rex = elf | sig | key_id | key_id_len u16 | sig_len u32 | "REX1"
  ```

  The digest covers the ELF alone. The trailer sits behind everything
  — an ELF loader maps through program headers and never notices it;
  a signed `.rex` launches byte-identically to the plain ELF (tested
  with the engine's own binary, which is an x86_64 `ET_DYN` PIE).
* The crypto hooks are the same traits as the container — one
  production backend drop-in covers both formats.

Freeze honesty: the `REX1` schema is a documented engine-side
proposal, not a Ross standard. When Ross freezes its loader, the
trailer swaps clothes; the validation logic and traits stay.

## The tool

```text
re-pack rex sign <elf> -o spiel.rex [-key-id k]
re-pack rex check <spiel.rex>... [-key-id k] [-publishers file]
re-pack ross <baum> -name game.raider -version 0.1.0 \
        [-o paket.rpp] [-class optional] [-cap display]... [-key-id k]
re-pack ross-check <paket.rpp>... [-key-id k] [-publishers file]
```

The full Ross chain: build the game (`x86_64-unknown-linux-gnu` is the
engine's main target — its output is a valid `.rex` candidate),
`rex sign` it, drop it as `spiel.rex` into the `assemble` staging, and
`ross` wraps the whole staging into an installable `.rpp`.

`ross` packs a whole tree deterministically (same sort discipline as
`.rpak`: no timestamps, fixed order — two runs are byte-identical).
`ross-check` reads structure + manifest and reports the signature
standing honestly. Default key id is `re-pack-dev`. With `-publishers`,
both check commands report the publisher name from the certified key and
reject an uncertified key before calling the placeholder verifier. In this
explicit trust mode, an invalid, uncertified, or missing signature makes the
command exit with status 1 (after checking all supplied files). Without
`-publishers`, the commands remain informational reports.

## Interop proof

`crates/re-pack/tests/ross.rs` pins the layout against a hand-built
`RPP1` golden image (field widths and order cannot drift), sends a
tampered byte through the rejection path and parses the manifest
grammar against Ross' acceptance and refusal cases.
`crates/re-pack/tests/rex.rs` does the same for `.rex`: golden trailer
bytes, the full form-rejection chain (32-bit, big-endian, wrong
version, `ET_REL`, `ET_CORE`, wrong machine, escaping program headers)
and a live round trip on the engine's own test binary — a real x86_64
`ET_DYN` PIE gets signed, verified and stripped byte-exact. Against a
live Ross checkout both directions were verified once (2026-12-20):
an engine-packed `.rpp` (holding a signed `spiel.rex`) went through
`rossmod::container::Package::inspect` and `rossmod::manifest::parse`
— accepted; a `Package::pack` output from Ross went through
`ross::inspect` and `manifest_parse` — accepted, its toy signature
honestly flagged as foreign. That probe lives in `.tmp` (it
path-depends on the Ross checkout) and is not part of CI, which
builds the engine alone.

## Honest edges

Ross' `verify_signature` expects *its* digest backend; with the engine
`Sha256` the echo signatures cross-verify only within the engine side.
Ross' runtime gate — signature + hash (§15) + first-start consent
(§17) — is the OS's job; the export produces the *form and the
signature*, nothing that pre-empts consent. The `REX1` trailer is an
engine proposal until Ross freezes its loader (see above). And a
package's own output file must not lie inside the tree being packed —
`doctor` already watches staging hygiene.

Related: [packagefs](packagefs.md) · [console-porting](console-porting.md) ·
[Ross docking](ross-docking.md)
