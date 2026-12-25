# Netcode — the wire contract (M9)

English | [Deutsch](netcode.de.md)

The M9 network path is a **documented file format**, not a library:
the Go service `netd` (server-side interest management) and the Rust
dedicated server/client speak the byte layout below. Cross-language
golden fixtures pin it (ADR-0006): `services/netd/testdata/*.hex` are
read by both test suites — Go proves it writes them, Rust proves it
reads and re-writes them identically.

Principles (see [ADR-0004](adr/0004-no-telemetry-no-phone-home.md),
[ADR-0006](adr/0006-m9-netcode-transport-stdlib-only.md)):

* No transport crates or modules: `std::net` in Rust, standard
  library in Go, no TLS/HTTP/websocket on the frame plane.
* Endpoints are always supplied by a human for the current run;
  `netd` binds `127.0.0.1` by default.
* Determinism first: same values → same bytes, same tables → same
  visibility sets, independent of insertion or map order.

## 1. Primitives

| Element | Encoding |
|---|---|
| integers | unsigned LEB128 varint |
| coordinates, radius | IEEE-754 double, **little endian**, 8 B |
| `team`, flags | 1 B each |
| lists | varint count, then items, **ascending by ID** |

A decoder must reject: truncated frames, trailing bytes, set
reserved-flag bits, non-ascending or duplicate IDs. Pre-allocating
more than 65 536 entries before the bytes exist is forbidden (a
frame must not turn its length field into an allocation bomb).

## 2. Snapshot frame `WBN1`

```
"WBN1" | flags u8=0 | tick varint | count varint | entity ×count
```

## 3. Delta frame `WBD1`

```
"WBD1" | flags u8=0 | tick varint
       | added:   count varint | entity ×count
       | updated: count varint | entity ×count
       | removed: count varint | id varint ×count
```

`updated` repeats the entity's full record — there is no field-level
patching; simpler and verifiable wins over clever.

### Entity record

```
id varint | kind varint | team u8 | flags u8 (bit0 = alive)
pos 3 × f64le | radius f64le | layer varint
```

## 4. Interest law (server side)

An observer (one client view channel) sees an entity iff:

1. **Layer mask:** `entity.layer & observer.layers ≠ 0`
   (layers `0` sees nothing — the mask must be granted).
2. **Life:** dead entities are hidden, except **ghost vision** for
   the observer's own team when `team_vision` is on.
3. **Distance:** `center_distance − entity.radius ≤ observer.range`
   — extent counts: a giant's reach matters, its center may be far.
4. **Budget clamp:** if more than `observer.max` entities qualify,
   the closest win, ordered by (surface distance, id); `max = 0`
   means unlimited.

The visible set is returned sorted by ID. The grid index (default
cell 64 m, matching the lowest world clipmap level) is an
optimisation only — `brute force` and grid must agree draw for draw,
and a Go gate proves it on randomised tables.

## 5. Control plane: JSONL

`netd` on stdio speaks one JSON object per line (tools and AI agents
operate it identically — capability doctrine):

Commands: `hello`, `entity_add {entity}`, `entity_move {id,pos}`,
`entity_remove {id}`, `observer_add {observer}`,
`observer_remove {id}`, `tick`, `reset`, `state`.

Events: `hello`, `ok`, `view {observer,tick,visible}`,
`state {entities,observers,tick}`, `error {why}`. Every line carries
a monotonic `seq`. A broken line answers `error` and the stream
continues.

Entity JSON: `{"id":1,"pos":[x,y,z],"radius":0,"layer":1,"team":0,
"alive":true,"kind":0}`; observer JSON adds
`"range","layers","team_vision","max"`.

## 6. Frame plane (UDP)

One socket per session; default bind `127.0.0.1`, endpoint always
supplied by a human (ADR-0004). Every datagram is one frame:

```
"W" "B" | type u8 | flags u8 | seq varint | ack varint | body
```

`seq` numbers the sender's own outgoing direction; `ack` is the
highest seq seen contiguously from the peer. Bodies are the §2/§3
wire frames or small JSON (hello/move). A datagram payload never
exceeds **1200 B**; larger bodies split into parts sharing one seq —
all but the last clear flag `1` (`last`), and a receiver that opens
assembly for a new seq while parts are pending signals a **gap**.

