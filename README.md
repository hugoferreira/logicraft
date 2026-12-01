# Logicraft

Logicraft is a desktop schematic editor and simulator for digital logic and
analog circuits. Build a circuit from gates, run firmware on a MOS 6502, or
measure how a filter responds to a changing input. Digital and analog
schematics share the editor, Inspector, and scope. Each circuit runs in
one simulation domain.

> **Public alpha.** Expect gaps in import and component coverage, and changes
> to the UI and file format. Keep the original files when converting a design.

[Download Alpha 5 source](https://github.com/hugoferreira/logicraft/releases/tag/v0.1.0-alpha.5) · [Circuit labs](https://hugosereno.com/logicraft/)

> **AI development disclosure.** I use AI coding agents to develop Logicraft. I respect anyone who chooses to avoid software developed this way, and I want you to know how Logicraft was built before you decide whether to use it.

[![Half-adder in the Logicraft workbench, with input A high, Sum high, and the XOR Inspector showing its live pin values](docs/screenshots/half-adder.png)](docs/screenshots/half-adder.png)

## Try it

From the repository root, run with stable Rust. The desktop build was verified
with Rust 1.99.0. On Linux, install the [ALSA development files](docs/development.md)
before building.

```sh
cargo run --release --locked
```

The app opens a half-adder. Click inputs **A** and **B** to change **Sum** and
**Carry**. Press **F9** for the truth table, **F6** for the scope, or **Space**
to pause and resume.

| Try this | Open it from **File → Browse examples** |
| --- | --- |
| Watch firmware increment the byte at `$0200` in RAM | **Digital → Processors → MOS 6502 with RAM and ROM** |
| Type into a simulated serial terminal | **Digital → Displays → UART keyboard and terminal** |
| Compare an RC filter’s input and output voltages | **Analog → RC filter with live scope** |

The [VGA ghosting example](examples/vga-crt-ghosting.logicraft) shows how cable
reflections reach the analog CRT input. [Physical wires and termination](docs/analog.md#physical-wire-and-cable)

Use **File → Import…** for supported Digital circuits and state machines
(`.dig`, `.fsm`), Logisim-evolution projects (`.circ`), and CircuitJS1 text
exports. Review import diagnostics and check the converted circuit before
saving it as a `.logicraft` file. [Import coverage](docs/file-format.md#importers)

Desktop validation focuses on Apple silicon macOS. CI is configured to run
the workspace tests on macOS, Linux, and Windows. [CI workflow](.github/workflows/ci.yml)

## Build circuits with an AI agent

AI agents can drive the editor through the Model Context Protocol (MCP), with
or without a window. This time-lapse follows a recorded run in which an agent
builds, checks, and simulates a 4-bit adder/subtractor. [MCP setup and tools](docs/mcp.md)

[![Time-lapse of an agent placing gates, routing wires, and simulating 3 − 5 = −2 in Logicraft](shots/agent-builds-adder-subtractor.gif)](shots/agent-builds-adder-subtractor.gif)

## Inspect a running circuit

The scope supports edge triggers, cursors, measurements, and CSV export.
Digital captures also support VCD export and decoding for UART, I²C, and SPI.
[Oscilloscope guide](docs/oscilloscope.md)

| MOS 6502 system | RC low-pass filter |
| --- | --- |
| [![MOS 6502 connected to firmware ROM and RAM, with live bus values in the Inspector](docs/screenshots/mos-6502.png)](docs/screenshots/mos-6502.png) | [![RC low-pass schematic and analog scope showing a smaller, phase-shifted output and the measurement panel](docs/screenshots/rc-filter.png)](docs/screenshots/rc-filter.png) |
| The Inspector shows the address and data bus values and opens the instruction trace. | The scope measures the input and output at the two ends of R1. |

### Configurable device models

The Inspector exposes presets and per-device effects for op-amps, diodes,
BJTs, and MOSFETs. Examples include junction capacitance and charge storage
for the **1N4148**, gain roll-off and saturation recovery for the **2N3904**,
and gate charge and body-diode recovery for the **IRLZ44N**. Characteristic
plots can overlay typical datasheet points when the fixture conditions match.
[Device models, fit results, and Inspector screenshots](docs/op-amp-models.md#implemented-preset-fits)

## Waveform fidelity at the same timestep

These two ideal circuits have monotonic analytical responses. At a **5 µs timestep**, CircuitJS1 introduced ringing in both. Logicraft Hybrid matched both analytical waveforms within **1 pV** at the same sample times.

| Circuit | Analytical voltage | CircuitJS1 at 5 µs | Logicraft Hybrid at 5 µs |
| --- | --- | --- | --- |
| RC charging | Rises toward 5 V | Overshoots to **5.612 V** | Rises toward 5 V |
| RL step | Decays from 5 V toward 0 V | Dips to **−0.612 V** | Decays toward 0 V |

[![RC and RL step responses showing CircuitJS1 ringing and Logicraft Hybrid matching the analytical curves](docs/screenshots/circuitjs-ringing.png)](docs/circuitjs-fidelity.md)

Logicraft’s Trapezoidal mode reproduced the ringing. Reducing CircuitJS1’s timestep to **0.1 µs** removed it. [Circuit files, peak errors, and replay commands](docs/circuitjs-fidelity.md)

## Solver benchmarks

Choose **Solver → Integration method → Hybrid** for closed-form integration
and reduced nonlinear solves on eligible analog circuits. Hybrid checks its
solutions and uses numerical solving when the circuit or step requires it.
Digital circuits use **Changed signals** by default. **Combinational plan**
also evaluates eligible gate regions in dependency order.
[Analog solver](docs/analog.md#hybrid-nonlinear-solving) ·
[Digital kernels](docs/simulation-kernels.md)

The table reports Alpha 5 headless measurements at revision `658eea2`. Each
pair used the same circuit and timestep. Peak voltage error is measured
against the fixture’s analytical or independent numerical reference.

| Analog benchmark | Trapezoidal | Hybrid | Speedup | Peak voltage error, Trapezoidal → Hybrid |
| --- | ---: | ---: | ---: | ---: |
| Spark-gap switching circuit | 766 µs/step | 4.30 µs/step | **178.2×** | 3.26 V → 0.88 pV |
| Varactor under AC drive | 1,968 µs/step | 11.13 µs/step | **176.8×** | 1.35 nV → 0.80 pV |
| First-order RC response | 10.45 µs/step | 2.48 µs/step | **4.21×** | 1.40 V → 2.36 pV |

In Alpha 5’s digital kernel measurements, the gate-level **Crazy Small CPU**
boot took **326 ns per settled edge** with Changed signals, down from
414 ns at the bit-plane merge. The unpaced background worker rose from
**1.14 to 1.45 MHz**. The **Dadda multiplier** with both operands changing
went from **4.817 to 0.631 µs per update** under Combinational plan. Each CPU
boot replay checked the terminal output and each Dadda update checked the
product. [Performance data and replay commands](docs/performance.md)

Against the published Alpha 4 build on the Digital v0.31 CPU fixture,
the Alpha 5 boot replay went from **1,075 to 322 ns per edge**.
[Release comparison](docs/performance.md#alpha-5-versus-alpha-4)

## Documentation

- [User guide](docs/user-guide.md) for editing, examples, and imports.
- [Digital component reference](MECHANICS.md) for gates, buses, processors, and peripherals.
- [Documentation index](docs/README.md) for the file format, solver references, performance records, and development guides.
- [Contributing guide](CONTRIBUTING.md) for reporting issues, running checks, and opening pull requests.

## License and attribution

Logicraft’s original code is licensed under MIT. Bundled third-party material retains its upstream terms. The linked desktop application is subject to GPL distribution terms. [MIT license](LICENSE) · [Binary distribution](docs/development.md#binary-distribution)

- Digital component behavior follows Digital by Helmut Neemann. [Component reference and source mapping](MECHANICS.md)
- The analog solver follows CircuitJS1 by Paul Falstad, Iain Sharp, and contributors. The adapted analog examples and their upstream circuit fixtures are licensed under GPL-2.0-or-later. [Example provenance](crates/logicraft-formats/examples/analog/README.md) · [GPL v2 text](crates/logicraft-formats/examples/analog/COPYING.txt)
- Pin geometry in the Logisim importer follows the Logisim-evolution sources. [Import coverage](docs/file-format.md#logisim-evolution-circ)
- The MOS 6502 component uses the GPL-2.0-or-later `emu198x-mos-6502` core. [6502 implementation notes](MECHANICS.md#mos-6502)
