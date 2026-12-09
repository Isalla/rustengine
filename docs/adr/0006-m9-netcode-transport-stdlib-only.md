# ADR-0006: M9 game transport — stdlib sockets only (amends ADR-0004 rule 5)

English | [Deutsch](0006-m9-netcode-transport-stdlib-only.de.md)

- **Status:** Accepted
- **Date:** 2026-12-04
- **Deciders:** Waldemar Friesen (product), RE engine team
- **Relates to:** [ADR-0004](0004-no-telemetry-no-phone-home.md),
  [architecture.md](../architecture.md), [netcode.md](../netcode.md),
  [security.md](../security.md)

## Context

M9 delivers the netcode service (Go, server-side interest management)
and the dedicated server (headless Rust). ADR-0004 rule 5 requires an
explicit amendment of that ADR before any transport crate enters the
engine's dependency graph. Architecture §2 sketches Go services over
gRPC/protobuf; a frame-oriented game transport on top of TCP+protobuf
would be the wrong tool anyway, and it would drag TLS/HTTP stacks into
a binary whose only network goal is talking to one human-supplied
server.

## Decision

1. **No transport crates, in either language.** The Rust client and
   dedicated server use `std::net` (UDP for the frame plane, TCP or
   stdio for control); the Go service `netd` uses the Go standard
   library only. `scripts/check-phone-home.sh` keeps scanning the Rust
   graph unchanged; Go gains a CI job that builds and tests with
   `GOPROXY=off GOTOOLCHAIN=local`, proving the module never reaches
   for the network to compile or test.
2. **Rule 1 of ADR-0004 carries over verbatim.** Engine binaries open
   no connection on their own initiative; endpoints are supplied by a
   human as CLI flags or config for this run. `netd` binds
   `127.0.0.1` by default and only leaves loopback when told to.
3. **The wire contract is a documented file format, not a library.**
   Snapshot and delta encodings are specified byte-for-byte in
   [netcode.md](../netcode.md) and pinned by cross-language golden
   fixtures (Go encodes, Rust decodes and re-encodes; both test suites
   read the same committed fixtures). No protobuf, no code generation,
   no dependency.
4. **gRPC stays deferred.** The architecture sketch holds for
   management planes of hosted services; M9 needs none of them. When a
   real hosted fleet arrives, a further ADR will introduce gRPC for
   that plane — never for the frame plane.

## Consequences

- The dependency-free doctrine that already governs `re-audio` and the
  editor kernels now covers the network path too: the engine ships a
  game client that can play with a cable pulled and a local server.
- The interest law is pure Go (`services/netd/internal/interest`) with
  a CPU-gate twin in Rust fixtures; parity is a test, not a promise.
- CI grows a `go test ./services/...` job; the gate hardware runs the
  same gates offline.
