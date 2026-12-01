# Subcircuit execution

**Status.** Prototype. The current simulator expands subcircuit instances into
its netlist. Combinational plan optimizes eligible gate regions and retains
their internal net values for inspection. [Simulation kernel reference](simulation-kernels.md#combinational-plan)

## Subcircuit boundaries

The executor optimizes a subcircuit as one unit. For a closed box, preserve the
values, ordering, and simulation timing observable at its external ports.
Retain any device interactions that cross the box boundary, including devices
embedded inside it.

Internal wires and gates can be folded, fused, or eliminated when their effects
are represented in the compiled logic and state. An internal clock edge still
matters if it changes an output or advances state that later affects an output.
The compiled circuit can account for that edge without publishing the internal
signal or falling back to gate-by-gate simulation. UI snapshots need only the
values the current view displays.

Use the existing keyboard → subcircuit → terminal regression as a starting
point. It replays keyboard input and compares timestamped transitions and
terminal bytes across the shipped kernels. A whole-subcircuit executor
should pass that same boundary check, including fixtures with internal state,
feedback, and device interactions. Measure startup and steady-state cost
separately. [Runtime regression](../crates/logicraft-runtime/src/runtime/mod.rs) ·
[Execution benchmarks](simulation-kernels.md#verification)

## The prototype executor

The prototype kernel, `Execute`, compiles the gates of one subcircuit
instance into a single executor that runs at settle-end. Only leaf scopes get
an executor, and only gates whose outputs are read by another compiled gate
in the same instance, by a terminal, or by the instance's own ports compile.
A gate feeding a stateful component, a clock pin, a gate in another scope, or
any other reader that samples its input before the circuit settles stays on
the dirty scheduler, so its delta timing is retained. Executors do not chain
across scope boundaries: a parent and a child instance each run their own
executor, in scope order, and the backward pass keeps a gate dirty when a
gate in another scope reads its output.

When a boundary net changes, the dirty scheduler queues the executor. After
delta propagation finishes, the executor runs once in topological order,
reading boundary inputs from the settled nets and publishing every gate's
output, so the settled values are visible to the trace, the UI and readers
that sample after the circuit settles. Internal nets keep no stored value
between runs. The kernel is headless: it is not listed in the UI or the MCP
kernel names. [Executor](../crates/logicraft-digital/src/sim/execute.rs)

## Measured comparison

A subcircuit with a stateful feedback loop (a T flip-flop gating the serial
line) and a 64-gate inverter chain inside, driving a top-level output, toggled
4096 times per sample over 9 samples. The chain compiles under Execute but
stays dirty under Planned, which does not compile gates feeding a terminal.
Measured on this VM (Linux x86_64, rustc 1.100.1, release bench profile):

| Kernel | Startup (µs) | ns/update |
| --- | --- | --- |
| FullScan | 249.7 | 153,363.6 |
| Dirty | 87.1 | 2,121.3 |
| Planned | 96.4 | 2,155.3 |
| Execute | 89.9 | 579.7 |

Execute is about 3.7× faster per update than Dirty and Planned on this
workload, and FullScan is about 265× slower than Execute. Startup cost is
the same order of magnitude across Dirty, Planned and Execute. Reproduce with
`cargo bench --locked --bench execution -- --subcircuit-execute`.
