# File format

Logicraft saves digital and analog circuits as `.logicraft` JSON. Use **File → Open…** for native documents and **File → Import…** for Digital, Logisim-evolution, or CircuitJS1 files. An import opens as an untitled circuit. If the conversion reports omissions, Logicraft shows an import report. Save the untitled circuit to keep a native copy.

- Reader and writer [Formats crate](../crates/logicraft-formats/src/format/mod.rs)
- Format detection and importers [Importer modules](../crates/logicraft-formats/src/import/mod.rs)

## Native format

```json
{
  "format": "logicraft",
  "version": 3,
  "domain": "digital",
  "components": [
    { "kind": "input", "at": [0, 0], "label": "A", "initial": 1 },
    { "kind": "subcircuit", "at": [60, 0], "definition": "Inverter" },
    { "kind": "output", "at": [180, 0], "label": "Y" }
  ],
  "wires": [
    [0, 0, 60, 0],
    [120, 0, 180, 0]
  ],
  "definitions": {
    "Inverter": {
      "symbol": { "layout": "default", "width": 3 },
      "components": [
        { "kind": "input", "at": [0, 0], "label": "A" },
        { "kind": "not", "at": [40, 0] },
        { "kind": "output", "at": [120, 0], "label": "Y" }
      ],
      "wires": [[0, 0, 40, 0], [80, 0, 120, 0]]
    }
  }
}
```

### Document

The top-level object requires `format`, `version`, and `domain`. The reader
defaults omitted `symbol`, `components`, `wires`, and `definitions`. Definitions
inherit the document version and default to the digital domain when omitted.

| Member | Meaning |
| --- | --- |
| `format` | Always `"logicraft"`. |
| `version` | Schema version. Documents with a multiplexer, demultiplexer, or decoder use `5`. Documents with explicit subcircuit pins or parameters, or with a retained subcircuit library, use `4` when they have no such parts. Other documents are written as `3`. Versions `1` through `5` are read. |
| `domain` | `"digital"` or `"analog"`. Each circuit uses one simulation domain. Mixed-signal circuits are not supported. |
| `simulation` | Analog only. Stores `stepNs` (1 to 10,000,000 ns, default 5,000 ns) and `integration` (`"trapezoidal"`, `"backwardEuler"`, or `"exactRcRl"` for **Hybrid**). Digital execution kernel selection is a session setting. |
| `symbol` | How the circuit is drawn as a subcircuit: `generic`, `layout` (`default`, `simple`, `dil`, `custom`), `width`, `pinCount`, `pinSpacing`, and `pins` (label → offset) for the custom layout. |
| `components` | Array of component objects. The writer emits one object per line. |
| `wires` | Array of `[x1, y1, x2, y2]` segments. A wire connects only at its two ends, to a pin at the same point or to another wire that ends there. The writer emits one segment per line. |
| `definitions` | Embedded subcircuits by name. Each has `symbol`, `components` and `wires`. Definitions refer to each other by name. |
| `subcircuits` | Optional list of definition names kept in the document library even when no instances are placed. |

### Components

A component stores `kind`, `at`, and the properties that differ from the defaults of its kind. A default component is `{ "kind": "and", "at": [0, 0] }`.

- `kind` is the lower-camel-case name of the component, such as `jkFlipFlop`, `sevenSegment` or `analog.resistor`.
- Coordinates are integers within ±10,000,000. The editor snaps to a 20-unit grid. The format also accepts off-grid positions.
- A subcircuit has exactly one of `builtin` (a 74xx chip number), `definition` (a name in `definitions`) or `file` (a path to a native circuit, resolved against the referring file if relative).
- With `symbol.explicitPorts` enabled, inputs, outputs, and clocks marked with a positive `portId` are the public pins. Older definitions infer pins from their labeled inputs, outputs, and clocks. A named constant with a positive `parameterId` exposes its value as a setting. A subcircuit instance can store a `parameters` object mapping those IDs to width-checked unsigned values.
- A multi-throw analog switch stores its contact count as `throws` when it is not 2.
- An analog logic gate stores its input count as `inputs` when it is not 2.
- An analog counter stores its output count as `bits` when it is not 4, `directionPin` and `inhibitPin` when it shows those pins, and `decoded` when it raises one output per count.
- An analog relay stores `poles` when it has more than one and `operation` (`onDelay`, `offDelay` or `latching`) when it is not standard. A converter or register stores `bits` when it is not 4, a register `resetPin` and `setPin`, and a multiplexer `selectBits` when it is not 2 and `demultiplexer`. A MOSFET stores `bodyPin` and a thyristor `bidirectional` when set.
- Tunnels are valid in analog circuits.
- An analog part stores where its caption is drawn as `caption` (`above`, `below`, `left`, `right` or `hidden`) when it is not `automatic`, and `captionValue: false` when the caption omits the value or reading.
- An analog flip-flop stores the number of asynchronous control pins it shows as `controls` when it is not 0.
- A configurable op-amp with settings beyond the Ideal default stores its
  effective settings in `opAmp`. Model encoding
  `version` 1 records the source preset ID (1 for Ideal, 2 for Generic), its
  `revision`, the `custom` flag and an `effects` bitmask for finite gain,
  output swing, current limiting, input common-mode range, small-signal
  bandwidth and slew-rate limiting in that order.
  The `values` array contains
  gain in V/V, high and low headroom in V, and source and sink limits in A.
  `commonModeHeadroom` stores the high and low input headroom in V when the
  effect is enabled or either value differs from its 2 V default.
  `dynamics` stores the unity-gain bandwidth in Hz and then positive and
  negative slew rates in V/µs. It is present if either dynamic effect is
  enabled or a value differs from the defaults of 1 MHz and 0.5 V/µs.
  Values are saved even when an effect is disabled. A reader rejects invalid
  model values or unsupported model encodings and preserves unknown preset IDs.
