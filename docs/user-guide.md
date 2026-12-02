# User guide

[Build and run Logicraft](../README.md#try-it) from the repository root. To open a specific file on launch, pass its path after `--`.

```sh
cargo run --release --locked -- crates/logicraft-formats/examples/analog/fullrectf.logicraft
```

## Edit a schematic

1. Choose **File → New digital circuit** for gates, memory, and peripherals, or **File → New analog circuit** for voltage and current simulation.
2. Pick a part from the component library on the left, then click the canvas to place it. Select a placed part to edit its properties in the Inspector.
3. Choose **Wire** or press **W**, then connect the pins. End a wire on a pin or another wire to connect it. A dot marks a junction of three or more branches. Use **Select** (**V**) to move components. Open **View options → Keyboard shortcuts** for the rest of the controls.
4. Press **Space** to pause or resume. Press **.** to pause and advance one analog time step or one edge on all digital clocks. In a digital circuit, **C** pulses the selected clock or the only clock in the circuit. Save with **File → Save as…**.

Turn off **Automatic symbol labels** in **View options** to hide the generated names on digital logic gates, clocks and speakers. Custom labels stay visible.

In a digital circuit, turn on **Thicker bus wires** to distinguish multibit wires. **Bus width markers** adds a slash and bit count on segments with room for the label. The two **View options** settings apply across the diagram and start off in a new session.

## Configure simulation

Click **Solver** in the main toolbar to open **Simulation settings**. The panel has two tabs.

| Tab | Digital circuit | Analog circuit |
| --- | --- | --- |
| **Solver** | Under **Execution kernel**, choose **Changed signals** (the default), **Combinational plan**, or **Full scan**. | Under **Integration method**, choose **Trapezoidal** (the default for a new circuit), **Backward Euler**, or **Hybrid**. Set **Time step** in µs. |
| **Clocks & sources** | Add a clock or configure a clock already placed in the circuit. | Add an analog clock or configure a periodic source already placed in the circuit. |

Both kinds of circuit have **Display refresh** on the **Solver** tab. It sets how often the window shows new simulation results, from 15 to 120 times per second. The simulation speed stays the same.

A digital clock in **Automatic** mode follows wall time at any **Frequency** from 1 Hz to 10 MHz. Clocks up to 500 kHz use Digital's whole-microsecond half-periods. Turn on **Maximum speed** to run as fast as the circuit settles. When the simulator cannot keep the requested frequency, the status bar shows **Clocks are running below the requested rate**.

The digital choice applies to the running workbench. Analog settings save with the circuit. See the [digital kernel reference](simulation-kernels.md) and [analog solver reference](analog.md).

## Follow digital signals

The startup **Half-adder** adds the one-bit inputs A and B. Click the inputs on the canvas. With one input high, **Sum** is high. With both high, **Carry** is high and **Sum** is low. Press **F9** to see all four input combinations.

For a clocked example, open **File → Browse examples → Digital → Memory & clocks → Automatic counter**. Right-click a wire or pin and choose **Add to timing view**. Use the scope to watch the counter change over time. The digital scope can export VCD for a waveform viewer and CSV for further analysis. [Oscilloscope guide](oscilloscope.md)

### Run a 6502 system

1. Open **File → Browse examples → Digital → Processors → MOS 6502 with RAM and ROM**. The firmware runs from ROM and increments a counter in RAM.
2. Select **32 KiB RAM** and click **Browse memory…**. Watch address `$0200` change as the clock runs. The example clock requests 1 MHz. Lower its **Frequency** in the Inspector to follow single bus cycles.
3. Select the CPU and click **Instruction trace…** in the Inspector. Observe the loop's subroutine calls, memory operations, and returns. Pause to inspect the trace.

The [6502 reference](../MECHANICS.md#mos-6502) describes the memory map, bus timing, and a smaller ROM-only circuit.

### Try a serial peripheral

Open **File → Browse examples → Digital → Displays → UART keyboard and terminal**. Click the keyboard component and type. Characters appear on the terminal. Press **Shift+Esc** to release keyboard capture. To inspect the transmission, add the serial wire to the scope and choose **Decode → UART**. Click a decoded byte to locate it on the waveform.

## Measure an analog circuit

1. Open **File → Browse examples → Analog → RC filter with live scope**. The scope opens with input voltage **Vin** and output voltage **Vout**. Observe the output's attenuation and phase lag.
2. Use **Add signal…** in the scope toolbar to open the Inspector’s **Signals** tab. Search by label or part name, then add a voltage or branch current. You can also plot a measurement from the component Inspector or right-click a wire to plot its voltage.
3. Pause the simulation or use the scope’s **Freeze** control to examine a capture while simulation continues. Open **More (…) → Trigger settings…** to configure a trigger, or click **Measure** for statistics. Use **More (…) → Export CSV…** to save the recording.

For solver settings, analog signal display, and model coverage, see [Analog simulation](analog.md). For configurable device presets and their measurement conditions, see [Op-amp and semiconductor models](op-amp-models.md).

Open the [VGA ghosting example](../examples/vga-crt-ghosting.logicraft) to see
a delayed reflection on the analog CRT raster. The [VGA termination fixture](../examples/vga-termination.logicraft)
compares matched and mismatched cable loads on the scope.

## Build a reusable block

Select at least two digital components, then right-click the selection and choose **Create subcircuit…**. Name the block and review the names, directions, and widths of the inferred pins. The dialog reports an empty or repeated pin name and shows the name the block will get when the one you typed is taken. The block replaces the selection and keeps the boundary connected.

**Document subcircuits** at the top of the component library, under the **All** and **Circuits** filters, lists every definition stored in the document with its pin and instance counts. Click a row to place another instance. Right-click it to edit the definition, or to remove a definition that has no instances left.

Double-click a subcircuit to open its own group in the tab strip. Choose **Main circuit** or another group to switch contexts, and use **+** to add a view inside the active group. Switching groups keeps each group's views and edits. **Apply** updates every instance of an embedded definition and keeps the group open. Save the main circuit to write embedded changes to disk. **Save** in a linked subcircuit group writes its own file, and **Close** asks before discarding changes.

To see an instance's live signals in the parent simulation, right-click it and choose **Inspect in new view**. From that view, **Edit subcircuit** opens its editing group and **Show in parent** returns to the block. Use **Make unique** on a selected block to give that instance its own definition. In the definition editor, mark terminals as **Public pin** and mark labeled constants with **Expose value as parameter**.

For circuits saved separately, use **Insert subcircuit…** to pick one file, or open **Subcircuit library…** and choose a folder of native `.logicraft` files. Its subfolders are included, and each circuit is listed by its path inside the folder. Search by name or folder and click a result, or press Return for the first one, to place it. The folder is remembered across launches. [Subcircuit design and execution](subcircuits.md) [No folder](screenshots/subcircuit-library/library-no-folder.png) · [Folder with subfolders](screenshots/subcircuit-library/library-nested-folders.png) · [Search](screenshots/subcircuit-library/library-search-folder.png)

## Bring in an existing design

| Source | File to import |
| --- | --- |
| Digital | A circuit (`.dig`) or state machine (`.fsm`). Keep any referenced `.dig` files with the original project. |
| Logisim-evolution | A project (`.circ`). Files marked as saved by Logisim versions before 2.8 need to be opened and resaved in Logisim-evolution. |
| Falstad / CircuitJS1 | A plain-text circuit export. |

Use **File → Import…** and review the import report when it appears. Check component values, connections, and the expected outputs before saving the result as a new `.logicraft` file. The conversion leaves the original file intact. Check [import coverage](file-format.md#importers) for supported parts and settings.

To browse examples from an installed copy of Digital, open **File → Browse examples → Digital → Digital example library…** and choose the installation or its original examples folder. The browser lists a curated set of examples that import successfully. On macOS, Logicraft checks `/Applications/Digital/examples`. Set `DIGITAL_EXAMPLES` when launching to specify a different folder.

To browse the examples installed with CircuitJS1, open **File → Browse examples → Analog → CircuitJS1 example library…**. The library uses the titles and categories from CircuitJS1's menu file when available and uses filenames otherwise. It lists circuits whose components are all supported. An example opens as an untitled analog circuit, with an import report when the conversion changed something. On macOS, Logicraft checks `/Applications/CircuitJS1.app`. Set `CIRCUITJS_EXAMPLES` to the `circuits` folder to specify a different copy, or use **Choose folder…** with the application, the folder that holds `circuits`, or `circuits` itself.

## Report an alpha issue

Include your operating system and architecture, the build version or commit, and the steps that reproduce the behavior. If you can share the design, attach a small circuit that shows the issue. For import problems, include the source simulator version and the omission report. For simulation problems, include the expected result and relevant scope or Inspector readings.

[Workbench menu and example browser](../src/workbench/document.rs) · [Built-in digital examples](../crates/logicraft-circuit/src/examples.rs) · [Installed example discovery](../crates/logicraft-formats/src/example_catalog/mod.rs)
