# Lauf budgets: a slow-down that fails a gate

Performance gates are easy to write and hard to keep honest: a budget
in wall-clock milliseconds fails on a busy runner, gets silenced, and
dies. The engine's gate therefore does three things differently.

## What is measured

`perflauf` (a `re-editor` bin) runs four CPU simulation arenas — the
same deterministic cores the demo scenes lean on, with no GPU and no
disk:

| Arena | What it walks |
|---|---|
| `pcg-feld` | the PCG noise field: 160 000 samples over three octaves |
| `relief` | relief height: 160 000 evaluations of the world relief |
| `nav-ast` | navigation A*: 60 paths across a walled 256×256 grid |
| `seq-spur` | the cutscene interpreter: 4000 samples of a camera track |

Each arena also reports a checksum of its result — the work is fixed,
so the checksum is too, and it tells you the arena measured what it
claims to measure.

## How it stays honest across machines

- **Ratio, not milliseconds.** Next to every arena runs a fixed
  calibration loop (a 20-million-step f64 chain). The budget compares
  *arena time / calibration time*. The ratio smooths out raw clock
  speed but is not architecture-proof — the loop is ALU-bound while
  the arenas are memory-bound, so different CPU families shift the
  ratios a few-fold even at identical milliseconds. Limits therefore
  belong to the machine the gate runs on. Measured ratios repeat
  within a few tenths of a percent run to run on one machine.
- **Best of five.** Each arena runs five times and the best counts;
  a neighbour process stealing one round cannot fail the gate.
- **Three-fold bounds.** The standing limits
  (`scripts/ci/lauf-sollbild.txt`) sit at 3× the measured ratio on
  purpose. This is a ripcord: a doubling of real work tears it. A 5 %
  wobble is not what this gate claims to see — gates that promise
  more than noise allows get turned off.

`perflauf` alone reports (`BERICHT` lines); with
`--sollbild scripts/ci/lauf-sollbild.txt` it gates (`SOLLBILD` /
`ABWEICHUNG`, exit 1 on a tear). The CI job `perf-budgets` runs the
gated form.

## What deliberately stays out

Image-path budgets (frame times of the rendered demo scenes) are
driver-bound and belong to the local chain with the idle-md5 and pin
proofs — the software rasterizer's timings are not a number a shared
runner should stake a gate on. Since 2026-12-26 the image half is not
unwatched, though: the local gate `scripts/ci/bild-tore.sh` times the
four gold shots (best of three) against the very same calibration
loop, with standing budgets in `scripts/ci/bild-sollbild.txt` at 3×
the measured ratio — and it checks each shot's stamp first, because a
moved picture at unchanged code is a finding, not a number to chase.
This CI gate covers the CPU half, where "slow" means "algorithm got
slower", not "the driver had a day".
