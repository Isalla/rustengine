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

## 6. Frame plane (Box B)

UDP, one socket per session, length-prefixed frames around §2/§3.
The Box B amendment will document handshake, sequencing, fragment
reassembly and the per-tick fan-out (snapshot on join, deltas after,
computed per observer with the §4 law). Until then this file
specifies planes 1–5 only.
