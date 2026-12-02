# Circuit mechanics

This reference compares Logicraft's circuit behavior with Digital build `5e3e6e4`. The Digital references point to decompiled Java methods. Each address identifies the start of the method's bytecode in its uncompressed `.class` file. PC offsets are relative to that start. [Logicraft digital kernels](docs/simulation-kernels.md)

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Schematic grid and standard pin spacing | `GenericShape.createPins private PC 0x0074 (class code starts at 0x1ada); CircuitComponent.raster PC 0x0009–0x0023 (class code starts at 0xd670)` | The grid and pin rows use increments of 20 drawing units. |
| Regular gate output column | `GenericShape.createPins public PC 0x000c (class code starts at 0x1a2c)` | Standard gates have three intervals between their input and output columns. The wide setting adds one. |
| Wide gate output column | `GenericShape.createPins public PC 0x0008 (class code starts at 0x1a2c)` | A wide gate uses four intervals before any output inversion offset. |
| Inverted fan-in output extension | `GenericShape.createPins private PC 0x00af–0x00b6 (class code starts at 0x1ada)` | Inverted fan-in gates extend their output by one grid interval. |
| Even gate center gap | `GenericShape.createPins private PC 0x003a–0x0045 (class code starts at 0x1ada)` | Even-input gates leave one extra interval between the middle inputs. |
| NOT output distance | `IEEENotShape.getPins PC 0x0035–0x003f (class code starts at 0xaf1)` | The ordinary NOT pin is 40 units from its input. A wide NOT extends another 20. |
| Default signal width | `Keys.<clinit> PC 0x0004–0x000d (class code starts at 0x4936)` | New components normally use single-bit signals. |
| Minimum bus width | `Key$KeyBits.<init> PC 0x0007–0x0008 (class code starts at 0x2c8)` | The minimum supported width is one bit. |
| Maximum bus width | `Key$KeyBits.<init> PC 0x000d–0x000f (class code starts at 0x2c8)` | The maximum is 64 bits. Results are masked to the configured width. |
| Default gate input count | `Keys.<clinit> PC 0x0036–0x0059 (class code starts at 0x4936)` | Fan-in gates start with two inputs. |
| Minimum gate input count | `Keys.<clinit> PC 0x0055–0x0059 (class code starts at 0x4936)` | The evaluator supports gates with two or more inputs. |
| AND calculation | `And.calculate PC 0x0000–0x002c (class code starts at 0x7c8)` | AND reduces the inputs bitwise, starting with all bits set. |
| OR calculation | `Or.calculate PC 0x0000 and 0x0024 (class code starts at 0x7bc)` | OR reduces the inputs bitwise, starting from zero. |
| XOR calculation | `XOr.calculate PC 0x0000–0x002a (class code starts at 0x7bf)` | XOR reduces the inputs bitwise, starting from zero. |
| Inverted gate result | `Not.writeOutputs PC 0x0008–0x000c (class code starts at 0xb75); NAnd.calculate PC 0x0005–0x0008 (class code starts at 0x502); NOr.calculate PC 0x0005–0x0008 (class code starts at 0x4fe); XNOr.calculate PC 0x0005–0x0008 (class code starts at 0x502)` | NOT complements its input. NAND, NOR and XNOR complement the corresponding gate result. |
| Default constant | `Keys.<clinit> PC 0x01cb–0x01d7 (class code starts at 0x4936); Const.<init> entry (class code starts at 0x994)` | A constant starts at 1 unless configured. |
| Default input | `Keys.<clinit> PC 0x01fd–0x0207 (class code starts at 0x4936); In.<init> PC 0x0067–0x007d (class code starts at 0x1207)` | A new input drives 0. Digital files may specify a different value or high impedance. |
| Ground output | `Ground.<init> entry (class code starts at 0x950)` | Ground drives every bit low. |
| Power output | `VDD.<init> entry (class code starts at 0x950)` | Power drives every bit high at the configured width. |
| Wire connection rule | `Net.tryMerge entry (class code starts at 0x176d); NetList.add PC 0x000f–0x0022 (class code starts at 0x1c2b)` | A crossing does not connect unless the segments share an endpoint. The editor can insert junctions by ending a wire on an existing segment. |
| Normal propagation phase order | `Model.doMicroStep PC 0x005a–0x009f (class code starts at 0x413c)` | Each delta samples the preceding set of signal values before publishing the next set. |
| Oscillation detection threshold | `Model.<init> PC 0x0004–0x0008 (class code starts at 0x36fa)` | The normal oscillation threshold is 1,000 microsteps. |
| Oscillation grace period | `Model.stepWithCondition PC 0x003f–0x0048 (class code starts at 0x3fb6)` | Digital throws after 100 further microsteps. The port marks changing nets unknown at the same limit. |
| Default D flip-flop state | `Keys.<clinit> PC 0x01e7–0x01ed (class code starts at 0x4936); FlipflopD.<init> PC 0x0030–0x0046 (class code starts at 0x153e)` | A new D flip-flop starts at 0 unless its default has been configured. |
| D flip-flop capture edge | `FlipflopD.readInputs PC 0x0000–0x0023 (class code starts at 0x161c)` | D is sampled when the clock changes from low to high. |
| D flip-flop complementary output | `FlipflopD.writeOutputs PC 0x000c–0x001b (class code starts at 0x16a8)` | The complementary output inverts Q. |
| Real-time clock enabled by default | `Keys.<clinit> PC 0x02a6–0x02ac (class code starts at 0x4936)` | Digital clocks load as manual unless real time is enabled in the file. Placing a clock in Logic Workbench starts it in automatic mode. |
| Default clock frequency | `Keys.<clinit> PC 0x02df–0x02e5 (class code starts at 0x4936)` | Turning on real time uses 1 Hz by default. |
| Minimum real-time clock frequency | `Clock.<init> PC 0x0037–0x003f (class code starts at 0xaf9)` | Clock frequencies below 1 Hz are clamped to 1 Hz. |
| Clock edge period numerator | `RealTimeClock.handleEvent PC 0x002b–0x004c (class code starts at 0xcb8); RealTimeClock$RealTimeRunner.lambda$new$0 entry (class code starts at 0xd4c)` | For ordinary real-time scheduling, the clock alternates every floor(500,000 / frequency) microseconds at 50% duty. Logicraft's duty setting divides the same period between the low and high intervals. |
| Maximum-speed clock threshold | `RealTimeClock.handleEvent PC 0x0024–0x003d; RealTimeClock$ThreadRunner.lambda$new$1 PC 0x002d–0x004c and lambda$new$0 PC 0x0000–0x0016` | If the computed half-period is zero (frequency above 500,000 Hz), run without a real-time target, toggling once per settled update. The Digital importer keeps this rule. A native clock above 500,000 Hz is paced at its exact period up to 10 MHz and runs without a target beyond that. |
| Quarter-turn rotation | `TransformRotate.<init> entry (class code starts at 0x504); TransformRotate.transform entry (class code starts at 0x5f8)` | Each rotation advances a quarter-turn and transforms pin coordinates around the component anchor. |
| Rectangle default size | `Keys.<clinit> PC 0x0c36–0x0c59 (class code starts at 0x4936); RectShape.drawTo entry (class code starts at 0xfd0)` | Rectangles start with three intervals to a side and have no pins. |
| Circuit encoding | `Circuit.save PC 0x0000–0x0020 (class code starts at 0x4a4f); Circuit.getxStream entry (class code starts at 0x44b7)` | The importer reads .dig documents in the version-1 and version-2 XML structures with visual elements, attributes, and wire endpoints. Circuits are saved in the native format described in [docs/file-format.md](docs/file-format.md). |
| Grid snap formula | `CircuitComponent.raster PC 0x0009–0x0023 (class code starts at 0xd670)` | Exact half-grid ties go toward positive infinity. |
| Unsigned bus mask | `Bits.mask PC 0x0000–0x000f (class code starts at 0x765); ObservableValue.getValueBits entry (class code starts at 0x15d4)` | The 64-bit case avoids shifting by 64. |
| Ordinary single-bit input click | `InputShape$InputInteractor.lambda$clicked$0 PC 0x0047–0x0051 (class code starts at 0x1617)` | A click changes the live input and keeps its saved default. |
| Multi-bit input click | `InputShape$InputInteractor.clicked PC 0x0008–0x007e (class code starts at 0x1281); SingleValueDialog.lambda$apply$3 entry (class code starts at 0x32a3)` | A click opens a numeric editor. A floating-capable input can also be disconnected. |
| Tri-state input by default | `Keys.<clinit> PC 0x05e3–0x05f2 (class code starts at 0x4936); In.<init> PC 0x0041–0x007d (class code starts at 0x1207)` | Enable high impedance in the inspector or start the input in Z. |
| Tri-state single-bit click | `InputShape$InputInteractor.lambda$clicked$0 PC 0x000a–0x0044 (class code starts at 0x1617)` | In Z the source no longer drives the wire. |
| Tri-state click with avoid-active-low enabled | `InputShape$InputInteractor.lambda$clicked$0 PC 0x000a–0x002a (class code starts at 0x1617); Keys.<clinit> PC 0x05f9–0x060b (class code starts at 0x4936)` | After Z, the source goes directly to 1. |
| Manual clock click | `ClockShape$1.lambda$clicked$0 PC 0x0000–0x000a (class code starts at 0x908)` | Digital flips the output of a one-bit clock when clicked. The Workbench's square-wave icon and Step edge control both flip the output once. Clicks also work while paused. An automatic clock resumes its configured timing from the new level. |
| Coincident pins | `NetList.<init> PC 0x008c–0x00f3 (class code starts at 0x1428)` | Two pins at the same coordinate connect without a wire segment. |
| Driven net disagreement | `AbstractBusHandler.recalculate PC 0x004e–0x00a8 (class code starts at 0xaf2)` | Equal-width drivers can agree on a value. Floating drivers do not drive a level. |

