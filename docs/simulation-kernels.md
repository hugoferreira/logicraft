# Simulation kernels

Logicraft ships three digital kernels to propagate signals between runtime events.

| Label in Simulation settings | Benchmark name | Use |
| --- | --- | --- |
| **Changed signals** | `Dirty` | Default in the desktop app. Visits components affected by changes. |
| **Combinational plan** | `Planned` | Runs eligible gate regions in dependency order and uses dirty scheduling elsewhere. |
| **Full scan** | `FullScan` | Reference kernel that visits every component on each pass. |

Choose a kernel under **Execution kernel** on the **Solver** tab of the toolbar’s **Solver** panel. [Simulation settings](user-guide.md#configure-simulation)

## Shared netlist and timing

The simulator expands usable subcircuit instances, joins wired points and
tunnels into numbered nets, and records the net at each component pin.
Component outputs and resolved net values have separate storage because several
outputs can drive the same net. The runtime supplies clock and peripheral
events to the simulator and observes the settled values after each update.
The UI receives snapshots at its own cadence.
[Netlist and evaluator](../crates/logicraft-digital/src/sim.rs) · [Runtime](../crates/logicraft-runtime/src/runtime/mod.rs)

In a delta step, components read the previous set of net values and update
their own outputs or state. The scheduler then resolves the affected nets
before any component can sample them again. A delta advances propagation and
can produce a derived clock edge within a single runtime update. All deltas in
an update share its simulation timestamp.

The MOS 6502 and the SPI SD card use the shared component evaluator. A 6502
falling clock edge completes the current bus transaction and publishes the
next cycle's pins. The SD card samples MOSI on rising edges and updates MISO
on falling edges. The planned kernel keeps the gate paths that feed these
components on the dirty scheduler so they receive the same ordered signal
transitions as under full scan.
[MOS 6502](../MECHANICS.md#mos-6502) · [SD card](../MECHANICS.md#sd-card-and-serial-interfaces)

Each net and each driver output is stored as three bit planes: the value of
each lane, the lanes that float, and the lanes in fault. A lane in fault is
unknown, or in conflict when its value bit is set. The resolver folds the
drivers of a net lane by lane in circuit order, then gives the floating lanes
the level of a pull resistor. Two drivers with different values put a lane in
conflict. A net whose pins have different widths is in conflict on every lane.
Driver order matters on a lane. Folding `0, 1, Unknown` produces a conflict,
while folding `Unknown, 0, 1` produces an unknown lane.

A reading of a whole net as one signal reports a conflict if any lane is in
conflict, then unknown if any lane is unknown, then a partial bus if some lanes
float. A component input that needs a whole word reads each of these as
unknown. A bus transceiver passes the state of each lane on separately.

A splitter outside a loop of splitters is wiring. When the netlist is built,
each of its output lanes is bound to the lane of the net that drives it,
through any chain of splitters. Adjacent source lanes with the same shift
share one binding. The kernels update affected bindings in the delta in
which the source net changes. A net that only splitters drive and no component
reads has no stored value. The view computes it from the source nets.

The Timing view captures settled simulation updates while it is open. Right-click a
pin or wire and choose **Add to timing view** to capture that instance's net,
including inside subcircuits. Adding channels starts a fresh live capture. Circuit
edits clear custom channels because their points may refer to different nets
after rebuilding. Frozen captures carry their own labels. VCD uses elapsed
simulation time when timestamps are available. The horizontal axis can also
show update order.

## Full scan

Each delta visits the expanded components in circuit order. It rebuilds a
second net array from the driver outputs, mismatches, and pulls. The circuit settles when the two net arrays are equal and no further propagation is pending. Otherwise the arrays swap roles and evaluation repeats. At the propagation limit, the kernel marks the circuit as
oscillating and sets the nets still changing on that delta to unknown.
[Full scan implementation](../crates/logicraft-digital/src/sim.rs)

Full scan pays for every visit and resolution on each delta. A change near the
start of a long chain can therefore require repeated passes over unrelated
branches. Its two arrays make the boundary between evaluation and publication
explicit.

## Dirty scheduling

The dirty scheduler stores reverse dependencies for each net and caches the
lanes that each driver last drove. An external source change queues its component.
A delta evaluates the queued components and gathers the nets they drive. A
single-driver net with matching widths and no pulls takes that driver’s value
directly. An unchanged direct net skips the resolution queue. Other nets
resolve their cached drivers in circuit order. A net
whose resolved value changes queues its readers for the next delta.
Alias notifications are drained in route order. The first 64 routes
use one word local to the delta. Larger circuits use additional words
for higher route indices. A summary word skips the words that have no
pending notifications.
A source queues resolution for a splitter output with a pull resistor or
another driver when a changed lane reaches that output.
Scheduler initialization seeds the work queues. After reaching the oscillation
limit, the scheduler also reseeds them for the next update.
[Dirty scheduler implementation](../crates/logicraft-digital/src/sim/dirty.rs)

A reader is queued only by a change that can alter its outputs or state. A
register is queued by its clock and samples data on the edge. A flip-flop with
asynchronous set and clear is not evaluated on the falling edge of its clock.
A multiplexer is queued by a data input only while the selector points at it,
and a bus transceiver by a side only while the direction reads that side.
A chip-select RAM is queued by an address change while selected and by a
change on its shared data bus while write is enabled. Its control inputs
always queue it.
The transceiver compares its terminal lanes together. A sparse change
stages the affected terminals directly, while a dense change scans the
terminals in order.

The scheduler skips work on stable branches while retaining the same
propagation steps. This is why a derived clock pulse can still reach a
flip-flop even when the pulse disappears before the circuit settles.

## Combinational plan

On larger stateless circuits with single-driver nets and no feedback, the
planner can order the whole graph through the wire aliases created by splitters.
When a few lanes change, an ordered worklist visits only steps reached by
changed nets. Each live input queues only the splitter slices that use its
changed lanes. The worklist scans its queued span and processes one bitmap
word at a time. The plan bounds the work reachable from each input lane. It
can sweep the ordered graph if the changed lanes can reach much of it. Both paths
publish each evaluated net, including intermediate values available to probes.
The plan copies splitter outputs that take a single contiguous slice directly.
It also compiles inverters and scalar binary gates, using a packed truth
table for the scalar gates. Either kind of gate can read a dedicated splitter
slice from its source in the same step. Probe reads still follow the wiring,
and changing kernels restores stored alias values for the next pass.
When every input lane has a driver and the live sources carry known words,
the dense sweep can evaluate gates and splitters using just the value plane.
[Feed-forward executor](../crates/logicraft-digital/src/sim/feed.rs)

For other circuits, the planned kernel builds ordered regions of eligible
unary and binary Boolean gates. Each operation stores its kind, width, and
net offsets. The planner checks drivers, pulls, and width conflicts, then
walks candidates in topological order and checks their depth against the
propagation limit. A backward pass keeps gates on the dirty scheduler when
their outputs feed an active component outside the plan. In particular, a
path to a flip-flop clock retains its delta timing.
[Plan builder and executor](../crates/logicraft-digital/src/sim/plan.rs)

When a boundary net changes, the dirty scheduler queues the region. After
delta propagation finishes, the region runs once in topological order, writing
each result directly to its single-driver net and updating the driver's lanes.
A later gate can read that result in the same pass. Independent single gates
with the same boundary nets share one region and one queue entry. The planner
also specializes same-width inverter chains and builds truth tables for scalar
regions of 4 to 64 gates with up to six boundary nets. A table row packs every
intermediate gate value, so those values remain available for inspection. If
any boundary net is floating, unknown, or in conflict, the region evaluates
its gates in order. Each table stores at most 64 rows.

The proposed whole-subcircuit design defines observability at the box boundary.
[Subcircuit execution design](execute-mode.md)

## Whole-subcircuit execution (prototype)

A headless prototype kernel compiles the gates of one subcircuit instance
into a single executor. Only leaf scopes get an executor, and only gates whose
outputs are read by another compiled gate in the same instance, by a terminal,
or by the instance's own ports compile; a gate feeding a stateful component,
a clock pin, a gate in another scope, or any other delta-timed reader stays
on the dirty scheduler. Executors do not chain across scope boundaries, so a
parent and a child instance each run their own executor in scope order.

When a boundary net changes, the dirty scheduler queues the executor. After
delta propagation finishes, the executor runs once in topological order,
reading boundary inputs from the settled nets and publishing every gate's
output, so the settled values are visible to the trace, the UI and readers
that sample after the circuit settles. Internal nets keep no stored value
between runs. The kernel is not listed in the UI or the MCP kernel names.
[Executor](../crates/logicraft-digital/src/sim/execute.rs)

## Verification

From the repository root, run `cargo bench --locked --bench execution` to compare the three shipped
kernels. Pass `-- --subcircuit-execute` to compare all four kernels on a
subcircuit with a stateful feedback loop and a long gate chain inside. The harness checks expected outputs before timing, measures
startup separately, and includes a deadline-driven UART replay. Simulator tests
also compare settled nets and state across kernels and exercise a derived clock
pulse alongside a planned branch.
[Benchmark harness](../benches/execution.rs) · [Measured baseline](../benches/baseline.txt) · [Scheduler tests](../crates/logicraft-digital/src/sim/dirty.rs) · [Mathematical properties](../crates/logicraft-digital/tests/kernel_properties.rs)

The component integration tests replay a 6502 ROM boot and bus write and an
SD card SPI session under each kernel. The SD test also checks the sectors
written to the host file.
[Component integration tests](../tests/core/)

### Crazy Small CPU

With Digital installed, run the following from the repository root. The replay checks that
the terminal prints `6765` after 729 cycles. A separate one-second run measures
full clock cycles per second on the background worker with snapshot sampling.
Set `CPU_CLOCK_HZ=10000` to override the original maximum-speed clock and
measure pacing. The curated example keeps its 1 kHz clock so the demo can be
observed without running continuously at full CPU speed.

```sh
DIGITAL_EXAMPLES=/Applications/Digital/examples cargo bench --locked --bench execution -- --crazy-small-cpu
```

| Alpha 5 kernel | Median time per settled boot edge |
| --- | ---: |
| Changed signals | 326 ns |
| Combinational plan | 331 ns |
| Full scan | 17.14 µs |

These M1 Pro measurements time only the 1,458 edges of each boot. The
Changed signals worker reached 1.45 MHz unpaced and about 1 MHz at a 1 MHz
target with trace capture. The published comparison includes hardware
counters, requested versus achieved clock rates, and replay instructions.
[Digital kernel measurements](performance.md#digital-kernel-changes-since-the-bit-plane-merge)

### Native window idle and clock profile

This historical profile used a release build on macOS on Apple silicon, with the native
window open and the mouse idle. Each row is the median of three 1.5-second
intervals after 1.5 seconds of warmup. CPU is the app process's user and
system time as a percentage of one core. Wakeups are the process interrupt
wakeups reported by `proc_pid_rusage`. Separate two-second macOS `sample`
captures checked the main and simulator threads on the active workloads.

| Scenario | CPU after | Wakeups/s before | Wakeups/s after |
| --- | ---: | ---: | ---: |
| Half adder at rest | <0.01% | 2 | 1 |
| RC low-pass paused with scope open | <0.01% | 1 | 1 |
| Automatic Counter at 1 Hz with scope open | 0.021% | 3 | 3 |
| Automatic Counter at 5 kHz with scope open | 0.408% | 877 | 565 |
| Ohm's law with scope open | <0.01% | 1 | 1 |
| RC low-pass running with scope open | 0.416% | 197 | 193 |
| RC low-pass running with scope and moving electrons | 0.427% | 197 | 195 |

The fast counter showed repeated simulator timeout waits. A 2 ms minimum
wait between closely spaced deadlines reduces those wakeups. The worker
still processes each edge at its scheduled simulation time and can wake
early for commands, audio refills, and snapshot publication. CPU readings
also varied in the analog control cases, where wakeups stayed nearly
constant, so the table uses wakeups for the before-and-after comparison.
