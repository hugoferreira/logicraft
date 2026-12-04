# Workspace architecture

Logicraft uses one Cargo workspace and lockfile. The root package remains
`logic-workbench` and owns the desktop executable. Each library has a single
responsibility and can be built and tested with `cargo test -p <package>`. The table lists production dependencies within the workspace.

## Dependency graph

| Package | Owns | Workspace dependencies |
| --- | --- | --- |
| `logicraft-circuit` | Schematic data, component settings and built-in presets, symbols, pins, subcircuit definitions, and structural connectivity. | None |
| `logicraft-formats` | Native JSON, bounded reads and atomic writes, file references, Digital, Logisim-evolution, and CircuitJS1 import, and installed example catalogues. | Circuit |
| `logicraft-digital` | FullScan, Dirty, and Planned execution, digital device state, RAM, CPU integration, and digital signal snapshots. | Circuit |
| `logicraft-analog` | Device equations, analog topology and stamping, matrix kernels, integration, and numerical samples. | Circuit |
| `logicraft-trace` | Packed digital rows and history, UART/I²C/SPI decoding, timestamped measurements, and VCD export. | Circuit |
| `logicraft-runtime` | Real-time scheduling, commands and frames, trigger retention, audio output, and live peripheral I/O. | Circuit, Digital, Analog, Trace |
| `logicraft-schematic` | Digital schematic geometry, layout checks, and orthogonal routing. | Circuit |
| `logicraft-session` | Document transactions, checked drafts, and live simulation commands without a window. | Circuit, Formats, Runtime |
| `logicraft-ui` | Shared egui theme, action glyphs, and controls. | None |
| `logic-workbench` | Desktop startup, editing, rendering, inspectors, scope controls, example browsing, screenshots, and the MCP tools. | Circuit, Formats, Digital, Analog, Trace, Runtime, Schematic, Session, UI, MCP server |
| `solidcraft-mcp-server` | Vendored from SolidCraft. JSON-RPC, the MCP lifecycle, argument checks, and the loopback HTTP transport. | None |
| `logicraft-test-support` | Shared synthetic circuit fixtures and temporary test file trees. | Circuit |

[Workspace manifest](../Cargo.toml)

Importers return an in-memory circuit and import diagnostics. Either engine can
run a circuit built in Rust without loading a file or starting a worker. The
runtime adapts engine inputs and results to a live session. Trace analysis
works on captured samples and timestamps. The desktop app owns
egui, file dialogs, and rendering dependencies.

`logicraft-test-support` shares synthetic circuit fixtures. It is a development
dependency of the suites that use it. [Testing workflows](testing.md)

## Boundaries and compatibility

- Keep hierarchy expansion and bidirectional port inference with the circuit
  model. The digital engine adds width-conflict and pull-bias behavior to the
  shared pin and net topology. Preserve scope ordering, net representatives,
  tunnel locality, and pin numbering.
- The digital engine compiles splitter routes, net readers, and eligible
  feed-forward schedules. Stateful devices retain their delta order. The clock
  worker supplies scheduled timestamps to the trace path. [Digital execution](simulation-kernels.md)
- The formats crate owns `encode`, `decode`, `load`, and `save`. Preserve
  native JSON versions, defaults, stable IDs, and external versus embedded
  module semantics. Preserve file-relative lookup, cycle and depth checks,
  import diagnostics, and atomic publication.
- Keep persisted analog parameters and built-in preset values with the model
  so file loading can validate them independently. Keep equations, stamping,
  and preview calculations with the analog engine. Keep user preset library
  storage above the model and use one source for built-in values.
- Keep analog samples independent of worker capture state. The runtime owns
  the retained trigger record and publishes it in its frame. Keep the SD card's
  SPI behavior in the digital engine and supply sector storage from the host.
  File-backed storage preserves the existing image locking and write behavior.
- Keep matrix algorithms, individual importers, and peripheral protocols as
  modules within their owning packages. Keep the existing desktop executable
  and root benchmark targets usable while their dependencies move.

## Desktop source layout

- `src/workbench/` owns the desktop window, selection, canvas, inspectors,
  and screenshot orchestration. `app.rs` contains egui frame layout and
  `tests.rs` contains editor integration tests.
- `logicraft-session` owns the editable circuit, saved baseline, and history.
  The desktop consumes edit effects to reconcile its views. Stdio MCP can
  open, list, replace, undo, redo, and step a root circuit before constructing
  its optional offscreen presentation.
- `src/render/` owns schematic geometry, component painting, and screenshot
  output. `logicraft-ui` owns reusable controls. `src/widgets/` adapts them to circuit data and workbench actions.
- `src/scope/` owns the scope UI, acquisition state, and presentation of
  decoded events and measurements. `logicraft-trace` owns the data processing
  used by the scope and the runtime history.
- `src/storage/` owns desktop file adapters. `tests/formats/` exercises
  imported circuits through the public crate interfaces. The example browser
  calls the formats crate to discover and open installed examples.

## Crate placement

The trace crate owns digital history and analysis over captured rows and
timestamps. The analog engine retains its numerical sample history. The scope
uses shared measurement functions for both signal types. Installed example discovery belongs in the formats crate
because it needs the same import and reference-resolution rules. Scene layout,
painting, and native window capture share the desktop's egui theme and graphics
context. User preset writes and file-backed SD images stay in desktop storage.