| type | name | direction | body |
|---|---|---|---|
| 0x01 | hello | client → service | JSON `{observer, entity?}` (observer fields §5; `entity` asks for an owned avatar at the observer's pos) |
| 0x02 | welcome | service → client | JSON `{session, tick_ms}` — session id doubles as observer & avatar id |
| 0x03 | snapshot | service → client | §2 frame, flag `2` (full) set |
| 0x04 | delta | service → client | §3 frame |
| 0x05 | move | client → service | JSON `{pos}` — only the client's own avatar moves |
| 0x06 / 0x07 | ping / pong | both | body echoed |
| 0x08 | bye | client → service | closes the session, scrubs observer & avatar |
| 0x09 | fullreq | client → service | "my view is stale" — next frame is a full snapshot |

Flow: `hello → welcome | snapshot`, then one delta (or snapshot) per
server tick when the observer's visible set changed; a silent world
sends nothing. Lost datagrams are not retransmitted — a gap or
`fullreq` costs exactly one extra snapshot. A client silent for 600
ticks is dropped. Frames that fail to decode, and anything before
`hello`, are discarded without reply (no reflection amplifier).

## 7. Rust attachment

`crates/re-net` mirrors this contract on the client and host side,
std-only (ADR-0006 — no transport crates): `varint`/`codec` re-encode
§1–§3 byte-for-byte, `frame` re-implements §6 including splitting and
reassembly, `interest` is the brute-force reference law of §4, and
`host` mirrors the socket-free session hub. The parity gates replay
the shared goldens under `services/netd/testdata/`
(`snapshot.hex`, `delta.hex`, `interest.txt`), so a drift between the
two languages fails loudly.

End-to-end gates (`tests/e2e_netd.rs`, `tests/e2e_dedicated.rs`) drive
a real `re_net` client over UDP against a real `netd` process and
against the headless `re-dedicated` server: handshake, movement
deltas, ping/pong, MTU splitting of a large snapshot, and the gap →
snapshot recovery of `fullreq`. The `netd` gates need `NETD_BIN`
(the CI job builds it first); without it they skip cleanly —
skipping is never faking.

## 8. Rollback (M29, box 1)

Latency hides itself in front of the player, determinism stays
behind it — that is the doctrine of `re_net::rollback`. The module
carries a tick-grid step mechanism over a foreign step function
`FnMut(Tick, &[Input], &Z) -> Z`: re-net stays crate-free and
invents no game (ADR-0006). The client runs ahead with
[`advance`](crates/re-net/src/rollback.rs) — per known player the
last known input stands in as an estimate, and every estimated tick
is counted — and rolls after late inputs: `note` re-steps from the
input's tick to the tip with the *same* mechanism, so the track is
forced to be the same track. `confirm` is the host's gaze: a tick
whose state differs gets the real one and re-steps upward; a tick
past the tip re-seals the run forward and drops the old history.
The window is honest: corrections older than `window` ticks count
`stale` and wait for a new seal — a run never panics over a
time-barred correction. The truth table is a `BTreeMap` keyed by
`(tick, player)`: sorted order, not hash luck, so a re-run bakes
bit-identical (the determinism doctrine, unchanged).

The input stream itself rides the same primitives as §1: a varint
count, then `player, tick, len, bits` per input, canonically sorted
by `(player, tick)` before encoding — equal sets write equal bytes.
Decoders are as strict as the rest of the crate: truncation,
trailing bytes and allocation bombs are errors, never hints.

`tests/rollback.rs` drives a two-ball traffic as proof material: a
host twin that steps the full stream without guessing and a client
twin that runs ahead and rewind must end byte-identical at the tip;
the same script run twice leaves bit-identical state tracks; stale
corrections and the forward seal have their own gates.

## 9. Gameplay replay (RPL1, M29 box 3)

A replay is the input stream of a match and nothing more: whoever
pushes a recording through the same step mechanism as the live
match (§8) gets the match back, tick by tick, byte-identical — the
determinism doctrine as a storage format. `re_net::replay` carries
the container **RPL1**: magic `RPL1\0\0\0\0`, a varint-prefixed
game name, a varint tick rate (display metadata), the input stream
in the §8 encoding (canonically sorted by `(player, tick)` — equal
sets bake bit-identical bytes), and a trailing FNV-1a checksum
over everything before it. The checksum is hand-made and honest:
it catches corruption and tears, not a determined forger — the
format carries no signature.

Decoders stay as strict as the rest of the crate: wrong magic,
short cuts, trailing bytes, lying length fields, duplicate
`(player, tick)` rows and tick zero are errors, never hints.
`replay::fahren` steps a read stream through a `Replica` in
lockstep — per tick note first, then step, punctual as a host,
with neither guesses nor rewinds.

`tests/replay.rs` (6 gates) pins golden bytes for the layout,
bit-identical re-bakes, a flip-every-byte and cut-everywhere
corruption battery that must always end in an error, and the
proof that the recorded stream replays the live match's full
state track — tick by tick, not just at the tip.

## 10. Lobbies (M29 box 2)

`re_net::lobby` is the waiting-room mechanism: `create` opens a
session (the creator is owner and first member), `join` and `leave`
move players, `search` lays the open sessions out — canonically
sorted by `(name, id)`, so the same command script bakes
bit-identical answers (the determinism doctrine, unchanged). A
journal numbers every state change with a monotonic `seq`; rejected
attempts never dirty it. When the owner leaves, the session closes —
a waiting room without a doorkeeper is none.

Sessions may carry a `secret`; a join must match it, compared in
constant time over the content. This is a doorstep, not encryption:
secrets ride the wire in the clear. Real session encryption needs
crypto, and this crate neither hand-rolls crypto nor takes a
dependency (ADR-0006) — it stays an honest leftover of the box. The
listing never carries the secret, only a `privat` flag.

The JSONL skin (same style as §5, one object per line) parses
`lobby_create`, `lobby_join`, `lobby_leave` and `lobby_list` (with
`prefix`, `region`, `public_only`, `limit`), and `Lobby::anwenden`
answers one line with keys sorted as `json.Marshal` would write them
— errors answer `{"ereignis":"error","seq":…,"why":…}` and the
stream continues. Limits are hard: names ≤ 64 bytes, region ≤ 32,
players ≤ 256, secrets ≤ 64; lying fields are errors, never hints.

`tests/lobby.rs` (8 gates) walks the happy path with its journal
track, pins the rejection battery (unknown, full, duplicate, wrong
secret, name and size limits), the canonical `(name, id)` listing,
the filter and cap behaviour, golden JSONL answers, the no-secret-
on-the-wire rule and a re-run that bakes byte-identical answers and
journal.

## 11. Voice mechanism (M29 box 4)

`re_net::voice` is the mechanism every voice service needs — and
deliberately not a codec: hand-rolling audio codecs violates the
crate's law (ADR-0006), so the wire carries plain PCM16 and swapping
in a codec later means swapping samples, not mechanics. A
`VoiceFrame` is a `seq` plus samples; `kodieren`/`dekodieren` ride
the crate's varints with the usual strictness (truncation, trailing
bytes and lying lengths are errors).