Digital reads random bits from floating positions when a gate evaluates an observable value. Its bus resolver represents impedance per bit and reports short or pull-resistor errors. The port also keeps the floating, unknown and conflict state of each bit of a net, marks conflicting nets, and uses deterministic unknown propagation. A component input that needs a whole word reads a partly driven or partly unknown bus as unknown. See `ObservableValue.getValue PC 0x0023–0x002b (class code starts at 0x121c)` and `AbstractBusHandler.recalculate PC 0x004e–0x00a8 (class code starts at 0xaf2)`.

Digital’s shuffled propagation mode, test execution, some component-specific settings, and hardware export are outside this version. The port runs automatic clocks on a dedicated worker. Pausing freezes the current clock level and retains the time remaining before each scheduled edge. The worker processes due edges in order, yields between batches to handle controls, and delays pending edges when it exceeds its catch-up budget. The editor samples the latest settled state at a target of 120 frames per second. When the digital scope is open, it records settled updates, including updates between UI snapshots. **Scope → History depth** defaults to 96 updates and supports up to 2,048. A frozen capture stays available while simulation continues. The horizontal axis can show simulation time or update order. VCD exports elapsed simulation time in nanoseconds when the capture includes timestamps. [Oscilloscope guide](docs/oscilloscope.md) A separate background calculation enumerates truth tables with up to 10 input bits.

Craft Anything evidence covers grid snapping `ev_430d6d480978ccdac338c7cfac97b84d0e5ad87ede3268ea85b391811417ed35`, input dispatch `ev_be0d8f80edb7dd2e2a9223d2515afa5d620dc4848c484ffaf1e936cfc5086ebc`, input cycling `ev_3f95aa4d9755d53fede3a101fa34bc7d9405bc73f07990b3b84013e8b9cefd74`, and clock toggling `ev_62b203f1b7e7c9fad717dc386f46294ff167b6f17ffec8361aba006d45be3af9`.

## Advanced components