- A configurable diode, BJT, or MOSFET with nondefault settings stores a
  `semiconductor` model object. Encoding `version` 1 records the source
  preset ID, revision, enabled-effect bitmask, custom flag, polarity and
  effective parameter values in the family's codec order. The part kind
  selects the family. A missing model object selects that family's Generic
  preset. The reader validates the complete payload before applying it
  and supplies the original behavior for earlier semiconductor payloads
  that omit appended fit parameters.
- A seven-segment display can put its packed input on one edge with `segmentBus` set to `left`, `right`, `top`, or `bottom`. `decimalPoint: false` removes the eighth bit. `segmentsActiveLow: true` selects active-low inputs when the common pin is disabled.
- A DIP switch bank with `rememberSwitches: true` writes its current positions as `initial` when saved.
- Memory contents (`rom`, `ram`) are comma-separated hexadecimal words with `count*word` runs.
- `programMemory` on a ROM marks the target of a Digital test case's `program(...)` directive.
- Integers above 2⁵³ − 1 are written as `"0x…"` strings, because other JSON tools read numbers as doubles. Both forms are accepted.
- An SD card image is a path, relative to the file when the image is in the same folder tree.

### Reading rules

| Input | Result |
| --- | --- |
| Unknown member or component kind | Error naming the member and component. |
| Wrong value type or unknown value for a strict enumeration | Error. For symbol layouts, known spellings are case-insensitive and other names are preserved as unsupported layouts. |
| Out-of-range value for a clamped property, such as bus width or `stepNs` | Clamped into the property range. Invalid coordinates and model parameters are rejected. |
| Subcircuit that is missing, cyclic or invalid | The component stays, marked unsupported, and keeps its reference when saved. |
| File over 64 MiB, or not UTF-8 | Error. |
| Nesting deeper than 32 subcircuits | Error on the component. |

Saving writes a temporary file in the target folder, syncs it, and renames it over the target. File-based loading resolves external modules relative to the circuit file. In-memory `decode` has no referring directory.

[Native reader](../crates/logicraft-formats/src/format/read.rs) · [Writer](../crates/logicraft-formats/src/format/write.rs) · [Path rules](../crates/logicraft-formats/src/format/paths.rs)

### Compatibility

`tests/fixtures/format/defaults-v1.jsonl` lists every property of every kind at its default. The test `defaults_and_kind_identifiers_match_the_pinned_schema` in `crates/logicraft-formats/src/format/tests.rs` compares it with the current build:

- A changed default, a renamed or removed kind, or a renamed or removed property fails. Omitted properties mean "default", so each of these changes the meaning of existing files and needs a `version` bump with a migration.
- For a new kind or property, extend the fixture with `LOGICRAFT_UPDATE_FIXTURES=1 cargo test -p logicraft-formats defaults_and_kind_identifiers_match_the_pinned_schema`.

Version 5 places the select pin of a multiplexer, demultiplexer, or decoder one grid interval below the last channel, outside the body, or one above the first channel when `flipSelector` is set. Earlier versions placed it inside the body, at the position Digital uses. When an earlier document is read, a wire that reached the old position through the new one is cut back to the new one, and anything else attached at the old position gets a wire between the two. A multiplexer or demultiplexer with more than two channels and an unflipped selector keeps its position. Imports from Digital get the same treatment. [Decoder](screenshots/selector-pin/2-to-4-decoder.png) · [Signal router](screenshots/selector-pin/signal-router.png) · [Bit selector](screenshots/selector-pin/bit-selector.png)

Version 3 connects wires only at their ends in both domains. In versions 1 and 2, an analog circuit also connected a pin or a wire end that lay anywhere along a wire. When such an analog document is read, each wire is split at those points, so the same nets stay connected. Digital documents always connected at wire ends only and are read unchanged. Imports from CircuitJS1 and analog circuits in Digital's encoding get the same split.

