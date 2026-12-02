# Logicraft performance

Alpha 5 results use an Apple M1 Pro, macOS 27.2.1, and Rust 1.99.0.
Each section identifies its baseline and measurement conditions. Waveform
accuracy is checked against analytical responses. [CircuitJS1 waveform fidelity](circuitjs-fidelity.md)

For current benchmark entry points, see [Development](development.md#tests-and-benchmarks).
The figures here are measurements at the stated checkpoints. The
[release comparison record](../benches/release-performance.md) tracks the
application workloads and their revisions.

## Alpha 6 versus Alpha 5

These results compare the published Alpha 5 tag (`e71d122`) with the Alpha 6
source snapshot (`0c32850`) on one Apple M1 Pro using Rust 1.99.0 and
ThinLTO on both builds. The maximum-speed and rebuild figures are medians
of six alternating pairs. The 1 MHz check uses four separate alternating
pairs. The CPU benchmark checks that the terminal prints `6765` after the
same 1,458 clock edges. The nested rebuild uses the same fixture source in
both builds and checks that two of its 128 register instances retain their values.

| Fixture | Kernel | Alpha 5 | Alpha 6 | Change |
| --- | --- | ---: | ---: | ---: |
| Crazy Small CPU boot replay | Full scan | 17,617 ns/edge | 17,921 ns/edge | +1.7% time |
| Crazy Small CPU boot replay | Changed signals | 324.4 ns/edge | 343.6 ns/edge | +5.9% time |
| Crazy Small CPU boot replay | Combinational plan | 337.8 ns/edge | 344.1 ns/edge | +1.9% time |
| Crazy Small CPU worker, maximum speed | Changed signals | 1.355 MHz | 1.335 MHz | −1.5% rate |
| Crazy Small CPU worker, maximum speed | Combinational plan | 1.384 MHz | 1.330 MHz | −3.9% rate |
| Crazy Small CPU worker, 1 MHz requested | Changed signals | 996.4 kHz | 992.3 kHz | −0.4% rate |
| Crazy Small CPU worker, 1 MHz requested | Combinational plan | 994.7 kHz | 995.2 kHz | +0.05% rate |
| Rebuild a nested circuit after an edit | Changed signals | 607.4 µs | 575.3 µs | −5.3% time |

The changed-signals boot replay took about 28 µs longer in total. Neither
changed-signals nor combinational-plan recorded a clock-limited sample at
the 1 MHz target. The installed Digital corpus test verified the CPU result
and the Dadda multiplier across kernels. The installed CircuitJS1 corpus
passed, and an imported full-wave rectifier produced 80 Hz ripple from a
40 Hz input with no solver error.

On each revision, run the CPU replay with `DIGITAL_EXAMPLES` pointing to
the same Digital v0.31 installation. Add `CPU_CLOCK_HZ=1000000` to repeat
the paced check. Use the Alpha 6 application harness on both builds to
select the identical nested edit workload.

```sh
DIGITAL_EXAMPLES=/Applications/Digital/examples cargo bench --locked --bench execution -- --crazy-small-cpu
cargo bench --locked --bench release_application -- --only nested-edit-rebuild
```

## Alpha 5 versus Alpha 4

The release comparison uses published Alpha 4 (`7ab098c`) and the Alpha 5
development snapshot (`658eea2`). Each revision uses its release profile.
Alpha 5 adds ThinLTO. The figures are medians of three alternating pairs
of runs on separate Cargo target directories. Each application and direct
solver run takes nine timing samples per fixture.

| Application fixture | Alpha 4 | Alpha 5 | Time change |
| --- | ---: | ---: | ---: |
| Canvas wire and component candidates | 302 ns | 218 ns | −27.8% |
| Patch 16,384 RAM words | 22.95 µs | 17.05 µs | −25.7% |
| Encode native document | 290.7 µs | 275.7 µs | −5.2% |
| Build canvas scene with 256 wire joins | 151.4 µs | 149.9 µs | −1.0% |
| Import CircuitJS1 ladder | 623.1 µs | 624.2 µs | +0.2% |
| Rebuild a flat circuit after an edit | 313.7 µs | 329.3 µs | +5.0% |
| Rebuild a nested circuit after an edit | 557.9 µs | 593.1 µs | +6.3% |
| Import legacy native fixture | 76.2 µs | 84.0 µs | +10.2% |

| Analog fixture | Alpha 4 | Alpha 5 |
| --- | ---: | ---: |
| Inverting amplifier, solver only | 579 ns/step | 571 ns/step |
| Inverting amplifier, worker at a 200,000 steps/s target | 198,543 steps/s | 198,307 steps/s |
| AC source, worker at a 200,000 steps/s target | 199,648 steps/s | 198,520 steps/s |
| MOSFET/Zener, 24 stages, reduced Newton | 4.15 µs/step | 3.84 µs/step |
| MOSFET/Zener, 384 stages, full Newton | 2.392 ms/step | 2.483 ms/step |

| Digital fixture | Kernel | Alpha 4 | Alpha 5 |
| --- | --- | ---: | ---: |
| 16 inverter chains, all inputs change | Combinational plan | 1.449 µs/update | 1.106 µs/update |
| 16 inverter chains, one input changes | Combinational plan | 568 ns/update | 460 ns/update |
| Shared ROM bus | Changed signals | 109 ns/update | 74 ns/update |
| Clocked display | Changed signals | 87 ns/update | 63 ns/update |
| UART loopback | Changed signals | 37 ns/update | 41 ns/update |
| UART loopback | Full scan | 47 ns/update | 61 ns/update |

Nine of ten Changed signals fixtures took less time. Full scan took longer
on seven fixtures, including the UART loopback, wide logic, and clocked
counter. The [benchmark archive](https://github.com/hugoferreira/logicraft/releases/download/v0.1.0-alpha.5/logicraft-0.1.0-alpha.5-benchmarks.tar.gz)
contains each run’s timing ranges, worker rates, and fixture results.

Using the Digital v0.31 Crazy Small CPU fixture on both Logicraft builds,
Changed signals went from 1,075 to 322 ns per boot edge. The maximum-speed
worker went from 415 kHz to 1.40 MHz. These results use the same harness as
the external Digital comparison below.

The canvas-join fixture places each join away from component pins so both
revisions count the same wire branches. Replay from a Git clone containing
both release tags. [Application harness](../benches/release_application.rs) · [Analog throughput and pacing](analog.md#solver-throughput-and-runtime-pacing)

```sh
python3 benches/compare.py --baseline v0.1.0-alpha.4 --candidate v0.1.0-alpha.5 \
  --isolated-targets --rounds 3 --json
```

### UART loopback recheck

A paired replay on Linux x86_64 with rustc 1.100.1 confirms the
slowdown. It compares Alpha 4 (`7ab098c`) against the published Alpha 5
release (`e71d1224`). The release builds ran in three alternating pairs
with separate Cargo target directories and nine samples per fixture.
Both revisions delivered all 204 loopback bytes to the terminal screen.
[Original investigation](https://github.com/hugoferreira/logicraft/pull/28)

```sh
python3 benches/compare.py --baseline 7ab098c --candidate e71d1224 \
  --suite digital --rounds 3 --isolated-targets
```

| UART loopback | Alpha 4 | Alpha 5 | Time change |
| --- | ---: | ---: | ---: |
| Changed signals | 76.2 ns/update [74.5, 76.9] | 80.1 ns/update [79.1, 81.8] | +5.1% |
| Full scan | 94.0 ns/update [93.4, 94.7] | 115.4 ns/update [110.8, 178.8] | +22.8% |
| Combinational plan | 81.3 ns/update [79.1, 121.7] | 84.1 ns/update [81.8, 84.3] | +3.4% |

The figures are medians of the three round medians. Brackets show the
lowest and highest round medians. Even the two quickest Alpha 5 Full scan
rounds (110.8 and 115.4 ns/update) exceeded every Alpha 4 round. The
Combinational plan ranges overlap.

Full scan also slowed on the clocked counter (445 → 562 ns/update) and
the shared ROM bus (381 → 474 ns/update), both free of UART traffic.
Changed signals improved by 11–36% on the other digital fixtures. Code
inspection points to added work in Full scan's shared delta path. Alpha 5
converts driven outputs to bit-plane `Lanes`, writes the driver table,
and resolves splitter routes. Alpha 4 drove `Signal` values onto the nets
directly. This comparison used each revision's release profile and did
not isolate the cost of individual operations. Setup was timed separately.
The bit planes also support the faster dirty scheduler and feed-forward
executor. [Digital kernel implementation](simulation-kernels.md)

### UART workaround and experiment

Use **Changed signals**, the desktop default, for UART workloads. Under
**Solver → Execution kernel**, select **Changed signals** if the circuit
is running in Full scan. On an Apple M1 Pro with rustc 1.99.0, the
unmodified `developer` build (`b6d14fa`) ran the loopback in 40.1 ns/update
with Changed signals and 57.5 ns/update with Full scan. Both decoded all
204 bytes. [Kernel settings](simulation-kernels.md)

The direct UART input experiment (`8b78045`) reads one-bit inputs from
the lane representation on circuits without splitter routes. These
figures are medians from six paired release runs per comparison on the
same M1 Pro. Every build decoded all 204 bytes in every kernel.

| UART loopback | Alpha 4 | Developer | Experiment |
| --- | ---: | ---: | ---: |
| Full scan | 46.9 ns/update | 57.5 ns/update | 54.2 ns/update |
| Changed signals | 37.2 ns/update | 40.1 ns/update | 35.8 ns/update |
| Combinational plan | 39.4 ns/update | 42.8 ns/update | 37.6 ns/update |

Keep the shortcut experimental. Across four paired runs, the Crazy
Small CPU boot control took 3.4% longer with Changed signals and 2.5%
longer with Combinational plan. Full scan's shared ROM control took about
5% longer in the six-round suite. Further evaluation should start with
warmed CPU controls and compare cycles and retired instructions alongside
wall time to assess whether the slowdown reproduces.
[Experiment](https://github.com/hugoferreira/logicraft/commit/8b78045a28951097aab4ccb5bb152e03c7fc8912)

## Spatial index: BoundsIndex versus rstar

The canvas hit-testing index (`BoundsIndex`, `src/render/scene.rs`) was
compared against an rstar 0.12.2 `RTree` on grid schematics of 48, 768, and
12,288 nodes, measuring construction, full rebuild, single-item update,
query latency, and retained memory. Queries mix viewport windows with
hit-test points (about one exact hit per query on average). The bench
(`benches/spatial_index.rs`) asserts exact membership and ascending hit
order against the baseline on every query — 5,135 queries across the three
fixtures — and the rstar adapter returns the same exact ordered set the
baseline's callers filter for. Figures are medians of three round medians;
the range in brackets is the range of the three round medians.

Conditions: Linux x86_64, rustc 1.100.1, `developer` at `b6d14fa`, release
profile, nine samples per row. The runs shared a VM with parallel builds,
so wall-clock figures on the large fixture are noisy: single-query samples
span an order of magnitude and the large query rows invert between rounds.
Only gaps far larger than that noise are reported as wins.

| Parts measure | Tiny (48) BoundsIndex | Tiny rstar | Small (768) BoundsIndex | Small rstar | Large (12,288) BoundsIndex | Large rstar |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Build | 2 ns | 34.8 µs | 912 µs [554 µs–1.00 ms] | 758 µs [461 µs–1.47 ms] | 15.6 ms [6.55–18.6 ms] | 16.1 ms [9.36–28.3 ms] |
| Rebuild | 2 ns | 19.0 µs | 113 µs [111–529 µs] | 380 µs [336–487 µs] | 18.6 ms [6.72–21.1 ms] | 10.7 ms [8.76–24.8 ms] |
| Single-item update | 2 ns | 2.6 µs | 468 µs [376–910 µs] | 1.5 µs [1.4–8.9 µs] | 12.8 ms [6.13–24.1 ms] | 12.2 µs [11.3–14.0 µs] |
| Query | 76 ns | 810 ns | 458 ns [167–470 ns] | 632 ns [259–828 ns] | 1.5 µs [0.88–2.8 µs] | 8.0 µs [0.89–8.5 µs] |
| Retained memory | 0 B | 2,720 B | 11,264 B | 39,200 B | 180,224 B | 628,000 B |

| Wires measure | Tiny (32) BoundsIndex | Tiny rstar | Small (512) BoundsIndex | Small rstar | Large (8,192) BoundsIndex | Large rstar |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Build | 2 ns | 1.9 µs | 50.5 µs [43.5–56.0 µs] | 93.8 µs [56.7–119.6 µs] | 12.1 ms [3.07–12.5 ms] | 12.3 ms [9.50–19.4 ms] |
| Rebuild | 2 ns | 1.9 µs | 395 µs [111–395 µs] | 77.7 µs [72.3–343.5 µs] | 16.4 ms [4.31–18.8 ms] | 18.4 ms [3.54–25.4 ms] |
| Single-item update | 2 ns | 7.7 µs | 374 µs [40.4–407.8 µs] | 8.8 µs [1.5–10.7 µs] | 17.9 ms [8.94–19.5 ms] | 14.0 µs [13.0–20.0 µs] |
| Query | 61 ns | 1.0 µs | 89 ns [83–376 ns] | 582 ns [211 ns–1.4 µs] | 1.0 µs [0.94–3.8 µs] | 2.3 µs [2.2–8.4 µs] |
| Retained memory | 0 B | 1,920 B | 9,216 B | 31,520 B | 147,456 B | 505,120 B |

Below the 128-item threshold `BoundsIndex` builds nothing and returns every
item as a candidate, so its build and memory are zero and its query is a
linear scan — which is why it wins outright on the tiny fixture. Above the
threshold it returns whole leaves whose branch bounds intersect the query,
so callers filter a superset: 15.6 raw candidates per query against 1.0
exact hits on the large parts fixture, 6.1 against 0.6 on wires. That small
superset is why the baseline's query stays competitive: the tree's pruning
saves little when the average query returns one item, and the tree pays
traversal, allocation, and an index sort per query.

Verdict: keep `BoundsIndex`. Build and rebuild are a wash at large size,
query shows no reliable rstar advantage (the large rows invert between
rounds within the noise), and rstar retains about 3.5× the memory plus a new
dependency. rstar's one decisive win is the single-item update — about
1000× faster at large size — but the app has no incremental-update path:
`Scene::new` rebuilds both indexes wholesale on every circuit change, so
that win has no consumer today. If incremental scene updates ever become a
need, rstar is the verified candidate: same membership and hit order,
measured here. [Spatial index bench](../benches/spatial_index.rs)

## Sparse factorization evaluation (faer)

Measured with `cargo bench --locked --bench faer --features faer
-p logicraft-analog` on this VM (x86_64, shared CPU, Rust 1.100.1). Each
figure is the median of nine samples per fixture, from two runs. The
waveform check compares the faer solver against full Newton over the whole
run. These figures compare factorizations on one machine and are not
comparable with the M1 Pro figures above.

| MOSFET/Zener fixture | Reduced setup, run 1 | Faer setup, run 1 | Reduced setup, run 2 | Faer setup, run 2 |
| --- | ---: | ---: | ---: | ---: |
| 24 stages | 127.4 µs | 152.0 µs | 97.5 µs | 145.5 µs |
| 96 stages | 385.4 µs | 380.4 µs | 433.3 µs | 462.8 µs |
| 384 stages | 8330.1 µs | 5380.0 µs | 3029.3 µs | 1221.7 µs |

| MOSFET/Zener fixture | Reduced per step, run 1 | Faer per step, run 1 | Reduced per step, run 2 | Faer per step, run 2 |
| --- | ---: | ---: | ---: | ---: |
| 24 stages | 12.3 µs | 13.3 µs | 8.8 µs | 15.5 µs |
| 96 stages | 22.2 µs | 22.0 µs | 46.1 µs | 155.7 µs |
| 384 stages | 233.3 µs | 186.5 µs | 82.3 µs | 81.3 µs |

| MOSFET/Zener fixture | Reduced factor | Faer factor |
| --- | ---: | ---: |
| 24 stages | 67 entries, 1840 bytes | 93 entries, 1888 bytes |
| 96 stages | 283 entries, 7600 bytes | 381 entries, 7648 bytes |
| 384 stages | 1147 entries, 30640 bytes | 1533 entries, 30688 bytes |

Waveform agreement is exact for practical purposes: max ΔV ≈ 1.5e-15 V and
max ΔI ≈ 1.8e-16 A on all three fixtures, far below the 1e-8 comparison
tolerance. A faer solve that fails residual certification falls back to the
portable kernel, and a singular linear block falls back to full Newton.

The per-step comparison is inconclusive on this VM: the two runs disagree
on every fixture (faer is slower at 24 stages in both runs, but the 96- and
384-stage medians swing too widely between runs to call). The reliable
signals are the factor fill (faer stores ~35% more entries at every size,
for the same memory) and setup (faer faster only at 384 stages, in both
runs). Not adopted: faer offers no reliable per-step win on these fixtures
and worse fill. The faer path stays behind the `faer` feature for further
evaluation.

## Digital kernel changes since the bit-plane merge

This comparison uses the same installed Digital fixtures (build `5e3e6e4`)
at the bit-plane merge `53eef07` and the optimized revision `190d5ac`.
Both are ThinLTO release builds with Rust 1.99.0 on an Apple M1 Pro running
macOS 27.2.1, built in separate Cargo target directories. Results are
medians from eight alternating revision pairs after a warmup pair.
Hardware cycles and retired instructions come from the macOS process
counters (`RUSAGE_INFO_V4`).

The performance archive includes the macOS probes and raw samples. To
repeat this comparison, extract the archive, fetch the public `developer`
branch into a Logicraft clone, install Digital build `5e3e6e4` under
`/Applications/Digital`, and run `python3 /path/to/digital-pmu/reproduce.py`
from the repository root. [Alpha 5 benchmark data and probes](https://github.com/hugoferreira/logicraft/releases/download/v0.1.0-alpha.5/logicraft-0.1.0-alpha.5-benchmarks.tar.gz)

| Direct simulation | Time per edge or update, merge → optimized | Hardware cycles, merge → optimized | Retired instructions, merge → optimized |
| --- | ---: | ---: | ---: |
| Crazy Small CPU boot, Changed signals | 414 → 326 ns | 1,316 → 1,039 | 7,527 → 6,023 |
| Crazy Small CPU boot, Combinational plan | 420 → 331 ns | 1,337 → 1,054 | 7,673 → 6,168 |
| Crazy Small CPU boot, Full scan | 18.28 → 17.14 µs | 58,108 → 54,486 | 315,521 → 292,954 |
| Crazy Small CPU after boot, Changed signals | 428 → 336 ns | 1,363 → 1,070 | 8,462 → 6,743 |
| Dadda multiplier, both operands changing, Combinational plan | 4.817 → 0.631 µs | 15,358 → 2,025 | 68,021 → 14,055 |
| Dadda multiplier, one lane changing, Combinational plan | 1.805 → 0.473 µs | 5,743 → 1,523 | 36,895 → 8,584 |
| 4,352 splitter routes, four lanes changing, Combinational plan | 279 → 121 ns | 908 → 396 | 4,693 → 2,146 |
| 256 splitter routes with output pulls, one lane changing, Changed signals | 914 → 85 ns | 2,938 → 273 | 13,787 → 1,271 |
| Read 32 asynchronous RAM banks, Changed signals | 615 → 582 ns | 1,956 → 1,844 | 13,747 → 13,098 |

Each Crazy Small CPU boot replay starts from a fresh simulator and settles
1,458 clock edges. Timing excludes setup and the check for `6765` on the
terminal. The post-boot probe checks the same output before timing another
600,000 edges. The Dadda timings include checking each product. Both
revisions passed all 65,536 unsigned 8-bit operand pairs and agreed with
Full scan on observable nets in 2,048 cases covering known, unknown,
floating and conflicting inputs. At the optimized revision, the workspace
suite passed 689 tests, including comparison of all three kernels at every
boot edge of Crazy Small CPU.
The separate 6502 integration test exercises a CPU implemented as a component.
[Replay and component tests](simulation-kernels.md#verification)

Eligible small Boolean regions use precomputed truth tables and publish
intermediate values. The feed-forward executor skips unreachable work, reads
dedicated splitter slices in compiled gates, and can sweep only the value
plane for known inputs. Stateful circuits such as Crazy Small CPU benefit
primarily from cheaper dirty scheduling and net publication. Sampling
revision `415a7b5` found the dirty scheduler on 4,616 of 7,735 recorded
stacks. The final scheduler layout change moved RAM-specific references into
a separate table. Shrinking the common component record from 40 to 32 bytes
saved about 2.7 KiB of scheduler storage on Crazy Small CPU. The generated
ARM64 scheduler indexes those records with a shifted add in place of a multiply-add.
[Dirty scheduling](simulation-kernels.md#dirty-scheduling) · [Combinational plan](simulation-kernels.md#combinational-plan)

### Crazy Small CPU background worker

The Changed signals worker ran continuously with snapshot sampling and no
window. Each measurement covered at least 1.25 seconds after a 175 ms
warmup. Clock rates count full cycles. The hardware cycles and instructions
per edge include worker pacing, trace capture when enabled, and snapshot
publication and sampling.

| Clock mode | Achieved kHz, merge → optimized | Hardware cycles per edge, merge → optimized | Retired instructions per edge, merge → optimized |
| --- | ---: | ---: | ---: |
| Maximum speed, trace off | 1,140.5 → 1,452.7 | 1,396 → 1,097 | 8,604 → 6,900 |
| 1 MHz requested, trace off | 1,000.6 → 1,001.8 | 1,411 → 1,094 | 8,704 → 6,910 |
| 1 MHz requested, trace on | 895.4 → 1,001.3 | 1,789 → 1,310 | 10,711 → 8,099 |
| 10 kHz requested, trace on | 10.04 → 10.00 | 5,720 → 4,709 | 11,195 → 8,592 |

At a 1 MHz target with tracing on, the worker flagged a clock backlog in
334 of 816 sampled frames at the merge and in zero of 816 at the optimized
revision. The other modes had no flagged samples in either revision. In the
runtime regression test, the traced clock retained every scheduled timestamp
and level across a worker yield. [Runtime and tests](../crates/logicraft-runtime/src/runtime/mod.rs)

## Head-to-head development measurements

### Digital vs. Logicraft

| Crazy Small CPU | Median time per settled edge |
| --- | ---: |
| Digital v0.31 | 1.154 µs |
| Logicraft Alpha 5 Changed signals | 0.322 µs |
| Logicraft Alpha 5 Combinational plan | 0.330 µs |
| Logicraft Alpha 5 Full scan | 17.017 µs |

Both engines replayed the Crazy Small CPU example distributed with Digital
v0.31 and checked that the terminal printed `6765` after 729 clock cycles.
Digital ran on OpenJDK 27.0.1.1. Each result is the median of three run
medians, with nine timed replays per run. Logicraft ran revision
`658eea2`. The Changed signals replay was 3.6× as fast on this circuit.
The separate Changed signals worker median was 1.40 MHz with snapshot
sampling.
[Digital v0.31](https://github.com/hneemann/Digital/releases/tag/v0.31) · [Benchmark harness](../benches/execution.rs)

The gate fixtures use 4,096 updates per timed replay and verify all outputs.
Digital reads prebound output values. Logicraft reads each output by
schematic coordinate, so the timings include its lookup cost. Digital’s
medians use nine samples in one run. Logicraft uses the medians from three
runs of nine samples each.

| Inverter workload | Digital v0.31 | Logicraft Combinational plan |
| --- | ---: | ---: |
| 16 chains of 31, all inputs toggle | 8.663 µs | 1.106 µs |
| 16 chains of 31, one input toggles | 0.709 µs | 0.460 µs |
| 176 independent inverters, all inputs toggle | 2.592 µs | 7.894 µs |

Logicraft was faster on the chains. Digital was faster when all 176
independent inverters changed.
[Digital runner](../benches/DigitalGateBench.java) · [Kernel selection](user-guide.md#configure-simulation)

Run the commands below from the Alpha 5 source.

```sh
digital_root=/path/to/Digital-v0.31
DIGITAL_EXAMPLES="$digital_root/examples" cargo bench --locked --bench execution -- --crazy-small-cpu
cargo bench --locked --bench execution

bench_classes=$(mktemp -d)
digital_jar="$digital_root/Digital.jar"
javac -cp "$digital_jar" -d "$bench_classes" benches/DigitalCpuBench.java benches/DigitalGateBench.java
java -Djava.awt.headless=true -cp "$digital_jar:$bench_classes" DigitalCpuBench "$digital_root/examples/74xx/CrazySmallCPU.dig"
java -Djava.awt.headless=true -cp "$digital_jar:$bench_classes" DigitalGateBench
```

### CircuitJS1 vs. Logicraft

The [waveform accuracy comparison](circuitjs-fidelity.md) shows where the same 5 µs timestep produces numerical ringing in CircuitJS1 and remains accurate with Logicraft Hybrid.

Each fixture uses an original CircuitJS1 example and its shipped Logicraft port. Both engines advance the fixture’s own fixed timestep for 131,072 accepted steps per sample. CircuitJS1 runs through its upstream headless harness with adaptive stepping disabled, using 2,048-step batches and computing wire currents once per batch. Logicraft advances its solver without recording scope traces or computing wire-current overlays. The median of nine timed samples excludes setup, loading, and terminal output. The comparison uses the pinned TypeScript engine under Node 26.13.1. [Upstream headless harness](https://github.com/pfalstad/circuitjs1/blob/602b43ac2c3b17ca7afcd6a2649ead84bec6054f/cxx/tools/simtrace.ts) · [CircuitJS1 waveform verification](analog.md#component-library-and-example-verification)

| Matched circuit | CircuitJS1 | Logicraft Trapezoidal | Logicraft Hybrid | CircuitJS1 time / Hybrid time |
| --- | ---: | ---: | ---: | ---: |
| Inverting amplifier | 1,586 ns/step | 581 ns/step | 579 ns/step | 2.7× |
| Half-wave rectifier | 926 ns/step | 494 ns/step | 317 ns/step | 2.9× |
| Bridge rectifier with filter | 3,409 ns/step | 945 ns/step | 948 ns/step | 3.6× |
| RLC band-pass filter | 1,180 ns/step | 160 ns/step | 112 ns/step | 10.6× |

Use a writable CircuitJS1 checkout at `602b43ac2c3b17ca7afcd6a2649ead84bec6054f`.

```sh
circuitjs_checkout=/path/to/circuitjs1
(cd "$circuitjs_checkout" && npm install --no-save --ignore-scripts tsx@4.22.3 @xmldom/xmldom lz-string)
python3 benches/circuitjs-throughput.py "$circuitjs_checkout"
cargo bench --locked --bench execution -- --circuitjs-throughput
```

## Changes since public Alpha 2

The baseline for these historical comparisons is `v0.1.0-alpha.2` (`482bca089a7e`). These are selected
medians from separate probes and the full release suite. The revisions and
ranges are recorded with each checkpoint. [Release measurements and commands](../benches/release-performance.md#reproduce-the-release-comparisons)

| Workload | Measured change from Alpha 2 | Evidence |
| --- | --- | --- |
| Digital scope snapshot, four channels | 43.04 µs → 3.76 µs | [Live trace history](../benches/release-performance.md#live-digital-trace-history) |
| Dense VCD export, 2,048 rows and 64 channels | 6.708 ms → 2.532 ms | [Buffered exports](../benches/release-performance.md#buffered-analysis-exports) |
| Truth-table panel frame, 1,024 rows and 17 columns | 8.567 ms → 0.170 ms | [Truth-table rendering](../benches/release-performance.md#truth-table-rendering) |
| Canvas scene construction | 66.5% less time | [Full release suite](../benches/release-performance.md#live-digital-trace-history) |

The same full release run found a 9.2% higher median for the untraced 6502
fixture under Combinational plan. Eight focused reruns put it at 223.90 ns
per update, versus 214.05 ns on Alpha 2 and 224.20 ns on the immediately prior
checkpoint. Analog worker runs stayed above 198,000 steps/s against a
200,000 steps/s target. [Full release suite and focused reruns](../benches/release-performance.md#live-digital-trace-history)

## Hybrid solver benchmarks

Both modes ran the same 384-feed-resistor fixtures at the same timestep.
The timings are medians of nine optimized runs of revision `658eea2`.
Error is the maximum voltage difference from each fixture's analytical
or independently solved reference. [Reference equations and fixtures](#analog)

| Circuit | Trapezoidal | Hybrid | Speedup | Peak voltage error, Trapezoidal → Hybrid |
| --- | ---: | ---: | ---: | ---: |
| Spark-gap switching | 766.36 µs/step | 4.30 µs/step | 178.2× | 3.261 V → 0.879 pV |
| Varactor under AC drive | 1,968.02 µs/step | 11.13 µs/step | 176.8× | 1.349 nV → 0.801 pV |
| First-order RC response | 10.45 µs/step | 2.48 µs/step | 4.21× | 1.395 V → 2.363 pV |

```sh
cargo bench --locked --bench execution -- --analog-protection
cargo bench --locked --bench execution -- --analog-varactor
cargo bench --locked --bench execution -- --analog-one-pole
```

## Alpha 1 reference measurements

The following baseline used the first public alpha source on
an Apple M1 Pro, macOS 27.2.1, and Rust 1.99.0. Each Logicraft timing is the
median of nine optimized runs. The headless benchmarks time steady simulation
separately from setup and omit UI drawing and wall-clock pacing.

### Analog

On supported topologies, **Hybrid** integrates the modeled response analytically, reduces nonlinear junctions to small load-line problems, and reuses factorizations across steps. The solver checks candidate solutions and falls back to numerical integration when the circuit or result requires it. [Solver design and supported cases](analog.md#hybrid-nonlinear-solving)

Each fixture below has 384 feed resistors. Both modes use the same circuit and time step.

| Fixture | Trapezoidal | Hybrid | Speedup | Peak voltage error, Trapezoidal → Hybrid |
| --- | ---: | ---: | ---: | ---: |
| Spark-gap switching circuit | 766.85 µs/step | 4.20 µs/step | 183× | 3.261 V → 0.879 pV |
| Varactor under AC drive | 1,970.66 µs/step | 11.00 µs/step | 179× | 1.349 nV → 0.801 pV |
| First-order RC response | 10.54 µs/step | 2.43 µs/step | 4.3× | 1.395 V → 2.363 pV |

The references are a closed-form RC response with the same sampled switching rules for the spark gap, independent scalar bisection with the same time discretization for the varactor, and a closed-form step response for the RC case. The RC fixture deliberately uses a 5 µs time step with a 1 µs time constant. The voltage errors quantify agreement with those reference equations. Real component tolerances and model-fit errors are separate. [Spark-gap fixture](analog.md#fuses-and-spark-gaps) · [Varactor fixture](analog.md#varactor-port-reduction) · [Exact linear integration](analog.md#exact-linear-integration)

| Fixture | Trapezoidal setup | Hybrid setup | Trapezoidal step range | Hybrid step range |
| --- | ---: | ---: | ---: | ---: |
| Spark gap | 155 µs | 152 µs | 765.82–768.51 µs | 4.18–4.22 µs |
| Varactor | 148 µs | 885 µs | 1,965.68–1,995.82 µs | 10.98–11.68 µs |
| RC | 965 µs | 1,070 µs | 10.47–10.65 µs | 2.38–2.63 µs |

The six-component inverting amplifier example ran at 1.72 million steps per second in the raw solver benchmark, or 1.58 million with recording and a scope snapshot every 128 steps. The normal worker, paced to a 200,000 steps/s target at a 5 µs step, measured 199,050 steps/s. [Runtime and pacing](analog.md#solver-throughput-and-runtime-pacing)

Run from the repository root.

```sh
cargo bench --locked --bench execution -- --analog-protection
cargo bench --locked --bench execution -- --analog-varactor
cargo bench --locked --bench execution -- --analog-one-pole
cargo bench --locked --bench execution -- --analog-speed
```

### Digital

Dirty scheduling propagates changes through affected components and nets. The optional combinational plan evaluates eligible logic regions in dependency order. In the Alpha 1 measurement on the imported **Crazy Small CPU** example, the Dirty kernel replayed a settled clock edge in 1.32 µs versus 23.41 µs with Full Scan, an approximately 18× speedup. The Dirty worker reached 338 kHz in the separate unpaced run with snapshot sampling. [Digital kernels and benchmark](simulation-kernels.md#crazy-small-cpu)

The comparison at that checkpoint measured 1.18 µs per settled edge in Digital. It used the installed Digital build `5e3e6e4` on OpenJDK 27.0.1.1. For each replay a fresh model was initialized, the clock output was set high and low for 729 cycles with one `Model.doStep()` call per edge, and an in-memory terminal checked that the result contained `6765`. The median uses nine runs after 30 JVM warm-up replays. The nine-run ranges were 1.16–1.99 µs for Digital and 1.31–1.42 µs for Logicraft Dirty. [Digital upstream](https://github.com/hneemann/Digital)

```sh
DIGITAL_EXAMPLES=/Applications/Digital/examples cargo bench --locked --bench execution -- --crazy-small-cpu
```

## Earlier head-to-head checkpoints

At development baseline `fc58d35` and the later direct-net optimization,
these were the medians against Digital build `5e3e6e4` on OpenJDK 27.0.1.1.
The CPU values are the median of three run medians. A subsequent comparison
against Digital v0.31 measured 1.231 µs per edge for Digital and 1.103 µs for
Logicraft Dirty.

| Circuit and measured work | Digital | Logicraft baseline | Logicraft with direct net resolution |
| --- | ---: | ---: | ---: |
| Crazy Small CPU, settled edge | 1.166 µs | 1.412 µs (Dirty) | 1.061 µs (Dirty) |
| 16 chains of 31 inverters, all inputs toggle | 9.001 µs | — | 2.903 µs (Planned) |
| 16 chains of 31 inverters, one input toggles | 0.697 µs | — | 0.648 µs (Planned) |
| 176 independent inverters, all inputs toggle | 2.970 µs | — | 10.384 µs (Planned) |

The earlier CircuitJS1 throughput run used the same pinned engine and
measurement protocol as the refreshed comparison.

| Matched circuit | CircuitJS1 | Logicraft Trapezoidal | Logicraft Hybrid | CircuitJS1 time / Hybrid time |
| --- | ---: | ---: | ---: | ---: |
| Inverting amplifier | 1,613 ns/step | 584 ns/step | 584 ns/step | 2.8× |
| Half-wave rectifier | 967 ns/step | 514 ns/step | 328 ns/step | 2.9× |
| Bridge rectifier with filter | 3,425 ns/step | 994 ns/step | 999 ns/step | 3.4× |
| RLC band-pass filter | 1,264 ns/step | 158 ns/step | 115 ns/step | 11.0× |