Boxed components have a **Pin layout** setting in the inspector. Choose **Default** for the component's standard positions, **In left, out right**, **All left**, or **All right**. Wires follow their signals when the layout changes, and the circuit saves the selection. Chip packages keep their numbered pins. Standalone schematic symbols keep their standard geometry.

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Routing selector default width | `Keys.<clinit> PC 0x0342–0x034a` | Multiplexers and demultiplexers start with 2 channels. |
| Routing selector maximum width | `Keys.<clinit> PC 0x034b–0x0350` | A selector can address up to 256 channels. |
| Routing channel count | `Multiplexer.setInputs; Demultiplexer.<init> PC 0x0034–0x003a` | Selector value 0 addresses the first channel. |
| Multiplexer output | `Multiplexer.readInputs, ev_9745536a626c6f906286930472b6b27593218bf7e1e1a81276ab5559b3656b30` | Only the addressed input supplies the result. |
| Demultiplexer outputs | `Demultiplexer.writeOutputs, ev_96f40fa2d285b41c02995853e7abee8dbc1b122fd501c7f86db71d550a459191` | The previously selected output returns to the default when the selector changes. |
| Default unselected output | `Keys.<clinit> PC 0x01e7–0x01ed; Demultiplexer.<init> PC 0x0023–0x0031` | Unselected demultiplexer outputs drive zero by default. |
| Routing terminal positions | `MuxerShape.getPins PC 0x001e–0x0032; DemuxerShape.getPins PC 0x001e–0x002f` | Channel pins align with Digital layouts, including the two-channel spacing. The select pin is read at Digital's position inside the body and moved one grid step out, below the last channel or above the first when flipped, with a wire to whatever was attached. |
| Adder calculation | `Add.lambda$createCalculation$0; Add.lambda$createCalculation$1, ev_edfdf79e6b7d21030bfe343b443b46ac1a8c37c0d73f8d268d88f7a73d5d1abf` | A separate single-bit pin carries any overflow, including at 64 bits. |
| Subtractor calculation | `Sub.lambda$createCalculation$0; Sub.lambda$createCalculation$1, ev_6c709660614e31501acda92d2aacbaffc8e90bdc8ceab5a483ac34345ffa6a51` | A separate single-bit pin reports underflow, including at 64 bits. |
| Register capture | `Register.readInputs PC 0x0000–0x0035` | The register holds its prior word while disabled and between rising edges. |

## Bus splitters and joiners

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Default splitter input groups | `Keys.<clinit> PC 0x0242–0x0249` | New splitters start with two four-bit inputs. |
| Default splitter output groups | `Keys.<clinit> PC 0x0250–0x0257` | The default output is one eight-bit bus. |
| Default splitter pin spacing | `Keys.<clinit> PC 0x025e–0x0264` | The default spacing is one 20-unit grid interval. |
| Maximum splitter bit count | `Splitter$Ports.<init>(String) PC 0x011e–0x0124` | Bit positions fit in a 64-bit bus. |
| Splitter group syntax | `Splitter$Ports.<init>(String) PC 0x001f–0x00ea` | Widths follow the highest bit already named. Explicit ranges may be reordered or reused on the output side. |
| Splitter input validation | `Splitter$Ports.checkInputConsistency; Splitter.setInputs PC 0x0005–0x001a` | Inputs cover a continuous range starting at bit zero. Outputs may select a subset. |
| Splitter output mapping | `Splitter.fillOutput, ev_244357373b32b4aa25f504416dae242d8dba2616f1d601bc2955ba43aa6fd0be` | Bit groups can be combined, sliced, or reordered. Groups independent of floating inputs keep their values. |
| Splitter delay | `Splitter implements Element; Splitter.registerNodes` | A splitter is wiring. It adds no model node, so its outputs follow its inputs within the same delta. Each lane follows the net that drives it through any chain of splitters, so an unknown lane of an intermediate bus leaves the other lanes known. A splitter in a loop made only of splitters keeps one delta of delay. |
| Splitter pin column spacing | `SplitterShape.getPins, ev_43bc175b67278a0ea44f3702767d4f1118a5f091096f1c734dbf7176a9ed3f37` | Inputs are at x=0 and outputs at x=20 relative to the component anchor. Rows follow the configured spacing. |

A net keeps the state of each bit, so a splitter output with driven and floating bits is a partial bus. A component input that needs the whole word reads it as unknown. Fully driven output groups keep their values.

## Tunnels, segment displays, and subcircuits

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Tunnel name matching | `NetList.<init>(Circuit); NetList.mergeLabels, ev_72a51614806883a8539df8048924eb46f24d5872ee2bac55917e88748efce68d` | Matching tunnels share one electrical net. Each subcircuit instance has its own tunnel namespace. |
| Hex display | `Out.<clinit>; SevenSegHexShape.getStyle, ev_ae316a3356125f88ea8e88d9fd8de68fb8ee1468d10dc1ae8a1fa5f2ff7c372a` | The port uses Digital’s sixteen digit patterns and a separate decimal point signal. |
| Seven-segment display | `SevenSegShape.getPins; SevenSegShape$CommonConnection.getState, ev_e322ff2e385c394b69be69968086542d8dd377cd252d74d8d40990348c84c12b` | With a common cathode, a segment lights when its pin is high and common is low. For common anode, the polarity reverses. |
| Sixteen-segment display | `SixteenShape.getPins; SixteenShape.drawTo, ev_3e3afff8cdfc0189ce35113d12df3c19c7ba9dce9b77315d58a3bda944dbd55d` | Each mask bit controls its associated segment, with a separate decimal point input. |
| Subcircuit public input pins | `Circuit.getInputNames, ev_c1d5a57fc79a6a55a23519a6a67456c799cfbb5de146d66842d755ba4fe95f36` | The parent supplies inputs and clocks for each instance. Labeled outputs carry the results out. |
| Subcircuit instance behavior | `ElementTypeDescriptionCustom.getModelCreator, ev_7c9c306afa11d1cd4918622267fbc68d02b6a31abfc9be40aa23a4d18d14c162` | Each linked definition has separate simulated registers and nets per placement. The port resolves simple and named custom pin layouts. |

An imported circuit embeds the Digital files it references as subcircuit definitions. The port supports the default and simple symbols and uses custom pin positions when the definition specifies them. Digital’s generic scripts, other specialized pin layouts, and LED persistence are outside the implemented subset.

LEDs are passive indicators. A driven nonzero bus lights the lamp, while a zero or floating bus leaves it dark. Color is stored with the component. See `LEDShape.drawTo` PC 0x0009–0x0022, evidence `ev_9e118a4cc863f5de91aba031e0f46547e60e64dfe62586317ec47c37310d0b11`.