Version 2 places an inverted input in the same column as the other inputs of its component; version 1 placed it one grid interval (20 units) further out. When a version 1 document is read, each such input that had a wire or another pin at its old position gets a wire from there to its new position. Imports from Digital get the same wire.

Spellings written by earlier builds of version 1 are still read: `"element": "DriverInvSel"` on a driver (now `selectActiveLow`) and upper-case layout names in a subcircuit's `symbol`.

## Importers

Detection uses a leading `{` for native JSON and a leading `$ ` options line
for CircuitJS1 text. XML roots `circuit`, `fsm`, and `project` select Digital
circuits, Digital state machines, and Logisim-evolution respectively. The
`cir` root selects CircuitJS1 so the importer can report that it requires
text. For other non-XML input, detection falls back to the `.logicraft`,
`.dig`, `.fsm`, and `.circ` extensions. [Format detection](../crates/logicraft-formats/src/import/mod.rs)

### Digital (`.dig`, `.fsm`)

- Reads the version-1 and version-2 XML structure. [MECHANICS.md](../MECHANICS.md) lists the component rules.
- Referenced `.dig` files, including those of a Digital installation, become embedded definitions.
- An import looks for its dependencies beside the source and within the source library first. For a standalone copy, unresolved chip filenames are also looked up in Digital's `lib` folder using `DIGITAL_EXAMPLES` or the default macOS installation.
- Test-case vectors are kept as `testData`. A ROM marked `isProgramMemory` retains that flag as `programMemory`.
- Clock frequencies above Digital's 500 kHz pacing threshold import in
  maximum-speed mode. A native clock can be set to a paced frequency up to
  10 MHz. [Clock controls](user-guide.md#configure-simulation)
- Unsupported properties and custom symbol drawings are reported. The importer keeps custom pin positions and can retain unknown components as inert placeholders.
- Circuits that earlier Logicraft versions saved in this encoding, digital or analog, are read by the same importer.

### Logisim-evolution (`.circ`)

- The main circuit is imported. Circuits it uses become embedded definitions.
- Covered: pins, clocks, constants, tunnels, pull resistors, power, ground, probes, text, LEDs, buttons, seven-segment displays with separate or packed inputs, AND/OR/NAND/NOR/XOR/XNOR gates with negated inputs, NOT gates, buffers, D, T, J-K and S-R flip-flops, and subcircuits with the current, classic or custom symbol.
- Coordinates scale from the 10-unit grid by 2. Pin locations follow Logisim-evolution's sources. A component whose native pins differ is aligned on one pin; each other connected pin is joined by a wire, or by a pair of tunnels named `import N` where a wire would touch another net.
- Unconnected gate inputs are removed, as Logisim ignores them. Unconnected preset and reset inputs are tied low.
- Reported: every other component (splitters, plexers, arithmetic, registers, memories), level-triggered flip-flops, exclusive-or gates with more than two inputs in "exactly one" mode, and clocks inside subcircuits.
- A nonempty `source` version below 2.8 is rejected with a prompt to resave the project in Logisim-evolution. [Importer](../crates/logicraft-formats/src/import/logisim.rs)

### CircuitJS1 (text export)

| Family | Imported elements |
| --- | --- |
| Wiring and passives | Wires, grounds, resistors, capacitors, inductors, potentiometers, memristors, spark gaps, lamps, transformers, and transmission lines. |
| Sources | DC, AC, square, triangle and sawtooth sources and rails. Pulse for two-terminal sources. Noise rails, adjustable rails, sweeps, current sources, and antennas. |
| Switches and relays | On/off switches, switches with 2 to 10 throws or a centre-off position, voltage-controlled SPST and SPDT, and single-pole relays. |
| Semiconductors and amplifiers | Diodes, Zener and tunnel diodes, varactors, LEDs with current or legacy models, BJTs, MOSFETs, JFETs, unijunction transistors, op-amps, transconductance amplifiers, current conveyors with gain 1 or −1, and Schmitt triggers. |
| Logic and timing | Logic inputs with two or three levels, logic outputs, inverters, AND, NAND, OR, NOR and XOR with 2 to 8 inputs and optional Schmitt inputs, D and JK flip-flops, binary counters with 2 to 10 bits, ring counters with 2 to 10 outputs, ADCs and DACs with 2 to 8 bits, voltage-controlled oscillators, and 555 timers. |
| Instrumentation and labels | Ammeters, audio outputs, output indicators, probes, and text. |

- A triangle or sawtooth rail becomes a two-terminal source with a ground at the rail's far end. A lamp starts cold and a memristor starts with no doped width.
- Logic elements import as [analog logic parts](analog.md#logic-gates) with the Ideal family. A gate keeps its high voltage and starting output level. A logic output becomes a voltage probe.
- Coordinates scale from the 16-unit grid by 1.25. Long component spans are shortened to native symbols and the remainder becomes wire.
- The [bundled analog examples](../crates/logicraft-formats/examples/analog/README.md) document their CircuitJS1 sources.
- A 555 timer without a reset pin has its reset tied to Vcc, and one without a ground pin gets a ground symbol.
- An audio output becomes a [speaker](analog.md#speaker) that plays while the circuit runs. Its recording length and sample rate are dropped.
- Dropped with a report: inductor saturation current, a memristor's starting state, a counter's stored count, a logic output's pull-down, and named diode, LED and transistor models other than the defaults.
- A relay keeps its coil and contact values and starts released. Its off resistance has no counterpart. A relay coil and the relay contacts that share its label become one relay with up to four poles.
- Imported through existing parts: a Darlington pair, triode, tapped transformer and crossover switch map directly. A diac becomes a spark gap, with a report that its junction drop is omitted. An external voltage becomes an adjustable rail at 0 V with the same name. A labelled node becomes a tunnel. A ring counter becomes a counter with one output per count. A register or latch becomes a register, and a multiplexer or demultiplexer the multiplexer. A T flip-flop becomes a D flip-flop that toggles. An SCR and a triac become the thyristor.
- Imported as several parts: an LED array becomes one LED per cell with row and column wires. A seven-segment display with LED segments becomes one LED per segment. A numeric display, or a seven-segment display with logic inputs, becomes one labelled probe per input, with a report.
- Side terminals of transistors, MOSFETs and op-amps follow CircuitJS1's mirroring for elements drawn leftward or upward.
- Logicraft reports gates with more than 8 inputs, relays with more than four poles, flipped chips, registers with enable pins, [expression-controlled sources](analog.md#future-work-expression-sources), phase comparators, custom logic and other unsupported element types. Named diode models are reported and replaced by the default diode. To measure coverage of a local CircuitJS1 example set, run the importer test with `CIRCUITJS_EXAMPLES` pointing to its folder and `LOGICRAFT_IMPORT_AUDIT=1`. [Coverage test](../tests/formats/import/circuitjs.rs)
- XML exports (`<cir>`) are rejected.

#### CircuitJS1 elements that are not imported

These cases are reported as unsupported. The counts come from a historical run on 337 installed CircuitJS1 example circuits. [Importer](../crates/logicraft-formats/src/import/circuitjs.rs)

| Element | Type | Files | What it would need |
| --- | --- | ---: | --- |
| Voltage-controlled voltage and current sources with an expression | 212, 213 | 4 | [Expression sources](analog.md#future-work-expression-sources) |
| Phase comparator | 161 | 1 | An output that drives high, drives low or floats. Logic outputs here always drive. |
| Custom logic chip | 208 | 1 | A truth-table part with user-defined pins. The `!` lines that define the tables are skipped. |
| Three-phase motor | 427 | 1 | A motor model. Logicraft has no electromechanical parts besides the relay. |
| Motor protection switch, and relay contacts that name it | 428, 426 | 1 | A three-pole thermal switch. A relay contact whose label matches no relay coil is reported. |
| Current conveyor drawn flipped | 179 | 1 | The mirrored pin layouts of CircuitJS1 chips. Flipped flip-flops, counters, converters, registers, multiplexers and timers are reported the same way. |
| Register with input or output enable pins | 168 | 0 | Outputs that can float |
| Multiplexer with an inverted output, strobe or bus pins, demultiplexer with inverted outputs or bus pins | 184, 185 | 0 | More pins on the multiplexer |
| Displays with 14 or 16 segments or a colon | 157 | 0 | A display part |
| Latching relay with separate set and reset coils | 425 | 0 | A second coil on the relay |

Elements that import with a reported difference:

| Element | Difference |
| --- | --- |
| Diac | Becomes a spark gap. The 0.6 V junction drop in each direction is omitted. |
| Numeric display, seven-segment display with logic inputs | Becomes one labelled voltage probe per input. No digit is drawn. |
| Counter, ring counter | Starts at zero. A stored count is dropped. |
| Inductor | The saturation current is dropped. |
| Memristor | Starts with no doped width. |
| Logic output | The optional 1 MΩ pull-down is dropped. |
| Diode, LED or transistor with a named model | Uses the default model. Model definition lines are skipped. |
| Register with reset and set pins and an inverted reset | The set pin becomes active low as well. |

## Editing imported circuits

An imported circuit starts unmodified. Closing it without saving leaves the
source file intact. Logicraft saves conversions in its native format and
does not export to Digital, Logisim-evolution, or CircuitJS1.

**Open a copy** on an embedded subcircuit opens an untitled, editable
copy of the definition. The parent circuit retains its embedded definition.
Use **Edit definition** to apply changes to the shared embedded definition.
