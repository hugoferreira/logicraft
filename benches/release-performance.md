# Release performance checkpoints

# Alpha 5

The Alpha 5 report compares both the shipped Alpha 4 profile and the
ThinLTO bit-plane checkpoint. [Current release comparison](../docs/performance.md#alpha-5-versus-alpha-4)

## Earlier releases

The comparisons below use `482bca089a7e` (`v0.1.0-alpha.2`).
The earlier checkpoints retain their original baseline,
`0ec0866745ef`. Measurements were collected on Apple silicon with macOS
27.2.1 and Rust 1.99.0. The tables report the median of the run medians.
Negative elapsed-time changes indicate faster execution.

## Live digital trace history

Revision `512095a3b9a2` keeps the live samples in a flat ring and resolves
channel targets when the runtime builds or edits the circuit. A published
snapshot copies at most two signal spans. The probe filled the ring to
2,048 rows, checked wrapped rows and timestamps, and measured recording
separately from snapshot construction. Each build ran four times in varied
order. A three-second macOS stack sample of repeated four-channel snapshots
on `e11798e` showed most samples in `Engine::frame`, including the memory
copies from the live rows into the published buffer.

| Digital trace workload | Alpha 2 | `e11798e` | Flat ring and resolved channels |
| --- | ---: | ---: | ---: |
| Record one row, 4 channels | 17.22 ns | 17.49 ns | 11.61 ns |
| Construct snapshot, 4 channels | 43.04 µs | 7.75 µs | 3.76 µs |
| Record one row, 64 channels | 156.80 ns | 158.18 ns | 121.53 ns |
| Construct snapshot, 64 channels | 141.80 µs | 64.21 µs | 59.19 µs |

Changing the history storage alone increased recording time in the
64-channel fixture. Resolving channel targets once lowered that median by
23.2% from `e11798e`. The 64-channel snapshot medians differed by 7.8%,
with overlapping ranges in all four rounds against `e11798e`.

The full release comparison ran two alternating rounds of the 30 digital,
10 application, 23 analog speed, and six Newton fixtures. Canvas scene
construction took 66.5% less time than Alpha 2, nested edit rebuilds took
16.6% less, and the 16,384-word RAM patch took 87.7% less. Deep dense
Combinational Plan was 33.9% faster. Its untraced 6502 fixture had the
largest slower digital median at +9.2%, with overlapping ranges in one
round. In eight focused reruns, planned untraced 6502 took 214.05 ns on
Alpha 2, 224.20 ns on `e11798e`, and 223.90 ns on the new build. All four
focused 6502 medians stayed within 1.5% of `e11798e`, with overlapping
ranges in every round. The largest analog speed and Newton increases were +3.2% for the
traced DC source and +2.2% for the reduced 24-device MOS/Zener ladder, both
with overlapping ranges in both rounds. Both paced analog workers stayed
above 198,000 steps/s in every round on the new build.

## Buffered analysis exports

Revision `8cb2de6cc258` writes CSV and VCD after the destination is chosen,
through a buffered temporary file that is published after encoding succeeds.
VCD uses a reusable text chunk and formats binary values directly. The
2,048-row, 64-channel probe ran each revision four times in varied order.
It included buffered writes to a counting destination and checked complete
VCD files for byte equality across the three revisions.

| VCD capture | Alpha 2 | `b3ed47a` | Buffered export |
| --- | ---: | ---: | ---: |
| Sparse changes | 357.52 µs | 298.95 µs | 274.66 µs |
| Dense changes | 6.708 ms | 5.561 ms | 2.532 ms |

The 1,828,027-byte dense capture was emitted in writes of at most 8,920
bytes. A direct streaming trial increased dense encoding time from
`b3ed47a` by approximately 11%. The selected writer uses chunked formatting,
and a comparison of 197,376 binary values and widths matched the previous
formatter exactly.

In a separate formatting probe with 8,192 rows and four analog channels,
writing numeric CSV fields directly reduced the median from 4.781 ms to
2.650 ms. The probe used the same original formatter for Alpha 2 and
`b3ed47a` and verified matching bytes, including missing values and quoted
labels.

## Truth-table rendering

Revision `a1051a2299fb` lays out visible truth-table rows and columns and
caches the column sizes on the first render. CSV export uses the complete
table. A headless egui probe generated all 1,024 rows of a 17-column table and
rendered the panel in a 740 × 420 point viewport. Each build ran four times in
varied order. Frame timings begin after the first render and include the
panel controls.

| Truth-table workload | Alpha 2 | `de6b1cd` | Visible cells |
| --- | ---: | ---: | ---: |
| Table generation | 180.24 µs | 172.68 µs | 173.08 µs |
| Steady panel frame | 8.567 ms | 8.515 ms | 0.170 ms |

The frame median fell 98.0% from both references. The first variant computed
column sizes during generation and increased that median by 13.1% from
`de6b1cd`. With sizes computed on first render, the generation median was
within 0.3% of `de6b1cd`, with overlapping ranges in all four rounds.

## Shared buses and native saves

A macOS sample of the shared ROM workload showed most time in the dirty
scheduler and a small share in ROM image lookup. Revision `4eeab9e804ad`
keeps biased and shared net resolution outside the single-driver loop. It seeds
the fold from the first driver and preserves the remaining driver order.
Two inline alternatives improved the planned ROM bus but slowed Changed
Signals on deep dense logic by more than 4% from `f814e1f`.

| Focused digital fixture | Alpha 2 | `f814e1f` | Outlined resolver |
| --- | ---: | ---: | ---: |
| Changed Signals, shared ROM bus | 101.80 ns | 107.50 ns | 100.50 ns |
| Combinational Plan, shared ROM bus | 107.65 ns | 122.55 ns | 113.15 ns |
| Changed Signals, deep dense | 10.968 µs | 11.241 µs | 10.571 µs |
| Combinational Plan, wide logic | 2.516 µs | 2.516 µs | 2.372 µs |

The focused digital probe used eight runs of each build in interleaved order.
For the planned ROM bus, the sample ranges overlapped Alpha 2 in all eight
rounds.

In the 30-fixture digital sweep, the ROM bus fell from 104.40 ns to 99.45 ns
under Changed Signals and from 106.30 ns to 101.75 ns under Combinational Plan.
Alpha 2 measured 101.20 ns and 101.90 ns respectively. Full Scan's clocked
display was the largest slower median at 166.15 ns, compared with 149.75 ns
on `f814e1f` and 156.45 ns on Alpha 2. Its sample ranges overlapped Alpha 2
in both rounds and `f814e1f` in one. In eight isolated runs the Full Scan
display medians were 157.00 ns on Alpha 2, 159.10 ns on `f814e1f`, and
158.20 ns with the outlined resolver. All eight sample ranges overlapped
both references. The ten application fixture medians stayed within 1.3% of
`f814e1f` in two interleaved rounds.

Native save in `749b98d` checks the destination directory when the circuit
references an SD image or a module. It resolves the destination file itself
for the subcircuit cycle check. A separate eight-round probe timed atomic
replacement including synchronization. Each saved file matched its in-memory
encoding byte for byte on these self-contained fixtures.

| Native save fixture | Alpha 2 | `f814e1f` | Selective path resolution |
| --- | ---: | ---: | ---: |
| Empty document | 4.578 ms | 4.636 ms | 4.585 ms |
| 768-component schematic | 4.876 ms | 4.725 ms | 4.687 ms |

Both save fixtures' sample ranges overlapped `f814e1f` in all eight rounds.

## Runtime scope lookup follow-up

RAM patches and CPU trace commands use the simulator's stored scope offsets
in `339a1d3438ad`. The indexed lookup rejects a node that belongs to a
different instance. A separate four-round probe patched one word in a RAM
bank after 8,192 annotations and checked the live value after each patch.
The median was 9.22 µs on Alpha 2, 6.97 µs on `593b169`, and 29.80 ns with
indexed lookup. The probe times the command and value check after circuit
setup.

## Seventh profile-guided checkpoint

A macOS stack sample at 1 ms intervals on `571ad2e` showed canvas rebuild
time concentrated in wire endpoint hashing and table growth. The profile
also showed per-part pin allocation. Revision `593b169d9e90` groups sorted
wire endpoints and stores positioned pins in one canvas buffer. A new
junction-heavy fixture checks that all 256 shared endpoints have degree two.
The three revisions ran the same application harness four times each.

| Application fixture | Alpha 2 | Before | Optimized | Change from Alpha 2 |
| --- | ---: | ---: | ---: | ---: |
| Canvas scene construction | 305.80 µs | 174.60 µs | 101.26 µs | −66.9% |
| Canvas scene with junctions | 302.19 µs | 165.77 µs | 109.31 µs | −63.8% |
| Canvas candidate query | 295.40 ns | 301.65 ns | 295.25 ns | −0.1% |
| Nested edit rebuild | 681.72 µs | 569.96 µs | 570.08 µs | −16.4% |
| CircuitJS ladder import | 784.21 µs | 291.50 µs | 291.14 µs | −62.9% |
| Patch 16,384 RAM words | 182.46 µs | 22.67 µs | 25.50 µs | −86.0% |

The two scene construction medians fell 42.0% and 34.1% from `571ad2e`,
with no sample range overlap. The RAM patch median rose 12.5% from the same
revision, also with no overlap in the four application rounds. An isolated
eight-round run of the same RAM patch measured 183.24 µs on Alpha 2, 22.73 µs
on `571ad2e`, and 22.83 µs on `593b169`. The two newer revisions' sample
ranges overlapped in all eight rounds.

The 30-fixture digital suite ran in two alternating pairs. Combinational
Plan's deep dense workload fell from 2.225 µs to 1.428 µs per update (−35.8%).
The largest increase was its traced 6502 workload, from 200.50 ns to
213.20 ns per update (+6.3%), with overlapping sample ranges in both pairs.
The shared ROM bus was 2.8% slower under Changed Signals and 1.6% slower
under Combinational Plan, with overlapping ranges in both pairs for both
kernels. A focused eight-round ROM probe measured 103.80 ns under Changed
Signals and 109.65 ns under Combinational Plan. These were 3.2% and 6.4%
slower than Alpha 2 and 0.2% and 9.8% faster than `571ad2e`, respectively.

Analog speed ran in three alternating pairs and Newton ran in two. The
largest slower analog speed median was the DC source solver at +1.8%, with
overlapping ranges in each pair. All six Newton medians were within 1.1% of
Alpha 2. Both paced workers stayed above 198,000 steps/s in every round at a
200,000 steps/s target.

## CircuitJS import and signal browser follow-up

The application harness now imports a CircuitJS text fixture with 512
resistors and 512 wires. The fixture checks the imported counts and requires
an empty diagnostic report. It runs last to preserve the existing fixture
order. Each revision ran four times in varied order.

The importer reuses one token buffer across element lines. Lead normalization
checks wire attachments only for symbols that have a different layout to try.
This preserves the route checks for long imported leads. On the native-size
ladder fixture, release, the revision before the lead change (`e364023`), and
the lead change (`d2b2b65`) measured 783.71 µs, 731.99 µs, and 292.73 µs
respectively. The final revision took 62.6% less time than Alpha 2 and 60.0%
less than `e364023`. None of the four sample ranges overlapped either baseline.

In the same runs, canvas scene construction took 175.10 µs versus 166.81 µs
on `e364023` (+5.0%), with overlapping sample ranges in two of four rounds.
The Alpha 2 median was 297.39 µs. All other pre-existing application medians
stayed within 1.2% of `e364023`.

The signal browser caches the selected row indices until the query or signal
catalog changes. A separate headless egui probe rendered a catalog built from
4,096 resistors. Each revision ran four times with nine samples per run. The
probe measured steady frames for an empty search and for `monitor voltage`,
with the catalog and query already loaded.

| Signal browser frame | Alpha 2 | Sixth checkpoint | Cached rows (`e364023`) |
| --- | ---: | ---: | ---: |
| All signals | 55.87 µs | 55.41 µs | 24.30 µs |
| Filtered signals | 372.58 µs | 362.71 µs | 22.95 µs |

## Sixth profile-guided checkpoint

The five-milestone revision is `fc493c6af403`. The optimized revision is
`8d81fc1ba993`. A macOS stack sample at 1 ms intervals on the previous
checkpoint (`4f93fe1`) showed edit rebuild time in connection construction
and circuit expansion. The simulator now stores instance paths per subcircuit
scope and uses scope offsets to find the previous state. This removes the
per-node path vectors and the per-node path lookup during hierarchical edits.

The same application harness ran four times per revision in varied order. The
flat edit fixture checks that a live output survives rebuilding. The nested
fixture inserts an annotation before 128 register instances and checks that
selected instances retain distinct values. Both edit medians stayed within
0.4% of the previous checkpoint, with overlapping ranges in all four rounds.

| Application fixture | Alpha 2 | Previous checkpoint | Optimized | Change from Alpha 2 |
| --- | ---: | ---: | ---: | ---: |
| Native decode | 642.40 µs | 468.87 µs | 468.58 µs | −27.1% |
| Native encode | 350.17 µs | 283.88 µs | 284.12 µs | −18.9% |
| Legacy circuit import | 57.12 µs | 56.87 µs | 56.64 µs | −0.8% |
| Canvas scene construction | 301.50 µs | 163.87 µs | 162.85 µs | −46.0% |
| Canvas candidate query | 299.1 ns | 297.2 ns | 294.2 ns | −1.7% |
| Flat edit rebuild | 361.69 µs | 310.59 µs | 309.44 µs | −14.4% |
| Nested edit rebuild | 669.50 µs | 562.69 µs | 561.22 µs | −16.2% |
| Patch 16,384 RAM words | 180.91 µs | 22.53 µs | 22.33 µs | −87.7% |

The 30-fixture digital suite ran in two alternating pairs. The planned
clocked-display fixture had the largest slower median, with overlapping
sample ranges in one pair. Changed Signals' shared ROM bus was 4.6% slower,
with overlapping ranges in both pairs.

| Digital fixture | Alpha 2 | Optimized | Change from Alpha 2 |
| --- | ---: | ---: | ---: |
| Combinational Plan, deep dense | 2.182 µs | 1.426 µs | −34.6% |
| Combinational Plan, wide logic | 2.336 µs | 2.330 µs | −0.3% |
| Combinational Plan, clocked display | 89.70 ns | 97.75 ns | +9.0% |

An eight-round follow-up ran only the clocked display and shared ROM bus
with Changed Signals and Combinational Plan. The planned display measured
94.75 ns on Alpha 2, 93.75 ns on the previous checkpoint, and 90.90 ns on
the optimized revision. The Changed Signals ROM bus measured 100.05 ns,
116.45 ns, and 112.40 ns in the same order. Its optimized sample ranges
overlapped Alpha 2 in six of eight rounds. The planned ROM bus also remained
slower than Alpha 2 in this probe (+7.3%) and improved on the previous
checkpoint (−2.6%).

Analog speed ran in three alternating pairs and Newton ran in two. The
largest slower medians were the inverting amplifier with tracing (+1.6%) and
the reduced 24-device MOS/Zener ladder (+1.5%). Their sample ranges overlapped
in one of three and both of two pairs, respectively. In every round both
paced workers stayed above 198,000 steps/s at a target of 200,000 steps/s.

## Combinational Plan follow-up

The fifth checkpoint's wide-logic result prompted a focused benchmark of
Combinational Plan. The same probe ran on Alpha 2, the fifth checkpoint
(`6ac45c2`), and the fixed two-input evaluator. A four-second macOS stack sample
showed the general gate evaluator in the planned path. A planned operation now
uses its known operand to resolve an indeterminate AND or OR input directly.

The probe used eight interleaved rounds and retained the workload's output
assertions. Times are per simulator update.

| Fixture | Release | Fifth checkpoint | Optimized |
| --- | ---: | ---: | ---: |
| Wide logic | 2.411 µs | 2.470 µs | 2.387 µs |
| Deep dense inverter chains | 2.197 µs | 1.499 µs | 1.458 µs |

The full 30-fixture digital suite ran on Alpha 2 and `557e9394fcf4` in
two alternating pairs using the same harness. Combinational Plan's wide-logic
median was 2.414 µs versus 2.329 µs on Alpha 2 (+3.6%), with overlapping
sample ranges in both pairs. Dense inverter chains took 1.464 µs versus
2.209 µs (−33.8%). Changed signals' wide-logic fixture had the largest slower
median at 4.6%, with overlapping ranges in one pair.

## I²C and SPI decode follow-up

The decoders now carry forward the previous levels and read each capture row
once. A standalone benchmark on packed 2,048-row captures used eight
alternating pairs and compared against the preceding decoder implementation.
It also checked that event ranges, labels, and error flags matched across
32 input variations for each case.

| Decode fixture | Before | Optimized | Time change |
| --- | ---: | ---: | ---: |
| I²C, clock active | 10.03 µs | 5.69 µs | −43.3% |
| I²C, clock idle | 15.58 µs | 10.48 µs | −32.8% |
| SPI, clock active | 8.03 µs | 6.60 µs | −17.8% |
| SPI, clock idle | 5.15 µs | 4.23 µs | −17.9% |

## Fifth profile-guided checkpoint

The five-milestone revision is `0d6c159be9cc`. The optimized revision is
`60e61882bf6c`. A four-second macOS stack sample at 1 ms intervals of a wide
VCD export identified the per-channel scan for observed signal widths.
The exporter now finds widths in one pass over the sample rows and formats
each channel identifier once.

The standalone VCD benchmark exported 2,048 rows with 64 channels in eight
alternating pairs. Both implementations produced identical output on each
fixture. The baseline in this table is the five-milestone revision.

| VCD fixture | Before | Optimized | Time change |
| --- | ---: | ---: | ---: |
| Sparse signal changes | 309.9 µs | 258.4 µs | −16.6% |
| Dense signal changes | 5.406 ms | 4.869 ms | −9.9% |

The application harness ran three times per revision in varied order. All
six application medians stayed within 0.9% of the five-milestone revision.

| Application fixture | Release | Optimized | Time change |
| --- | ---: | ---: | ---: |
| Native decode | 649.66 µs | 473.33 µs | −27.1% |
| Native encode | 356.66 µs | 294.67 µs | −17.4% |
| Legacy circuit import | 57.95 µs | 57.42 µs | −0.9% |
| Canvas scene construction | 301.86 µs | 163.93 µs | −45.7% |
| Canvas candidate query | 299.9 ns | 297.9 ns | −0.7% |
| Patch 16,384 RAM words | 182.07 µs | 22.53 µs | −87.6% |

The digital suite ran in two alternating pairs. The largest slower median
was Combinational Plan's wide-logic fixture at 7.1% above release. Its sample
ranges overlapped in one pair.

| Digital fixture | Release | Optimized | Time change |
| --- | ---: | ---: | ---: |
| Combinational Plan, deep dense | 2.153 µs | 1.460 µs | −32.2% |
| Full Scan, UART loopback | 46.35 ns | 42.45 ns | −8.4% |
| Combinational Plan, wide logic | 2.321 µs | 2.486 µs | +7.1% |

The analog speed suite ran in three alternating pairs and Newton ran in two.
All five wire-flow medians stayed within 0.8% of release, and all six Newton
medians stayed within 0.5%. The largest raw analog speed change was a 2.5%
increase for the DC resistor with tracing. Both paced workers stayed above
198,000 steps/s against a 200,000 steps/s target.

## Digital trace snapshot packing

Published digital traces store samples in one contiguous buffer. The
standalone benchmark compared Alpha 2's per-row cloning with contiguous
packing. Eight alternating pairs packed the same rows and checked that the
resulting samples matched. The fixture measures sample copying and allocation
at publication.

| Capture shape | Release | Contiguous | Time change |
| --- | ---: | ---: | ---: |
| 96 rows × 8 channels | 2.003 µs | 0.449 µs | −77.6% |
| 2,048 rows × 16 channels | 75.004 µs | 14.186 µs | −81.1% |

## Fourth profile-guided checkpoint

The five-milestone checkpoint is `e81d3ff7e12e`. The optimized revision is
`bcc8bdb50fa3`. macOS `sample` collected application and digital stacks at
1 ms intervals for up to four seconds each. Full Scan delta propagation
dominated the opening digital fixtures. The application profile showed
allocation and scalar formatting inside the native writer. The writer now
emits each circuit body directly, holding one encoded component at a time
and traversing wires by reference. Before and after builds produced identical
bytes for 70 documents, including built-in examples, nested definitions,
and escaped labels.

The application harness ran three times per revision in varied order.

| Application fixture | Release | Five milestones | Optimized | Change vs release |
| --- | ---: | ---: | ---: | ---: |
| Native decode | 643.53 µs | 470.20 µs | 469.62 µs | −27.0% |
| Native encode | 355.97 µs | 345.39 µs | 293.29 µs | −17.6% |
| Legacy circuit import | 57.57 µs | 57.02 µs | 56.88 µs | −1.2% |
| Canvas scene construction | 301.86 µs | 173.56 µs | 170.50 µs | −43.5% |
| Canvas candidate query | 293.2 ns | 293.5 ns | 296.5 ns | +1.1% |
| Patch 16,384 RAM words | 182.42 µs | 22.66 µs | 22.16 µs | −87.9% |

Native encode improved 15.1% from the five-milestone checkpoint. A separate
buffered 8-bit ROM export benchmark compared per-address lookup with
sequential run iteration. It exported 131,078 words, starting inside one
run and ending beyond the image. Across eight alternating pairs of 60
exports to memory, median time fell from 1.805 ms to 0.279 ms (84.6%), with
byte-identical output.

The digital suite ran in two alternating pairs. Combinational Plan's
wide-logic fixture had the largest slower median at 4.8%, with overlapping
sample ranges in both pairs.

| Digital fixture | Release | Optimized | Time change |
| --- | ---: | ---: | ---: |
| Combinational Plan, deep dense | 2.177 µs | 1.436 µs | −34.0% |
| Changed signals, 6502 with tracing | 211.8 ns | 199.3 ns | −5.9% |
| Full Scan, wide logic | 8.447 µs | 8.023 µs | −5.0% |
| Combinational Plan, wide logic | 2.347 µs | 2.459 µs | +4.8% |

The analog speed suite ran in three alternating pairs and Newton ran in two.
The largest raw solver change was a 3.4% time increase for the DC source
(50.0 to 51.7 ns). Newton medians stayed within 2.1% of the release.
The paced AC-source and amplifier workers each exceeded 198,000 steps/s
against a 200,000 steps/s target.

## Third profile-guided checkpoint

The five-milestone checkpoint is `cc76bd9a54ef`. The optimized revision is
`a17daac72b9a`. macOS `sample` collected application and analog throughput
stacks at 1 ms intervals for up to four seconds each. Spatial-index
partitioning was the most frequent application stack leaf. Computing
rectangle centers once for each index build removed that work from the
partition comparator and preserved candidate order.

The application harness ran three times per revision in varied order.

| Application fixture | Release | Five milestones | Optimized | Change vs release |
| --- | ---: | ---: | ---: | ---: |
| Native decode | 645.92 µs | 470.43 µs | 472.49 µs | −26.9% |
| Native encode | 356.58 µs | 357.50 µs | 360.72 µs | +1.2% |
| Legacy circuit import | 57.75 µs | 57.66 µs | 57.48 µs | −0.5% |
| Canvas scene construction | 300.40 µs | 291.75 µs | 164.93 µs | −45.1% |
| Canvas candidate query | 299.8 ns | 297.5 ns | 293.4 ns | −2.1% |
| Patch 16,384 RAM words | 182.18 µs | 22.26 µs | 22.70 µs | −87.5% |

Scene construction improved 43.5% from the five-milestone revision. The
fixture covers headless spatial indexing and scene geometry.

The PCM history check ran the release and optimized history implementations
in the same optimized Rust process, with eight alternating pairs. Each run
timed 30,000 writes of 256 samples and 32 snapshots of a full 30-second
history. The harness verified identical snapshot samples across a wrap.

| PCM history operation | Release | Optimized | Time change |
| --- | ---: | ---: | ---: |
| Write 256 samples | 357.8 ns | 354.1 ns | −1.0% |
| Read a full history | 913.9 µs | 261.9 µs | −71.3% |

The digital suite ran in two alternating pairs. Full Scan's clocked-display
fixture had the largest slower median at 4.7%, with overlapping sample ranges
in both pairs.

| Digital fixture | Release | Optimized | Time change |
| --- | ---: | ---: | ---: |
| Combinational Plan, deep dense | 2.175 µs | 1.471 µs | −32.4% |
| Changed signals, 6502 with tracing | 208.9 ns | 199.5 ns | −4.5% |
| Full Scan, clocked display | 154.5 ns | 161.7 ns | +4.7% |

The analog speed suite ran in three alternating pairs and Newton ran in two.
All 20 raw analog speed medians changed by about 1% or less. Both paced analog
workers stayed within 1% of their 200,000 steps/s target. All six Newton
medians stayed within 0.9% of the release.

## Second profile-guided checkpoint

The five-milestone checkpoint is `6963e790d304` and the optimized revision is
`5cac9c7e97ca`. macOS `sample` collected stacks at 1 ms intervals for up to
four seconds per workload. Full Scan delta propagation dominated the opening
digital fixtures. Dense matrix factorization and Accelerate dominated the
Newton run. The application profile highlighted JSON member removal and
per-word RAM page lookup, which guided the changes in this checkpoint.

The application benchmark used the same harness on three archived revisions,
with three runs per revision and varied execution order.

| Fixture | Release | Five milestones | Optimized | Change vs release |
| --- | ---: | ---: | ---: | ---: |
| Native decode | 639.60 µs | 653.78 µs | 465.00 µs | −27.3% |
| Native encode | 354.85 µs | 349.51 µs | 350.89 µs | −1.1% |
| Legacy circuit import | 57.22 µs | 57.65 µs | 57.53 µs | +0.5% |
| Canvas scene construction | 300.54 µs | 299.17 µs | 299.67 µs | −0.3% |
| Canvas candidate query | 295.0 ns | 297.9 ns | 291.3 ns | −1.3% |
| Patch 16,384 RAM words | 180.35 µs | 178.62 µs | 22.28 µs | −87.6% |

Native decode time fell 28.9% from the five-milestone revision by skipping
lookups after the JSON member map is empty and formatting component
descriptions only when reporting errors. Patching RAM page by page cut the
patch time by 87.5% from that revision and preserved untouched page snapshots.
Legacy import times had overlapping sample ranges.
The application suite measures headless workloads. Scope redraw, screenshot
rendering, and Telnet throughput are outside its timing coverage.

The Combinational Plan precomputes gate operations for known inputs. Linear
inverter chains of a single width read their input once and publish every
intermediate output. The reference evaluator still handles indeterminate
inputs to binary gates. Inlining the plan loop alone left the dense-chain
slowdown in place, so the final change specializes the chain itself.

The digital comparison uses two alternating pairs. A separate benchmark
overlapped the first pair, so that pair was replaced. The largest slower
digital median was Full Scan's traced 6502 at 3.6%, with overlapping sample
ranges.

| Digital fixture | Release | Optimized | Time change |
| --- | ---: | ---: | ---: |
| Combinational Plan, deep dense | 2.194 µs | 1.438 µs | −34.5% |
| Combinational Plan, wide logic | 2.360 µs | 2.299 µs | −2.6% |
| Full Scan, wide logic | 8.296 µs | 8.048 µs | −3.0% |
| Full Scan, 6502 with tracing | 912.2 ns | 945.1 ns | +3.6% |
| Changed signals, 6502 with tracing | 205.1 ns | 204.3 ns | −0.4% |

Analog solver and pacing used three alternating pairs. The 20 solver, trace,
scope, and wire-flow median times stayed within 1.3% of Alpha 2. Two
alternating pairs covered the Newton fixtures.

| Analog fixture | Release | Optimized | Change |
| --- | ---: | ---: | ---: |
| Full Newton, 384-stage MOSFET and Zener | 2.386 ms | 2.390 ms | +0.1% time |
| Reduced Newton, same fixture | 47.32 µs | 47.76 µs | +0.9% time |
| AC-source worker, 200,000 steps/s target | 198,830 steps/s | 198,619 steps/s | −0.1% throughput |
| Inverting amplifier worker, same target | 199,221 steps/s | 199,431 steps/s | +0.1% throughput |

## Earlier application checkpoint

Candidate `aa7fa2f292b1` includes the single-node edit and RAM patch changes.
Both revisions used the same application benchmark source and ran twice in
alternating order.

| Fixture | Release | Candidate | Time change |
| --- | ---: | ---: | ---: |
| Native decode | 673.24 µs | 652.88 µs | −3.0% |
| Native encode | 365.65 µs | 351.12 µs | −4.0% |
| Legacy circuit import | 72.49 µs | 71.12 µs | −1.9% |
| Canvas scene construction | 313.76 µs | 298.84 µs | −4.8% |
| Canvas candidate query | 306.55 ns | 305.85 ns | −0.2% |
| Patch 16,384 RAM words | 495.81 µs | 185.49 µs | −62.6% |

The canvas figures cover headless scene work. They exclude GPU rendering and
native window interaction.

## Earlier simulator checkpoint

The initial comparison used `7c70310be00c` for the candidate, with two
alternating runs per revision. The Dirty and
Planned fixtures stayed close to the release, as did full and reduced Newton
solving. The largest elapsed-time changes in Full Scan and short analog
fixtures overlapped broad sample ranges in at least one run. Interpret those
as noisy until they repeat. The analog worker retained its 200,000 steps/s
target.

| Fixture | Release | Candidate | Time change |
| --- | ---: | ---: | ---: |
| Dirty deep dense | 13.21 µs | 13.23 µs | +0.2% |
| Dirty deep sparse | 1.270 µs | 1.255 µs | −1.1% |
| Dirty 6502 with tracing | 246.25 ns | 246.15 ns | 0.0% |
| Planned deep dense | 2.834 µs | 2.848 µs | +0.5% |
| Planned deep sparse | 601.00 ns | 613.85 ns | +2.1% |
| Full Newton, 384-stage MOSFET and Zener | 2.397 ms | 2.430 ms | +1.3% |
| Reduced Newton, same fixture | 48.99 µs | 48.92 µs | −0.1% |

The first profiling pass used macOS `sample` on `7c70310be00c` for four
seconds per workload at 1 ms intervals. The digital profile concentrated in
Full Scan delta propagation and gate evaluation. The analog profile showed
point hashing and lookup inside scope recording, alongside Newton
factorization, convergence, and allocation work.

## Profile-guided scope optimization

The paired run compared `b3ff98e` with only the analog probe change from
`81cf1a435cd8` applied. Three alternating pairs ran nine measured samples
per fixture. Probe points now resolve when the trace channels or circuit
topology change, and untraced runs skip the trace cache entirely.

| Fixture | Before | After | Time change |
| --- | ---: | ---: | ---: |
| DC source, trace | 62.3 ns | 52.2 ns | −16.2% |
| DC resistor, trace | 70.3 ns | 60.3 ns | −14.2% |
| DC source, scope snapshots | 96.9 ns | 86.2 ns | −11.0% |
| AC source, trace | 62.9 ns | 59.3 ns | −5.7% |
| Inverting amplifier, scope snapshots | 633.2 ns | 620.7 ns | −2.0% |

All 20 raw fixture medians improved in this run. The paced worker
measurements remained within 0.1% of the pre-change rates.

## Profile-guided optimization

`benches/pgo.py` compares the shipped ThinLTO release profile against a PGO build trained on a fixed corpus. Both binaries are built from revision `8dbef5d` with the same flags except for the profile data, and the holdout below was never executed while collecting profiles. Measurements were collected on Linux x86_64 with Rust 1.100.1, two alternating rounds per suite; a delta counts only when the per-round medians do not overlap, otherwise the verdict is noise. The Crazy Small CPU holdout is skipped here because `DIGITAL_EXAMPLES` is not set.

| Holdout fixture | ThinLTO | PGO | Change | Verdict |
| --- | ---: | ---: | ---: | ---: |
| 6502-kernel (Dirty) | 290.0 ns/update | 218.7 ns/update | −24.6% | faster |
| 6502-kernel (Planned) | 269.2 ns/update | 228.1 ns/update | −15.3% | faster |
| mos-zener-24 | 50,728.2 ns/update | 52,608.3 ns/update | +3.7% | slower |
| mos-zener-24-reduced | 8,707.2 ns/update | 9,302.5 ns/update | +6.8% | slower |
| mos-zener-96 | 575,406.8 ns/update | 584,514.7 ns/update | +1.6% | slower |
| mos-zener-96-reduced | 22,476.2 ns/update | 24,679.3 ns/update | +9.8% | slower |
| mos-zener-384 | 8,495,764.9 ns/update | 8,938,415.5 ns/update | +5.2% | noise |
| mos-zener-384-reduced | 80,697.3 ns/update | 83,981.5 ns/update | +4.1% | slower |
| nested-edit-rebuild | 1,262,261.1 ns/update | 937,915.1 ns/update | −25.7% | faster |
| ram-patch-16k | 30,816.3 ns/update | 38,403.3 ns/update | +24.6% | slower |
| circuitjs-import | 1,064,644.5 ns/update | 1,060,118.1 ns/update | −0.4% | noise |
| canvas-junction-scene | 288,156.4 ns/update | 251,698.4 ns/update | −12.7% | faster |

PGO helps the 6502 kernel and the edit-rebuild and canvas workloads, and hurts the analog Newton solves and the RAM patch. The Newton solves and the RAM patch are held out, so their slowdowns are not a training artifact. Reproduce with `python3 benches/pgo.py --offline`.

## Reproduce the release comparisons

```sh
python3 benches/compare.py --baseline v0.1.0-alpha.4 --candidate v0.1.0-alpha.5 \
  --isolated-targets --rounds 3 --json
```

The revision IDs above reproduce each saved checkpoint after either branch
moves. The earliest checkpoints used these exact pairs.

```sh
python3 benches/compare.py --offline --baseline 0ec0866745ef --candidate 7c70310be00c \
  --suite digital --suite analog-speed --suite analog-newton --json
python3 benches/compare.py --offline --baseline 0ec0866745ef --candidate aa7fa2f292b1 \
  --suite application --json
```