## Arithmetic, counters, memory, and shared buses

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Counter start and clock | `Counter.<init> at 0x1144 and Counter.readInputs at 0x121e` | Starts at zero. An enabled rising edge increments, wrapping from the width mask to zero. Synchronous clear takes priority. |
| Counter terminal output | `Counter.readInputs at 0x121e` | Overflow is high while the counter is enabled and the current count equals its width maximum. |
| Preset counter controls | `CounterPreset.readInputs at 0x13e0` | On a rising edge clear wins over parallel load. Otherwise enable gates the count, with direction 1 counting down. Up wraps at the limit and down wraps at zero. |
| Preset counter limit | `CounterPreset.<init> at 0x12ad` | The bit width determines the full-range maximum. The configured maximum is first masked to that width. |
| Preset counter terminal output | `CounterPreset.getOvfValue at 0x1540` | Overflow reflects the current count and direction while enabled. |
| Multiplier maximum input width | `Mul.<init> at 0xc98 and Mul.setInputs at 0xec8` | Valid inputs are 1–32 bits wide. The product has twice the input width. |
| Multiplier signed behavior | `Mul.readInputs at 0xd61` | Interpret both operands as signed when configured. Store the product at the output width. |
| Comparator outputs | `Comparator.readInputs at 0xdd0 and Comparator.writeOutputs at 0xe6a` | Exactly one output is high for known inputs. Unsigned comparison includes all 64 bits when configured. |
| ROM address width default | `Keys.<clinit> PC 0x0357–0x0365 (class code starts at 0x4936)` | New ROMs address four words. |
| ROM maximum address width | `Keys.<clinit> PC 0x0360–0x0365 (class code starts at 0x4936)` | Address widths up to 24 bits are supported. Compressed runs stay compressed in the port. |
| ROM output when deselected | `ROM.writeOutputs at 0x141c and DataField.getDataWord at 0x1003` | Select high drives the addressed word, which defaults to zero beyond stored data. Select low disconnects the output. |
| ROM embedded data format | `DataFieldConverter.unmarshal at 0xe8c` | Reads embedded bare hexadecimal words with repeat counts and the older decimal data format. The editor also accepts 0x prefixes. |
| Tri-state buffer behavior | `Driver.writeOutputs at 0xc9f, Driver.isOutHighZ at 0xd3d and DriverInvSel.isOutHighZ at 0x5e6` | Both select polarities are available, with optional output inversion. |
| Tri-state buffer pins | `DriverShape.getPins at 0xc82` | Pin locations match the serialized element anchor. An inverted output extends by one grid interval. |
| Decoder outputs | `Decoder.writeOutputs PC 0x0000–0x002e, ev_5ca3b5e85857f1d91d7816d475edcb8cf0777983263ef3ea112cf774b66027ca` | A selector of n bits provides 2ⁿ single-bit outputs in ascending order. |

ROM simulation supports data embedded in the circuit. The original automatic reload from an external file is preserved on save and marked unsupported in simulation. See `ROM.init` at 0x14e2.

Select a supported memory component such as a ROM, RAM, or register bank and click **Browse memory…** to open its hex grid. Enter a hexadecimal address and click **Go** or press Return to jump to a word. Byte-wide memories also show an ASCII column. Click a word to select and copy its value. In a running register bank, the grid highlights the most recent write and **Last write** jumps to it. The floating window can stay open while you pause or step a clock. For memories larger than 65,536 words, use the block buttons or jump directly to any address. Edit embedded ROM contents from the inspector.

Expand **Memory image** to paste hex words, import a binary file into byte-wide memory, or export a range. Operations start at the selected chip address. For example, import the 6502 example's firmware at ROM offset `$0000` and its reset vector at `$7FFC`. ROM edits update the circuit. RAM edits apply to the live instance by default. Choose **Save as startup data** to edit the circuit's initial RAM contents and reinitialize that bank.

The **Priority encoder** reports the zero-based index of the highest asserted bit.
**Valid** is low when its input is zero or the encoder is disabled. The unsigned
**Divider** emits quotient and remainder, with **Div 0** high and both numeric
outputs unknown on division by zero. Both have built-in examples.

## Chip packages

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Chip pin pitch | `DILShape$ShapePinMap.getPinPos at 0x105d, ev_238c3c3258f338f11f5b7e6959f632619239a5201890d557d786c37a182537be` | The original spaces neighboring pins two grid steps apart. The port uses that as its default. |
| Chip row separation | `DILShape.<init> at 0xfc7 and DILShape$ShapePinMap.getPinPos at 0x105d` | One row climbs in pin number while the opposite row reverses. |
| Chip automatic numbering | `DILShape$ShapePinMap.assignNotAssigned at 0xf66, ev_429e8e401eae6bde1c732053c118ec09d3b9c013e719ba2cf13b9113942481f1` | Explicit pin numbers reserve their slots. Remaining positions fill in order. |
| 74xx package pinouts | `Installed lib/DIL Chips/74xx definitions, including 74283.dig, 7486.dig, and 74175.dig; TI SN74LS640 datasheet` | The library uses independently implemented gate networks with pin numbers observed in the supplied definitions. |
| Asynchronous flip-flop controls | `FlipflopDAsync.readInputs at 0x9e9, ev_828b8af7ec45d1a3e0f74ba0dc107fb01c1e320f8f3be8d6f2370f976e8c01f5` | The 74175 uses a shared active-low clear and a rising-edge clock. |

Custom subcircuits store their package layout as a DIL symbol, matching Digital’s DIL shape, with pin numbers attached to the associated inputs, outputs, and clocks. The chip display setting for individual primitives is specific to Logic Workbench. The built-in chips are ideal digital models with VCC and GND shown for reference. The original PowerSupply node checks the rail values at runtime (readInputs at 0x9e4).

Pin spacing can be changed for a placed chip or set as the default for a custom package. The setting is stored in the native format and has no Digital counterpart. Standard two-step layouts retain the original pin positions.

