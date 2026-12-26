# CI — which gate runs where

The engine carries two proving grounds. GitHub Actions is the fast,
disposable one: it proves that code compiles, tests pass, and the
registry is honest across every feature profile, on clean x86. The
local build machine is the slow, stateful one: it proves the things no
runner can — byte-exact images, the idle frame, ARM parity, GPU doors
on a real driver.

The Werkbank box (roadmap) moved the profile combos and the audit
series from the local Pi end-chain into parallel GitHub jobs: same
gates, same counts, x86-proven. The chain shrank to the hardware
proofs.

## GitHub jobs (`.github/workflows/ci.yml`)

| Job | Gate |
|---|---|
| `test` | workspace build + tests, warnungsfreies rustdoc, default registry audit, headless backend build, phone-home check (ADR-0004) |
| `profile-tests` | `cargo test -p re-editor --lib` in five feature profiles (default, `sound`, `dynamic`, `wasm`, `dynamic,wasm`), plus a release build for the four profiles the chain releases |
| `registry-audits` | the audit series: the same eight profiles, compared against the standing picture; the `+gast` variants also prove the wasm sandbox never speaks (ADR-0007) |
| `windows` | the second OS: workspace build + tests on MSVC, and the audit hitting the same standing picture — the winit path is a standing gate, not folk knowledge |
| `perf-budgets` | the lauf budgets: four CPU arenas (pcg field, relief, nav A*, sequencer) measured against `scripts/ci/lauf-sollbild.txt` — a slow-down fails a gate instead of shipping ([docs/perf.md](perf.md)) |
| `go` | gofmt + `go vet`/`go test` with `GOPROXY=off` — every Go module stays stdlib-only (ADR-0006) |
| `e2e-netcode` | real `netd` against real Rust clients |

## The second OS

The Windows job runs what the code says it can run: the winit window
path is cross-platform, the evdev gamepad module is Linux-gated, the
symlink refusal test is `cfg(unix)`, and the netcode end-to-end
suites skip without `NETD_BIN`. Door registration is nowhere
OS-conditional — so the audit must hit the same standing picture on
MSVC as on Linux; if it ever differs, that is a real bug the gate
just found. The audit step pins `shell: bash` because PowerShell's
`>` would write UTF-16 and the comparer reads UTF-8.

Like the profile matrix, this job is written from the code's word,
not from a local run (there is no local Windows box): it proves
itself on the next push, and an honest first red narrows its scope
rather than teaching the picture to lie.

## The standing picture

`scripts/ci/profil-sollbild.txt` names, per audit profile, the expected
tool count, panel count and problem count. `scripts/ci/profil-vergleich.py`
reads an audit report (`--registry-audit`, door `editor.registry.audit`)
and refuses on any deviation.

A new capability door **should** turn this gate red until the number is
raised. That is the point: the count is the evidence that the door
arrived on x86 too, and forgetting to raise it means nobody looked.
Keep the deltas honest — the chain's doctrine is that the feature
profiles differ by fixed amounts (`dynamic` adds its own doors, `sound`
adds none, a wasm guest adds none because guests never speak).

`scripts/ci/gast.wat` is the sandbox guest the audit feeds to
`--wasm-plugin`; it is in the repo so CI and the local chain run the
same guest, not one machine's scratch file.

Test counts deliberately are **not** in the standing picture. Every
profile's lib tests must simply be green — that is already the gate.
Pinning exact counts would add a number to chase after every new test
without proving anything the run does not prove. The standing deltas
are still visible in the run logs: `dynamic` carries four extra lib
tests, `wasm` two, both together six.

## What stays local

- **Idle-md5 and the headless image pins** — deterministic to the
  byte, but tied to one rasteriser build (here: the self-built llvmpipe
  prefix). A runner would re-render differently and shout without
  cause. Since 2026-12-26 they also carry a runtime budget: the local
  gate `scripts/ci/bild-tore.sh` times the four shots against the same
  calibration loop as the CPU gate (`scripts/ci/bild-sollbild.txt`),
  stamp first, seconds second.
- **GPU doors on the real driver** — the Vulkan evidence the security
  phase collected needs hardware, not a software rasteriser.
- **ARM parity twin-runs** — the whole reason the Pi still exists.
- **Long chains and release timing measurements** — chain minutes are
  a doctrine cost; spend them where the proof lives.

The local chain scripts live in the workshop (`kette_*.sh`) and are
deliberately not CI: they wait for a quiet machine, pin their own
scratch directories, and stop rather than guess.