The receiver `Empfang` is pull-driven: the consumer zips frames out
one by one — no clock, no thread, so a run replays bit-identical (the
determinism doctrine, untouched). `einlegen` sorts late, doubled and
distant packets out at a `BTreeMap` window: too late counts `spaet`,
a duplicate in the buffer counts `doppel`, a jump beyond the window
counts `rand`. A missing frame waits `geduld` pulls, then gets
concealed — a fade-out from the last real frame, and the first real
frame back fades in, so gaps don't click; two conceals in a row are
silence. The run starts at the lowest arriving `seq`, so a stream may
begin anywhere, not only at zero. The counters (`gespielt`,
`verdeckt`, `spaet`, `doppel`, `rand`) are exactly what a test pins.

`tests/voice.rs` (9 gates) pins golden wire bytes, the strict decoder
battery, in-order play without blending, reorder recovery inside the
window with patience, the conceal-and-fade-in track with exact fade
values, the discard counters, double-conceal silence, a high-`seq`
start and a re-run baking an identical output track.

## 12. Live surfaces: lobby on the wire, recorder in the host (M29 follow strikes)

Both M29 reading doors grew a consumer that lives inside the running
host — no new daemon, no second physics.

**Lobby command plane (`TYPE_LOBBY = 0x0A`).** The Rust `Host` owns a
`lobby::Lobby`; a client that has said hello may ride the box 2 JSONL
skin over the frame plane: one command object per frame body, one
answer line back on the same kind. The answer is stamped with the
lobby's own monotonic `folge`, so rejected attempts never dirty the
journal and the same command sequence into two fresh hosts bakes
bit-identical answers (gates: `tests/live.rs`). This is a **Rust host
extension**: `netd` never sends the kind and quietly ignores an
incoming one (unknown kinds were always dropped), so the shared
contract in §6 stands untouched and no Go parity bytes move. Lobby
traffic before hello is not served — the old house rule stands:
*ohne Begrüßung wird nichts bedient*.

**Live recorder.** The host writes its input stream along: every
accepted avatar move is kept as `(session, tick)` → frame body, where
the tick is the one the move drives (the next pump fans it out), so
entries always start at 1 and the last move of a tick wins — exactly
what the authoritative world does. `Host::aufnahme` hands the
canonically sorted stream out, `Host::nachspiel(spiel)` bakes it as
an `RPL1` container (head, §8 input rows, FNV tail) — and feeding
that recording through `rollback::Replica` reproduces the live match
tick for tick (the gate replays two avatars to the host's exact end
positions). `re-dedicated --record PFAD` writes the file when the run
ends and reports `{"event":"ded_record",…}` with the byte count.

Honest leftovers: real session encryption still awaits a crypto
decision (ADR-0006, §10), the Go `netd` has no lobby commands on its
stdin yet, the rollback input stream does not ride real `frame`
packets in and out of a live session (§8), and a recording carries no
match results — M21's scoreboard seams are not wired in.
