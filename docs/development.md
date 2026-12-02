# Development

Logicraft is written in Rust, with an egui interface rendered through wgpu. [Build and launch](../README.md#try-it)

Linux builds require ALSA development files for CPAL. Install `libasound2-dev`
on Debian or Ubuntu, or `alsa-lib-devel` on Fedora.
Optimized Cargo release builds use cross-crate ThinLTO. Benchmark reports
state the build profile and Git revision for each side.

## Simulation kernels

Use the [workspace architecture](workspace-architecture.md) to find the owning
crate. Solver behavior and compatibility checks live in the [digital kernel
reference](simulation-kernels.md) and the [analog solver reference](analog.md).

## Command line

```text
cargo run --release --locked -- [FILE] [--screenshot OUT.png] [--screenshot-view VIEW] [--mcp | --mcp-http[=ADDRESS]] [--test-vectors FILE [--kernel NAME]]
```

| Argument | Effect |
| --- | --- |
| `FILE` | Circuit to open at startup. Omit it to open the half-adder. |
| `--screenshot OUT.png` | Writes a PNG of the startup view and closes the window. Requires a graphical session. |
| `--mcp` | Serves the [MCP tools](mcp.md) over stdin and stdout without opening a window. |
| `--mcp-http[=ADDRESS]` | Opens the window and serves the MCP tools for it on a loopback address, by default `127.0.0.1:8347`. Prints the endpoint and bearer token to standard error. |
| `--screenshot-view VIEW` | Applies comma-separated selectors in order. Use `node=N` or `wire=N` with zero-based indices, `signals` for the Signals tab, and `measure` to open scope measurements. For analog terminal traces, select the node before `measure`. |
| `--test-vectors FILE` | Runs imported Digital test-case vectors in `FILE` without opening a window, on all three kernels. Exits 0 when every case passes, 1 for a mismatch, or 2 for a usage or input error. |
| `--kernel NAME` | With `--test-vectors`, runs only one kernel: `full-scan`, `changed-signals`, or `combinational-plan`. |

```sh
cargo run --release --locked -- crates/logicraft-formats/examples/analog/fullrectf.logicraft \
  --screenshot /tmp/logicraft-rectifier.png --screenshot-view node=0,measure
```

Test headers name inputs and outputs by label or package pin number (`/N`).
Rows accept numbers, parenthesized expressions, `bits(width, expression)`,
clock pulses (`C`), wildcards (`X`), and high-impedance values (`Z`). Driven and
expected numbers are masked to each pin's width. `#` starts a comment. An input
wildcard tries both 0 and 1. An output wildcard skips that comparison. Wildcard
combinations share the step number of their row. Each case must compare an output.

Scripts support assignments (`let`), `loop` and `repeat`, `while` conditions,
and calculated outputs (`declare`). Expressions can read fully driven outputs
and use `ite`, `signExt`, and `random`. Each case starts with the same random
seed across kernels, and `resetRandom;` restarts that sequence. A counted or
conditional loop can run up to 16,777,216 iterations each time it is entered.

Test setup applies before the first simulation step. `init NAME = VALUE;`
sets a named input or storage signal. `memory NAME(ADDRESS) = VALUE;` writes
one word to a named RAM. `program(WORDS)` loads the ROM marked as program
memory. Each test starts a fresh simulation with its own setup.

Gate-level latches can start at an unknown value (`X`) in Logicraft. Digital
can settle the same uninitialized feedback into one of several stable states
at startup. For reproducible vectors, connect **Startup reset** to force a
known latch state before the first row.

[Argument parsing](../src/main.rs) · [Screenshot view selection](../src/workbench/screenshot.rs)

## Design reference

Launch the standalone reference for the editor’s UI primitives.

```sh
cargo run --locked --bin logicraft-design-reference
```

The single pane displays interactive buttons, property controls, signal
rows, tabs, menus, icons, and palette swatches. Change the shared implementation and
rebuild either binary to see the change.
[Widgets](../src/widgets/) · [Palette](../src/render/paint/mod.rs) ·
[Icons](../src/render/paint/icons/mod.rs) · [Tabs](../src/widgets/tabs.rs) ·
[Menus](../src/widgets/menus.rs)

Add specimens and states for new primitives in the reference pane.
[Reference source](../src/workbench/design_reference.rs)

## Tests and benchmarks

```sh
cargo test --workspace --locked
```

The [testing guide](testing.md) covers named cases, reusable fixtures, property
tests, and coverage.

```sh
cargo clippy --workspace --locked --all-targets --all-features -- -D warnings
```

CI runs tests on macOS, Linux, and Windows. The strict Clippy job runs on macOS. [CI workflow](../.github/workflows/ci.yml)

The workspace shares one lint policy. Use `name/mod.rs` for modules with
submodules and `name.rs` for leaf modules. Import production dependencies
explicitly, place local declarations before executable statements, and put
inline test modules after the code they exercise. Use the narrowest visibility
that covers an item's callers and give lint exceptions a reason.

Set these variables to include tests that read example circuits from other simulators. Leave a variable unset to skip its external corpus.

```sh
DIGITAL_EXAMPLES=/path/to/Digital/examples \
CIRCUITJS_EXAMPLES=/path/to/circuitjs1/ts/public/circuits \
LOGISIM_EXAMPLES=/path/to/folder/of/circ/files cargo test --workspace --locked
```

For the CircuitJS1 and Logisim-evolution corpora, set `LOGICRAFT_IMPORT_AUDIT=1` and pass `-- --nocapture` to print omitted items.

Run each solver's focused benchmark without compiling the desktop app.

```sh
cargo bench --locked -p logicraft-digital --bench kernels
cargo bench --locked -p logicraft-analog --bench transient
```

Run the full simulation benchmark suite from the repository root.

```sh
cargo bench --locked --bench execution               # digital fixtures
cargo bench --locked --bench execution -- --analog   # analog fixtures
cargo bench --locked --bench execution -- --mos6502  # 6502 kernel and worker speed
DIGITAL_EXAMPLES=... cargo bench --locked --bench execution -- --digital-cpu  # Crazy Small CPU, or CPU_FILE
cargo bench --locked --bench spatial_index          # BoundsIndex versus rstar; results in [performance.md](performance.md#spatial-index-boundsindex-versus-rstar)
```

[`benches/baseline.txt`](../benches/baseline.txt) records a reference run and the conditions for comparing results across engines.

Compare a tagged release with another committed revision. The checkpoint
record uses exact commit IDs so it stays reproducible after a branch moves.

```sh
python3 benches/compare.py --baseline v0.1.0-alpha.4 --candidate v0.1.0-alpha.5 \
  --isolated-targets --rounds 3 --json > /tmp/logicraft-performance.json
```

The comparison builds committed snapshots and alternates their run order. An
isolated target directory keeps each revision’s Cargo artifacts separate.
It covers digital kernels, analog solver and worker throughput,
full and reduced Newton solves, and application workloads by default. The
application suite runs the same harness against both revisions for document
encoding and decoding, legacy imports, canvas geometry, and RAM patches.
Use `--baseline` and
`--candidate` to reproduce a comparison between exact Git revisions. The
JSON report records both commit IDs and each round's timing range so a later
review can distinguish a change from measurement noise. Lower ns/update and
higher steps/s are faster. A paced worker may stay near its configured target
even when the raw solver gets faster.
[Measured release checkpoints](../benches/release-performance.md)

### Profile-guided optimization

`benches/pgo.py` builds comparable ThinLTO and PGO benchmark binaries from
the same source, trains the PGO build on a fixed corpus, and compares the two
on held-out digital, analog, and application workloads. It is opt-in: it is
not part of `cargo test` or CI.

```sh
python3 benches/pgo.py --offline   # needs `rustup component add llvm-tools`
```

The training corpus is fixed in the script: the default digital fixtures,
the analog-speed fixtures, and six application fixtures (native decode and
encode, legacy import, canvas scene and candidates, flat edit rebuild). The
holdout is never executed while collecting profiles: the 6502 kernel and
worker, the Newton solves, and four application fixtures (nested edit
rebuild, 16k RAM patch, CircuitJS import, canvas junctions). When
`DIGITAL_EXAMPLES` is set, the Crazy Small CPU runs as an additional digital
holdout. The report (`target/pgo/pgo-report.json`, plus a table on stdout)
records the revision, toolchain, host, and every fixture's per-round medians
and ranges. A delta counts only when the per-round medians do not overlap;
with overlapping ranges the verdict is noise. The checked-in report lives in
[benches/release-performance.md](../benches/release-performance.md).

The application harness accepts `--only a,b,c` after `--` to run only the
named fixtures; `pgo.py` uses it to split the application suite into
training and holdout.

## Source layout

The [workspace package map](workspace-architecture.md#dependency-graph) lists library ownership and production dependencies.

| Path | Contents |
| --- | --- |
| `src/main.rs` | Argument parsing and window setup. |
| `src/lib.rs` | Declares desktop modules and preserves imports used by the root benchmark harnesses. |
| `src/workbench/` | Window layout, document state, canvas interaction, and digital and analog inspectors. |
| `src/mcp/`, `src/workbench/mcp/` | MCP transports and the tools that drive the workbench. |
| `crates/mcp-server/` | Vendored SolidCraft MCP protocol crate. |
| `crates/logicraft-circuit/` | Schematic model, component settings and presets, hierarchy expansion, and pin and net connectivity. |
| `crates/logicraft-formats/` | Native documents, file references, format detection, installed example catalogues, and Digital, Logisim-evolution and CircuitJS1 importers. |
| `crates/logicraft-digital/` | Digital simulator, three execution kernels, 6502 integration, and digital devices. |
| `crates/logicraft-runtime/` | Clock worker, pacing, frame publication, audio, and Telnet. |
| `crates/logicraft-analog/` | Analog solver, device equations, numerical kernels, and preview calculations. |
| `src/scope/` | Scope UI, acquisition, triggers, and presentation of measurements and decoded events. |
| `crates/logicraft-trace/` | Packed digital history, UART/I²C/SPI decoding, measurement algorithms, and VCD export. |
| `src/storage/` | Desktop storage for model libraries and file-backed SD images. |
| `src/render/`, `src/widgets/` | Schematic rendering, screenshot output, and shared controls. |
| `tests/core/`, `tests/formats/` | Cross-crate circuit and import-to-engine integration tests. |
| `benches/execution.rs` | Benchmark harness. |

## Binary distribution

The MIT license covers Logicraft’s original code. The source package includes GPL-2.0-or-later CircuitJS1 materials. Keep their license and attribution with the source. [MIT license](../LICENSE) · [CircuitJS1 example provenance](../crates/logicraft-formats/examples/analog/README.md)

The desktop build links the GPL-2.0-or-later 6502 core and Apache-2.0 dependencies, including winit. GPLv3 is compatible with both. Distributing the combined desktop binary under GPLv3 requires supplying its corresponding source or a source offer as allowed by GPLv3, and preserving the applicable third-party notices. [6502 dependency](../MECHANICS.md#mos-6502) · [GNU license compatibility](https://www.gnu.org/licenses/license-list.html#apache2) · [GPLv3 section 6](https://www.gnu.org/licenses/gpl-3.0.html#section6)
