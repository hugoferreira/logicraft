# Testing Logicraft

`cargo test --workspace --locked` runs the test suite. An offline run can add `--offline` when the lockfile’s dependencies are cached. The crate-local tests own
implementation contracts. The `core` integration target covers topology,
signals, state, chip packages, catalogues, and memory and CPU behavior. The
`formats` integration target exercises documents through the public importer,
codec, and simulator APIs. Its `import/`, `native.rs`, and `corpus/` groups
cover format-specific contracts, native compatibility, and fixture collections.
Desktop canvas, inspector, and scope tests drive egui input and observed output.

| Check | Command |
| --- | --- |
| Digital core integration | `cargo test --locked --test core` |
| Native format and importer integration | `cargo test --locked --test formats` |
| A headless crate | `cargo test --locked -p logicraft-analog` |
| Desktop package | `cargo test --locked -p logic-workbench --lib` |
| MCP tools and window transport | `cargo test --locked -p logic-workbench --lib mcp::` |
| MCP server over stdio | `cargo test --locked --test mcp` |

[Optional external corpora](development.md#tests-and-benchmarks) ·
[Kernel property sources](../crates/logicraft-digital/tests/kernel_properties.rs) ·
[Analog property sources](../crates/logicraft-analog/src/analog/kernel_properties.rs)

The installed Digital corpus includes a 1,458-edge Crazy Small CPU boot
and a Dadda multiplier. The CPU test compares observable nets after each
edge in all three kernels and checks the terminal result. The multiplier
test checks splitter lanes and kernel changes. [Performance fixtures](performance.md#digital-kernel-changes-since-the-bit-plane-merge)

```sh
DIGITAL_EXAMPLES=/Applications/Digital/examples cargo test --locked --test formats corpus::catalog
```

## Cases, fixtures, and properties

- Use ordinary tests for a single scenario that reads naturally as a sequence.
  Use `rstest` named cases for independent input and expectation rows and
  fixtures for consistent setup. Each kernel and damaged document seed can be
  selected by its name in Cargo's test runner. [rstest](https://docs.rs/rstest/)
- Reuse byte-for-byte inputs under `tests/fixtures/` and keep their provenance
  with the corpus. Use `logicraft-test-support` for synthetic circuit fixtures
  shared across packages. Its `TestFiles` fixture owns the temporary tree and
  removes it on drop. Desktop tests use a fresh egui context and workbench for
  each case. Avoid shared mutable state so case ordering is irrelevant.
- Use `proptest` when a specification can be stated over a family of inputs.
  A queue models chronological trace retention, an array models clocked RAM,
  graph reachability models net joins, and the closed-form RC solution gives
  expected voltages and currents. The property oracle should be readable and
  independent of the production algorithm. [Proptest](https://docs.rs/proptest/)
- Keep fixed compatibility examples and edge cases alongside properties. The
  codec tests pin the wire format at the JSON integer precision boundary. The
  VCD cases check floating and partially driven lanes. The optional
  `GTK_WAVE_VCD_READER` check also sends a real capture through GTKWave.

```sh
cargo test --locked --test core splitter_reports_why
cargo test --locked --test formats damaged_documents_never_panic
PROPTEST_RNG_SEED=9001 PROPTEST_CASES=2048 \
  cargo test --locked -p logicraft-digital block_ram_matches_a_read_before_write_memory_model
```

Proptest shrinks failing inputs and prints the reproduced case. Keep a saved
regression seed when it reproduces a defect. Add a named fixed case when it can
express the failure more clearly.

## MCP server

The [MCP tools](mcp.md) are tested at three levels. None needs a display.

| Level | Location | Checks |
| --- | --- | --- |
| Tool calls on a workbench | [`src/workbench/mcp/tests/`](../src/workbench/mcp/tests/mod.rs) | Scenarios, properties, agreement with window actions, and agreement between the schemas, sources, and guide. |
| Window transport | [`src/mcp/tests.rs`](../src/mcp/tests.rs) | A thread plays the interface thread while an HTTP client calls the endpoint. Covers the bearer token, forwarding, the reply timeout, and shutdown. |
| Built application | [`tests/mcp/main.rs`](../tests/mcp/main.rs) | Spawns `logic-workbench --mcp` and speaks JSON-RPC over its pipes, with the real simulation worker. |

- `hostile_arguments_return_a_result_and_leave_a_drawable_document` generates each call from its tool's schema. Most values are plausible, so the call reaches the tool's work, and the others are arbitrary JSON. A panic fails the property. `generated_calls_complete_every_tool_that_needs_no_file_or_device` keeps the generator honest: each tool has to complete at least once.
- `edits_take_one_history_step_each_and_undo_exactly` applies random edits, then checks that undo returns the opened circuit and redo the edited one.
- The equivalence cases perform one action through the canvas and through a tool on two workbenches and compare the circuits and history depth.
- `every_bundled_example_survives_reading_and_writing_back_through_the_tools` round-trips each example through `get_circuit`, `replace_circuit`, and `update_component`.
- `the_guide_lists_exactly_the_served_tools` and `every_declared_argument_is_read_by_a_tool` fail when the guide, a schema, and the sources disagree.
- `scope_read` decodes an I²C write and a repeated-start register read, checks that the MOSI and MISO bytes of an SD-card command share the same sample spans, and exercises SPI edge selection, bit order, and chip-select gating through the tools.
- The two workbench properties run 96 cases by default because each case opens a workbench and draws a frame. `PROPTEST_CASES` overrides the count.
- The screenshot cases of the stdio target need a graphics adapter. Set `LOGICRAFT_TEST_GPU=1` to check PNG size and the caption during a subcircuit definition edit.

```sh
PROPTEST_CASES=2048 cargo test --locked -p logic-workbench --lib mcp::tests::properties
LOGICRAFT_TEST_GPU=1 cargo test --locked --test mcp
```

Five defects were planted one at a time to check the suite. Each failed at least one test.

| Planted defect | Failing check |
| --- | --- |
| Index lists accepted without a bounds check | Hostile-argument property |
| `remove_items` recorded as two edits | History property and the region delete case |
| Default wire bend swapped | Three wire tool equivalence cases |
| Readings taken without waiting for the simulation worker | Two stdio cases |
| Window replies without the selection | Window transport case |

Not covered by automated tests: a call against a real window, and the installed Digital and CircuitJS1 libraries through the tools. The stdio target has run on macOS only.

Whether a model can complete tasks with the tools is measured by the [agent evaluations](../evals/README.md). They start model sessions, so they run on demand and not in `cargo test`. Their graders are checked without a model by `python3 evals/run.py --self-check`.

## Mathematical kernel properties

- Digital tests compose scalar truth tables into generated acyclic bus
  circuits and check each intermediate output after input updates. They also
  check signed quotient and remainder laws and double-width multiplication
  on FullScan, Dirty, and Planned.
- Analog tests compare the Hybrid solver to the underdamped series RLC step
  response and check the discrete poles of Backward Euler and Trapezoidal on
  RC circuits. Matrix tests use manufactured solutions to check pivoting,
  row scaling, reused factors, residual certification, and singular rejection.
  They exercise portable and sparse factors, and Accelerate on macOS.

```sh
PROPTEST_RNG_SEED=9001 PROPTEST_CASES=2048 cargo test --locked -p logicraft-digital --test kernel_properties
PROPTEST_RNG_SEED=9001 PROPTEST_CASES=2048 cargo test --locked -p logicraft-analog kernel_properties
PROPTEST_RNG_SEED=9001 PROPTEST_CASES=2048 cargo test --locked -p logicraft-analog matrix::properties
```

## Coverage

Use LLVM source coverage with the tools that match `rustc`. Run before and
after with the same toolchain, features, corpus settings, and filters. Review
uncovered lines in the area under test and pair coverage changes with the
behavior each assertion proves. [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov)

```sh
cargo llvm-cov --workspace --locked \
  --ignore-filename-regex '(^|/)(tests|logicraft-test-support)/|tests\.rs$'
```

### Test-suite overhaul checkpoint

The test runner grew from 485 to 554 cases between `ebb12ee` and `92bbbb4`,
including cases that previously ran inside a single test. Both runs used
Rust 1.99.0 on arm64 macOS with the installed Digital and CircuitJS1 corpora
and GTKWave enabled. Matching LLVM tools measured the same 42,055 instrumented
production lines, excluding test files and inline test modules.

| Scope | Before | After | Additional lines exercised |
| --- | ---: | ---: | ---: |
| Workspace | 85.34% | 85.41% | 29 |
| Trace | 93.61% | 96.58% | 13 |
| Circuit | 93.21% | 93.36% | 8 |
| Formats | 90.71% | 90.83% | 6 |

In a temporary snapshot, four injected defects each produced a shrunk
counterexample. The properties caught selection of the wrong net representative,
reversal of trace timestamp clamping, RAM returning newly written data on the
same clock edge, and a trigger retaining one extra sample.
