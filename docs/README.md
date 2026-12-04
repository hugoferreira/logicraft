# Logicraft documentation

[Alpha 5 source and release notes](https://github.com/hugoferreira/logicraft/releases/tag/v0.1.0-alpha.5) · [Circuit labs](https://hugosereno.com/logicraft/)

## Use the workbench

| Guide | Covers |
| --- | --- |
| [User guide](user-guide.md) | Schematic editing, solver settings, built-in examples, and importing designs. |
| [Oscilloscope](oscilloscope.md) | Channels, triggering, measurements, serial decoding, and waveform export. |
| [Analog simulation](analog.md) | Integration methods, supported circuit shapes, component behavior, and waveform checks. |
| [Configurable device models](op-amp-models.md) | Op-amp and semiconductor presets, model libraries, and characteristic curves. |
| [Digital component reference](../MECHANICS.md) | Gates, chip packages, peripherals, and 6502 behavior. |
| [MCP server](mcp.md) | Driving the editor from an AI agent: sessions, tools, and their window equivalents. |
| [File format and import coverage](file-format.md) | Native JSON, compatibility, and limitations of Digital, Logisim-evolution, and CircuitJS1 import. |

## Develop and verify

| Reference | Covers |
| --- | --- |
| [Development](development.md) | Build, screenshot, test, lint, and benchmark commands. |
| [Workspace architecture](workspace-architecture.md) | Crate ownership, dependency boundaries, and the extraction record. |
| [Componentization roadmap](componentization-roadmap.md) | Reusable UI controls, schematic planning, and headless document sessions. |
| [Subcircuits](subcircuits.md) | Extraction, editable definitions, instance settings, and execution scope. |
| [Testing](testing.md) | Fixtures, property tests, mathematical oracles, and coverage. |
| [Digital simulation kernels](simulation-kernels.md) | Net resolution, delta timing, and execution strategies. |

## Measurements and design notes

- [Topology and layout commands](mcp-diagram-roadmap.md) records the MCP experiments and acceptance checks.

- [Performance](performance.md) records Alpha 5 solver and application benchmarks, matched baselines, and reproduction commands.
- [CircuitJS1 waveform fidelity](circuitjs-fidelity.md) reproduces the switched RC and RL accuracy comparison.
- [Paused editor profile](editor-performance.md) records native-window CPU and memory measurements.
- [Logisim-evolution 5.1.0 review](logisim-5.1-review.md) records the changes prompted by that release.
- [Proposed subcircuit execution](execute-mode.md) describes the proposed port-level execution contract.
- [Proposed schematic lint rules](diagram-lint.md) catalogues readability problems in generated schematics and the checks that would catch them.

The screenshots illustrate example circuits, captures, and model plots. For
the current commands and controls, use the guides above.