The **74HC595** has separate rising-edge shift and storage clocks. Active-low
`SRCLR#` clears the shift stages, and `OE#` disables only the parallel bus.
`QH′` stays driven for cascading. [TI 74HC595 datasheet](https://www.ti.com/lit/ds/symlink/sn74hc595.pdf)

## Bidirectional bus chips

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Bidirectional subcircuit pins | `Digital 74245.dig floating In pins; Circuit.getInputNames, ev_bbd5958ae319491acd762245608acc626311eb2d6cecb6c4eb266e9082897320` | A public pin can be explicitly marked INOUT. A legacy floating input driven by internal logic is also shown as INOUT. |
| 74245 signal direction | `SN74LS245 function table, https://www.ti.com/lit/ds/symlink/sn74ls245.pdf; Digital 74245.dig; Driver.writeOutputs at 0xc9f` | All eight channels share the two controls. A floating source leaves the driven side at high impedance in the ideal simulation. |
| 74640 signal direction | `SN74LS640 function table, https://www.ti.com/lit/ds/symlink/sn74ls640.pdf` | The drivers complement known bits and release both buses when disabled. |

## Bit operations and observed simulation rate

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Circuit rate sampling window | `RealTimeClock$FrequencyCalculator.calc PC 0x0017–0x0038 (class code starts at 0x610)` | Workbench samples completed updates per second over at least two seconds. Digital measures full cycles of its real-time clock. |
| Negation | `Neg.writeOutputs (class code starts at 0xb15)` | The output is the wrapping two’s-complement negative of the input. |
| Bit count calculation | `BitCount.writeOutputs (class code starts at 0xb54)` | The output is the number of high bits. |
| Bit count output width | `BitCount.<init> (class code starts at 0xa73); Bits.binLn2 (class code starts at 0x8d8)` | The result can represent every count through the full input width. |
| Sign extender input default | `BitExtender.<init> (class code starts at 0xd28), Keys.INPUT_BITS` | The default input is one byte. |
| Sign extender output default | `BitExtender.<init> (class code starts at 0xd28), Keys.OUTPUT_BITS` | The default output is two bytes. |
| Sign extension rule | `BitExtender.setInputs (class code starts at 0xdb8); BitExtender$1.hasChanged (class code starts at 0x528)` | The output bus must be wider than the input. Widening preserves the signed value. |
| Bit selector rule | `BitSelector.<init> PC 0x0015–0x0029 (class code starts at 0x9d9); BitSelector.writeOutputs (class code starts at 0xac0)` | An n-bit selector addresses 2ⁿ data bits. Index zero selects the least significant bit. |
| Bit selector control offset | `BitSelShape.getPins PC 0x0017–0x0028 (class code starts at 0xa2b)` | The select pin is one grid step right and one step down, or one step up when flipped. |
| Barrel shifter control width | `BarrelShifter.<init> PC 0x0042–0x0057 (class code starts at 0xd39); Bits.binLn2 (class code starts at 0x8d8)` | A negative signed shift amount reverses the configured direction. |
| Barrel shifter modes | `BarrelShifter.readInputs PC 0x0024–0x00d9 (class code starts at 0xe35)` | Logical shifts fill with zeros. Arithmetic right shifts extend the sign bit. Rotates wrap and reduce the distance modulo the data width. |

Worker throughput reports full clock cycles per second. Settled-edge benchmarks
report the cost of one transition. [Digital performance measurements](docs/performance.md#digital-kernel-changes-since-the-bit-plane-merge)

## Signal formats and switch banks

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Signal display formats | `IntFormat$ValueFormatterDecimal.format at 0x4b9; ValueFormatterBinary.format at 0x4c8; ValueFormatterHex.format at 0x4db; ValueFormatterOctal.format at 0x513` | Signal readouts use the selected base. Workbench treats decimal values as unsigned across the full 64-bit range and marks binary, hex and octal with prefixes. |
| Original DIP switch width | `DipSwitch.<init> at 0x85a PC 0x001a–0x0037` | Imported Digital single switches retain a one-bit output and honor their saved switch state. |
| DIP switch toggle | `DipSwitchShape$1.lambda$clicked$0 at 0x8db PC 0x0001–0x0007` | The original complements its single output. Workbench extends that rule to each independently clicked bit in a switch bank. |

The configurable switch bank and one-dimensional LED array are Workbench components. Each uses a single bus pin with one bit per switch or light, from 1 to 64. The least significant bit is at the right end in the default orientation. The array lights only the bits set to one.

## Pulse-width modulation and audio

The clock defaults to equal high and low durations. In automatic mode the high percentage is configurable from 1 to 99. The existing complete cycle length is split between those intervals. Pausing preserves the time left to the next edge.

The speaker reads a one-bit net. For a single audible speaker on an isolated automatic clock, the macOS audio callback renders the oscillator at 48,000 samples per second using the clock's period and duty cycle. It carries phase across audio buffers. Other circuits buffer PCM produced by integrating their settled high and low intervals. Both paths use two low-pass stages and AC coupling. A volume setting of zero mutes the speaker. On macOS the samples go to the default audio output. Screenshot mode disables playback.

## SD card and serial interfaces

1. Place **SD card** from **Processors & Memory**. Connect the SPI host to `SCK`, `MOSI`, `CS#`, and `MISO`. Configure the host for mode 0 and send the most significant bit first. Keep `CS#` low during a command and its response. The SPI transport samples MOSI on rising edges and updates MISO on falling edges. When deselected, the card releases MISO and discards incomplete transfers.
2. Set **Capacity** in the inspector. The range is 1 MiB to 32 GiB, with a default of 32 MiB. Use **Choose image…** for an existing raw image of exactly that size or **New image…** to set the path for a new image.
3. The saved circuit retains the image path and capacity. After reopening the circuit, select the card and click **Insert image** to allow the simulation to read and write the file for that session. The inspector reports file and locking errors.

The card uses 512-byte sectors and SDHC block addressing. Command arguments for reads and writes are sector numbers. A host normally starts with `CMD0` and `CMD8`, sends `CMD55` followed by `ACMD41` with the HCS bit set until the card reports ready, then reads the OCR with `CMD58`. The card supports identification, capacity queries, single and multiple block reads and writes, and optional CRC checking. [SD Physical Layer Simplified Specification](https://www.sdcard.org/cms/wp-content/themes/sdcard-org/dl.php?f=Part1_Physical_Layer_Simplified_Specification_Ver5.10.pdf)

The image opens on the first initialization command that accesses it, normally a valid `CMD0`. The card takes an exclusive file lock and sizes a new image with `File::set_len` (`ftruncate` on Unix). On a sparse filesystem such as APFS, unwritten sectors read as zero and occupy no data blocks. Existing images keep their size. Sector writes go directly to the image, and the card syncs changed data before returning the accepted-write token. [SD card implementation](src/storage/sdcard.rs)

The ILI9341 LCD and SD card share the [SPI mode 0 transport](crates/logicraft-digital/src/spi.rs). The terminal and keyboard use the [deadline-driven UART and PS/2 framing](crates/logicraft-digital/src/uart.rs). The [I²C target transport](crates/logicraft-digital/src/i2c.rs) handles seven-bit addresses, open-drain SDA, repeated starts, acknowledgments, and sequential bytes for future I²C devices. [NXP I²C specification](https://www.nxp.com/docs/en/user-guide/UM10204.pdf)

## MOS 6502

Find **MOS 6502** under **Processors & Memory** in the component library. The processor fetches its program and accesses memory and peripherals through the circuit bus.

| Pin | Width | Behavior |
| --- | ---: | --- |
| `PHI2` | 1 | The falling edge completes the current bus cycle and publishes the next cycle's pins. |
| `RESET#` | 1 | Low holds the processor in reset. The seven-cycle reset sequence runs on startup and after release. It reads the little-endian start address from `$FFFC` and `$FFFD`. |
| `RDY` | 1 | Low stalls reads. Writes continue. |
| `IRQ#`, `NMI#`, `SO#` | 1 each | Active-low maskable interrupt, non-maskable interrupt, and set-overflow inputs. |
| `A` | 16 | Address of the current bus cycle. |
| `D IN`, `D OUT` | 8 each | Join these pins on a shared data bus. `D OUT` floats on reads and drives for the full simulated write cycle. A floating read returns `$FF`. An unknown or conflicting value stalls a read. |
| `R/W` | 1 | High for reads, low for writes. |
| `SYNC` | 1 | High during an opcode fetch. |

The control inputs other than `PHI2` can be left unwired. Unwired reset, interrupt, and set-overflow inputs are deasserted, and unwired `RDY` allows reads to proceed.

Select a MOS 6502 and open **Instruction trace…** to follow its last 512
accepted opcode fetches. The trace shows the bus address, instruction bytes
read by the processor, and disassembly. It stays open while you step the clock.
An incomplete instruction displays its mnemonic while operand bytes arrive.

### Run the RAM and ROM example

Open **File → Browse examples → Digital → Processors → MOS 6502 with RAM and ROM** and run the clock. The **32 KiB RAM** stores the firmware’s counter at `$0200`. Open **Browse memory…** to watch it. Press **RESET** to restart the CPU and reload the reset vector. The counter lives in RAM, so resetting the CPU preserves its value.

| CPU address range | Device | Bus control |
| --- | --- | --- |
| `$0000–$7FFF` | 32 KiB RAM, including zero page and the stack | `A15 = 0` selects SRAM. `OE#` is low on reads. A NAND gate asserts `WE#` during the high phase of each write cycle, including consecutive writes. |
| `$8000–$FFFF` | 32 KiB firmware ROM | `A15 = 1` and `R/W = 1` enable the ROM output. The reset vector at CPU addresses `$FFFC–$FFFD` sits at offsets `$7FFC–$7FFD` in the ROM. |

A splitter sends address bits 0 through 14 to both memories and bit 15 to the decode gates. The CPU completes each transaction on the falling edge of `PHI2`, giving the gates and memory time to settle before the next rising edge. The SRAM releases the data bus while `CS#` and `WE#` are low. It commits the last known sample in a write window when either control rises. The chip exposes separate data input and output pins for wiring to the same data net. The firmware calls a subroutine, increments and reads back `$0200`, then returns through the stack in page one. [Built-in example](crates/logicraft-circuit/src/examples.rs)

### Boot a ROM-only smoke test

1. Place a **Clock**, **MOS 6502**, and **ROM**. Connect the clock to `PHI2` and set it to **Manual** to inspect one edge at a time.
2. Set the ROM's **Bit width** to 8 and **Address width** to 16. Connect CPU `A` to the ROM's **Address** pin and `R/W` to **Select** so the ROM drives only during reads. Join both CPU data pins and the ROM's **Data** pin on one bus.
3. In **Edit ROM contents**, paste the following hex words and click **Write ROM**.

```text
32768*0,a9,42,8d,00,20,4c,05,80,32756*0,00,80
```

Use **Step edge** on the clock to advance the program. Each high-to-low transition completes one CPU cycle. After seven cycles, `SYNC` goes high at `$8000` for the first opcode fetch. On the store cycle, `A` shows `$2000`, `R/W` goes low, and the CPU drives `$42` on the data bus. Add probes to see those values. The program then loops at `$8005`. To run it again, pull `RESET#` low and release it.

All three kernels use the same adapter and NMOS core. The dependency is `emu198x-mos-6502` version 0.6.0, licensed GPL-2.0-or-later. [Logicraft adapter](crates/logicraft-digital/src/sim/mos6502.rs) · [Upstream crate](https://docs.rs/crate/emu198x-mos-6502/0.6.0)

## Pull resistors and additional storage

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Pull resistor polarity | `PullUp.<init> at 0x894; PullDown.<init> at 0x874; AbstractBusHandler.recalculate at 0xaf2` | A width-matched pull supplies a fallback only when the simulated bus is floating. Strong known and unknown drives take precedence. |
| Opposing pull resistors | `DataBus.<init> output-array overload at 0x1028, PC 0x0078–0x00b7` | A net containing both polarities reports a configuration conflict. |
| JK flip-flop state | `FlipflopJK.readInputs at 0xb7d` | The rising edge samples J and K. |
| T flip-flop state | `FlipflopT.readInputs at 0xa6b; Keys.<clinit> at 0x4936 PC 0x0a22–0x0a30` | The T pin is enabled by default and can be removed for unconditional toggling. |
| SR latch state | `FlipflopRSAsync.readInputs at 0xa36` | The port marks the result unknown when both inputs are released together after the invalid state. Digital chooses one of the two stable states at random. |
| Register bank size | `RegisterFile.<init> at 0xe61 PC 0x005a–0x0061` | Addresses select independent words. Unwritten words are zero. |
| Register bank write | `RegisterFile.readInputs at 0x1078 PC 0x0008–0x0043` | Only the addressed word takes the input value. |
| Register bank read ports | `RegisterFile.writeOutputs at 0x117a` | The two ports read independently and immediately, including the result of a write. |

The D latch, ordinary buffer, and shift register are Workbench components. The D latch follows data while enabled. The non-inverting buffer outputs unknown on a floating input. The shift register moves bits toward the high end and enters the serial input in bit zero on each enabled rising edge. Clear takes priority on that edge.

## Push buttons and manual reset

Digital's `Button.setPressed at 0xdaa, PC 0x000d–0x002a` drives the pressed state XOR the `activeLow` setting. Its output pin is at the component origin. The Workbench also supports toggling on each press and holding a pulse through the chosen number of rising edges. A new press restarts the count. The manual reset button uses the same modes and defaults to active low. Digital's separate automatic reset releases at initialization through `Reset.clearReset at 0xaa9`.

## Analog simulation

The separate analog kernel follows CircuitJS1's modified nodal analysis, linear companion models and diode tangent stamping. [The analog notes](docs/analog.md) list the pinned upstream functions, equations and supported components.

The transistor models add NPN and PNP forward and reverse transport with configurable gain and saturation current. The N- and P-channel MOSFETs add square-law channel behavior, configurable channel-length modulation, and an optional source-tied body diode. The analog notes link the upstream models and list the reference voltage and current comparisons.

### Additional CircuitJS1 models

| Device | Reference function | Rule in Logicraft |
| --- | --- | --- |
| Polarized capacitor | `PolarCapacitorElm.constructor`, `stepFinished` | Stops when reverse capacitor voltage exceeds the editable limit, which starts at 1 V. |
| Oscillators | `ClockElm.constructor`, `AMElm.getVoltage`, `FMElm.getVoltage`, `AntennaElm.getVoltage` | The clock starts at 100 Hz with 0–5 V levels. AM multiplies the carrier by a sinusoidal envelope. FM integrates the instantaneous frequency. The antenna combines three AM carriers and one FM carrier. |
| Battery | `BatteryElm.constructor`, `stamp`, `stepFinished` | Integrates charge in Ah, interpolates open-circuit voltage from the lithium-ion curve, and includes a series resistor and parallel RC polarization branch. |
| Lamp, fuse, spark gap, and memristor | `LampElm.startIteration`, `FuseElm.startIteration`, `SparkGapElm.startIteration`, `MemristorElm.startIteration` | Updates filament temperature, fuse I²t, breakdown/holding state, or doped-film fraction once per accepted integration step. |
| Magnetics and line | `TransformerElm.computeCoefficients`, `TappedTransformerElm.stamp`, `GyratorElm.stamp`, `TransLineElm.doStep` | Uses inverse coupled-inductance matrices for the winding currents, antisymmetric transconductances for the gyrator, and delayed transmitted and reflected waves for the line. |
| Quartz and varactor | `CrystalElm.constructor`, `VaractorElm.startIteration` | The crystal combines a series RLC branch and parallel capacitance. The varactor's reverse-bias capacitance is C₀ divided by the square root of 1 minus the prior voltage divided by the junction potential. |
| JFET and triode | `JfetElm.stamp`, `getDefaultThreshold`, `getBackwardCompatibilityBeta`, `TriodeElm.doStep` | JFET defaults use −4 V threshold and 0.00125 A/V², with a gate diode. The triode follows the positive part of grid bias plus plate bias divided by µ to the power of 3/2, divided by Kg1. |
| Relay and switches | `RelayModel.constructor`, `RelayElm.startIteration`, `MBBSwitchElm.stamp` | The relay uses different pull-in and drop-out currents and spends its switching time with both contacts open. The make-before-break switch connects both throws between its two single-throw positions. |
| Multi-throw switch | `Switch2Elm.constructor`, `getEditInfo`, `stamp`, `getCurrentIntoNode` | Defaults to two throws and supports two through ten. Connects just the selected throw to common through an ideal contact or the configured on resistance. |
| Packaged amplifiers and optocoupler | `OTAElm.initOTA`, `NortonAmpElm.initModel`, `OpAmpRealElm.init741`, `OptocouplerElm.initOptocoupler`, `DarlingtonElm.constructor` | Composes internal device branches. The optical path models the LED current and the bounded light-to-base-current transfer separately from the isolated collector and emitter. |

## Additional Digital components

Digital’s registered IDs and default pin coordinates were checked against the installed Java archive. The port uses its own visuals.

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Startup reset active-low default | `Keys.<clinit> PC 0x02b2–0x02bf (class code starts at 0x4936); Reset.<init> PC 0x0029–0x0039 (class code starts at 0x904)` | Reset is low during initialization by default, then high after the first settle. Active-high is configurable. |
| Startup reset release | `Reset.clearReset PC 0x0000–0x0008 (class code starts at 0xaa9)` | Release is a second propagation phase and does not retrigger on circuit edits. |
| Clocked SR flip-flop | `FlipflopRS.readInputs PC 0x0000–0x0057 (class code starts at 0xa00)` | Separate set and reset. Digital randomly resolves simultaneous high inputs. Logicraft represents that case as unknown. |
| JK asynchronous override | `FlipflopJKAsync.readInputs PC 0x0000–0x0025 (class code starts at 0x936)` | J and K act on the rising edge. A high set overrides the edge and clear immediately. |
| Dual ROM reads | `ROMDualPort.writeOutputs PC 0x0000–0x0026 (class code starts at 0xcda)` | A disabled port is high impedance independently of the other port. |
| Lookup table address | `LookUpTable.readInputs PC 0x0000–0x003b (class code starts at 0xd1b)` | Each single-bit input contributes one address bit. A stored word is returned at the constructed address. |
| Lookup table minimum inputs | `Keys.<clinit> PC 0x0089–0x008d (class code starts at 0x4936)` | The number of inputs is configurable from 2 to 20. |
| Lookup table maximum inputs | `Keys.<clinit> PC 0x0084–0x0086 (class code starts at 0x4936)` | The editor and loader apply the same limit. |
| Asynchronous RAM writes | `RAMAsync.readInputs PC 0x0000–0x002f (class code starts at 0xed3)` | A high write-enable writes the selected address. The read observes the current word. |
| RAM with separate data pins | `RAMDualPort.readInputs PC 0x0002–0x006b (class code starts at 0x1497)` | Store gates writes and load enables reads independently. |
| RAM shared data terminal | `RAMSinglePort.setInputs PC 0x0030–0x0039 (class code starts at 0x8eb)` | The same data terminal reads and drives the bus. Release the memory output before driving a write from another device. |
| Block RAM simultaneous read and write | `BlockRAMDualPort.readInputs PC 0x001c–0x0041 (class code starts at 0xf6e)` | Sample the old addressed word before writing. The output holds between rising edges. |
| RAM with two read addresses | `RAMDualAccess.readInputs PC 0x0002–0x0077 (class code starts at 0x1122)` | Writes are clocked through port one. Port two always reads its own address. |
| RAM with chip select | `RAMSinglePortSel.readInputs PC 0x0000–0x0050 (class code starts at 0xfbf)` | Read requires CS and OE high with WE low. Imported pin inversions apply to the associated controls. |
| Default propagation delay | `Keys.<clinit> PC 0x00a8–0x00ae (class code starts at 0x4936); Delay.writeOutputs PC 0x0000–0x0048 (class code starts at 0xc10)` | The delay continues stepping until all queued samples have propagated. |
| Maximum configured propagation delay | `Keys.<clinit> PC 0x00cf–0x00d1 (class code starts at 0x4936)` | The editor and loader enforce the maximum. |
| Seeded random words | `PRNG.readInputs PC 0x0008–0x0042 (class code starts at 0xc47)` | Set seed and advance act independently on the rising edge. Seeded results use the Java sequence. |
| Priority encoder (separate inputs) | `PriorityEncoder.readInputs PC 0x0000–0x0036 (class code starts at 0xb22)` | Index is zero when no input is high. A separate flag identifies whether any input is high. |
| Divider (signed or unsigned), zero divisor | `Div.readInputs PC 0x0017–0x002a and 0x0081–0x009b (class code starts at 0xc6a)` | Both signed and unsigned modes substitute one for zero. |
| Divider (signed or unsigned), remainder mode | `Keys.<clinit> PC 0x03a1–0x03b4 (class code starts at 0x4936); Div.readInputs PC 0x002d–0x006e (class code starts at 0xc6a)` | Signed division can use the Java signed remainder or nonnegative remainder mode. |
| Forward digital diode pass level | `DiodeForward.hasChanged PC 0x0000–0x002d (class code starts at 0x10a1); DiodeForward.setOutValue PC 0x0000–0x0017 (class code starts at 0x112f)` | Pass high, float otherwise. Digital rejects a missing pull-down at setup. Logicraft shows the resulting undriven signal. |
| Backward digital diode pass level | `DiodeBackward.setOutValue PC 0x0000–0x0017 (class code starts at 0x6e4)` | Pass low, float otherwise. Use a pull-up on the output. |
| Fuse link | `Fuse.<init> PC 0x0004–0x0029 (class code starts at 0x7ea)` | Join the two nets while intact. A blown fuse does not drive either terminal. |
| No-connect marker | `NotConnected.<init> PC 0x0004–0x0034 (class code starts at 0x893)` | The configured terminal width is recorded without driving the net. |
| RGB LED channels | `RGBLED.setInputs entry (class code starts at 0x84f); RGBLEDShape.drawTo entry (class code starts at 0x115e)` | Red, green and blue are driven by independent inputs. |
| Light bulb turn-on rule | `LightBulbShape.drawTo PC 0x000e–0x0038 (class code starts at 0xf31)` | Opposite driven levels light the bulb, regardless of polarity. |
| Polarity-sensitive LED turn-on rule | `PolarityAwareLEDShape.drawTo PC 0x01e1–0x021d (class code starts at 0x1147)` | The LED lights only when both terminals are driven in the required direction. |

### Compatibility gaps in the reviewed Digital catalog

The reviewed Digital build registered 108 entries. This table records gaps in compatibility with the original component IDs. Logicraft has its own keyboard and terminal components, including the parallel terminal used by the CPU example.

| Area | Original IDs still to port or reconcile |
| --- | --- |
| Switching | `Switch`, `SwitchDT`, `Relay`, `RelayDT`, `PFET`, `NFET`, `FGPFET`, `FGNFET`, `TransGate` |
| Memory and buses | `EEPROMDualPort`, `GraphicCard`, `AsyncSeq` |
| Display and interaction | `ButtonLED`, `LedMatrix`, `RotEncoder`, `StepperMotorUnipolar`, `StepperMotorBipolar` |
| Host peripherals | `Keyboard`, `Telnet`, `VGA`, `MIDI` |
| Timing, measurement, and debugging | `Data`, `ScopeTrigger`, `Monoflop`, `Break`, `Stop` |
| Programmable and HDL components | `GenericInitCode`, `GenericCode`, `External`, `ExternalFile`, `PinControl` |

## Digital example imports

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Digital circuit revision | `Circuit.loadCircuit(InputStream, ShapeFactory) PC 0x00bb–0x00f0 (class code starts at 0x4788)` | Accept circuit format revision 2 alongside revision 1. Revision 2 adds ROM manager metadata, which is preserved. |
| Named input inversion | `GenericShape.createPins private PC 0x004d–0x0066 (class code starts at 0x1ada)` | Invert the signal at the input. Digital extends the named input by 20 drawing units; the import keeps it in the column of the other inputs and adds a 20-unit wire to the extended position when something is attached there. This includes the clock pin on the imported registers, counters and D flip-flops. |
| Initial state | `FSM.getInitState entry (class code starts at 0x31e2); TransitionTableCreator.create PC 0x0060–0x0085 (class code starts at 0x1f0d)` | Load the state register with the declared starting state. |
| State table defaults | `TransitionTableCreator.create PC 0x018a–0x028c (class code starts at 0x1f0d)` | Keep the current state whenever no transition applies. An unspecified state output defaults to zero in the shipped examples. |
| Transition precedence | `TransitionTableCreator.create PC 0x0343–0x03b6 (class code starts at 0x1f0d); fillInTransition PC 0x0092–0x0172 (class code starts at 0x26c9)` | A matching conditional transition takes priority over an unconditional transition. A transition's explicit outputs override the corresponding state outputs. |

The importer can read the installed circuits and state-machine documents in place. The library shows a curated selection with descriptive names. It opens untitled copies. Circuit dependencies can resolve through the original examples folder and sibling library. The state-machine files open as editable Logicraft logic using a clocked state register and lookup tables. This conversion covers the syntax in all nine shipped diagrams. Other expression forms and their graphical state-editor workflow require additional support.

## Crazy Small CPU repair

| Rule | Original source | Port behavior |
| --- | --- | --- |
| Bidirectional splitter direction | `BusSplitter.writeOutputs PC 0x0000–0x0083 (class code starts at 0x11c3)` | Preserve the driven mask when splitting or joining a word and leave the inactive side high impedance. Each lane passes its own floating, unknown or conflict state on. |
| Bidirectional splitter lane spacing | `BusSplitterShape.getPins PC 0x0068–0x007f (class code starts at 0xd77)` | Use the original lane positions, including the stored spacing multiplier. |
| Parallel EEPROM write pulse | `EEPROM.readInputs PC 0x0034–0x0084 (class code starts at 0x1963)` | Latch the address when chip select and write enable become active. Commit a valid byte at the end of the pulse. |
| Legacy circuit ROM image key | `ROMManager.getRom entry (class code starts at 0x512); CrazySmallCPU.dig attributes/romContent` | Load the three program and ALU images for their named instances. Keep the images separate when multiple chips share the same definition. |
| Parallel terminal capture edge | `Terminal.readInputs PC 0x0000–0x006a (class code starts at 0xdf1)` | Send each captured byte to the terminal screen. Byte-sized output covers the CPU example. |
| Power check rails | `PowerSupply.readInputs PC 0x0000–0x006a (class code starts at 0x9e4)` | Show an invalid power indication for bad or floating rails. |

Digital may randomize floating lanes when a component reads a partially driven word. Logicraft writes zero for those lanes in shared RAM while preserving the driven bits. The Fibonacci program prints 6765 with that rule. The curated example uses a 1 kHz clock for interactive playback.