## Macros and constants

Declare persisted enum spellings once. The codec-local `native_choices!` table
generates exhaustive encoding, decoding, and accepted-value diagnostics.
Display labels and UI choice order remain independent of those spellings.
Existing kind IDs use the same single-table approach. Use declarative macros
for repeated declarations whose fields have to agree. Preserve explicit types
and control flow at crate interfaces. The digital inspector generates its enum,
row order, and visibility checks from one declaration. The scope protocol
picker and the installed Digital catalogue also use single declarations.

Name domain and resource limits at their owner. Derive limits from
representations where possible, such as the width of a `u64` signal.
Preserve accepted ranges and defaults during extraction. The canvas owns the
default zoom and fit limits, the scene owns minimap budgets, and the screenshot
module owns native retry and offscreen fallback timing.

## Migration

The extraction is complete. These steps record which responsibilities moved.

1. **Complete.** The circuit crate owns the schematic model, resolved
   subcircuits, persisted settings, bundled preset data, and shared topology.
   The root package re-exports circuit types for existing callers and benchmark
   comparisons. Op-amp and semiconductor evaluation run above the settings API.
2. **Complete.** The formats crate owns recursive references, native JSON,
   and the importers. Its tests cover nested circuits, legacy content, and
   native round trips. Tests that drive circuits through an engine run at the
   integration layer.
3. **Complete.** The digital crate owns all three
   execution kernels, digital device state, and the 6502 integration. An SD
   image factory opens a sector backend on demand. Integration tests retain
   coverage of file locking, sparse storage, and read/write behavior.
   The analog crate owns solver algorithms and numerical samples. The
   formats crate supplies example data for solver tests. The runtime frame
   owns trigger capture metadata.
4. **Complete.** The runtime crate owns scheduling, capture, audio, and
   live terminal I/O. The desktop supplies an SD image factory when mounting
   a file. The runtime's `manual` feature allows deterministic clock stepping
   in desktop tests. Root benchmarks use explicit re-exports.
5. **Complete.** The trace crate owns packed digital capture buffers, protocol decoding,
   shared measurements, and VCD export. The runtime owns the live capture policy
   and the desktop supplies the channel labels and selected range for export.

The following sections record the extraction benchmarks and desktop smoke
tests. The [development guide](development.md#tests-and-benchmarks) lists
the current checks.

## First extraction verification

Two release benchmark rounds on aarch64 macOS with Rust 1.99.0 alternated the
first extraction and the baseline commit `4324ab9`. All digital output checks passed,
and all nine analog RLC cases reported identical waveform errors at the
printed precision. The median change in update time across cases was +1.4%
for digital and +0.7% for analog RLC. The Planned 6502 fixtures were about 7%
slower across the two rounds.

## Full workspace verification

At `65075c9`, the simulation, formats, and runtime libraries built headlessly.
Both engine benchmark targets ran without the desktop package.
On macOS, all 481 workspace tests passed with the installed Digital and
CircuitJS1 corpora enabled. The desktop keyboard tests and the loopback Telnet
smoke test passed. The release executable opened the bundled bridge rectifier,
wrote a 2704 × 1696 screenshot, and exited. The 28 analog example documents
and their declared scope traces matched the pre-migration versions.

The following release comparison ran two alternating rounds on aarch64 macOS
using Rust 1.99.0.

```sh
python3 benches/compare.py --offline --baseline 4324ab9 --candidate 65075c9 --rounds 2
```

| Suite | Cases | Median change in time per update |
| --- | ---: | ---: |
| Application | 10 | −0.8% |
| Digital | 30 | −1.2% |
| Analog solver and snapshots | 20 | −1.4% |
| Analog Newton | 6 | +0.2% |

Planned 6502 took 3.0% less time without tracing and 0.7% less with tracing.
The Planned display case took 7.6% longer per update. The Dirty display case
took 1.8% less time. The archived execution benchmarks also reported identical
waveform errors at their printed precision in 18 RLC and off-grid pulse cases.
The median update time fell 1.7% for RLC and 1.3% for the off-grid pulse suite.
The paced inverting-amplifier worker varied across the two comparison rounds
and four follow-up rounds. Its observed ranges were 114–161 thousand steps/s
before the split and 117–149 thousand steps/s after it.

## Desktop layout and trace verification

At `aa24779`, all 485 workspace tests passed with the installed Digital and
CircuitJS1 corpora. The trace crate also passed its eight tests independently.
GTKWave's `vcd2fst` read the scope's exported capture. The macOS release
executable opened the bridge rectifier in Measure view and wrote a
2704 × 1696 screenshot. Strict workspace Clippy and a desktop build check
with default features disabled passed.

Two alternating release rounds compared `7620e3b` and `aa24779` on arm64
macOS with Rust 1.99.0. The median change in time per update was +0.9% across
10 application cases and +0.6% across 20 analog solver and snapshot cases.
The largest increases were +2.0% for native encoding and for the DC resistor
trace case. The two active paced-worker cases changed by −0.2% and +1.0% in
steps per second.

```sh
python3 benches/compare.py --offline --baseline 7620e3b --candidate aa24779 --suite application --suite analog-speed --rounds 2
```

[Development and benchmarks](development.md) · [Native file format](file-format.md)
