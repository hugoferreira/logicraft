# Subcircuits

A subcircuit definition owns a digital schematic, its public pins, its symbol, and the settings it exposes. Each placement has its own wiring, setting overrides, and simulation state. Embedded definitions travel with the parent document. A saved circuit can also be placed from a file. [Native references](file-format.md#components)

## Create and reuse

- Select components and wires, then choose **Create subcircuit**. Preview the pins inferred from connected nets that cross the selection. Name the block and review the boundary before applying. Keep shared buses and tunnel connections intact. Replacing the selection takes one undo step.
- Place another instance from the document's reusable definitions. Place file-backed circuits from the library browser. Both use the same block and Inspector as the original instance.
- Extracted and unique definitions stay available in the document library after their last placement is removed. **Remove from document** in the row's context menu drops a definition that no component uses, as one undo step.
- Double-click a user subcircuit to open an independent group of views. **Apply** updates all instances of an embedded definition in one undo step, while **Save** writes a linked definition's file. Use **Inspect in new view** to see an instance's live signals or **Make unique** to give one instance an independent definition.
- A definition edited from inside another definition edit is revised for every instance in the document when the outer edit is applied, including instances outside the outer definition. A nested revision undone in the outer edit is not propagated.
- Extraction removes the wire stubs a cut leaves behind, centres the block on the selection where it covers no body and no wire, and routes each boundary connection around component bodies. A route meets a pin head-on through a one-step stub, and a branch joins the wire of its net, not the pin. Inferred terminals stand in a column beside the selection, each level with a pin it joins where the three-step pitch allows. A pair of tunnels is used only when no such route exists. The block is as wide as its longest pin names need. The results are checked against the [schematic lint rules](diagram-lint.md).

## Pins and settings

Give public pins durable identities independent of display names and layout. Preserve wires when a pin is renamed or moved. Report connections affected by changing a pin's direction or width, or by removing it. Keep existing documents readable, including designs whose ports are derived from labeled inputs and outputs.

Start with named, width-checked parameters that supply values to internal constant sources. The author declares each one and its default. The Inspector shows the effective value and permits an instance override. Parameters that alter topology need rules for reconciling the resulting pin changes before being offered.

A definition can be edited and run in its own workbench with controllable inputs. Reuse the same extraction, placement, definition revision, and parameter operations through MCP. Verify the window and tool paths against the same saved circuits and undo behavior. [MCP parity](https://github.com/hugoferreira/logicraft/issues/2) · [Circuit test vectors](https://github.com/hugoferreira/logicraft/issues/5)

## Execution

Preserve timestamped port transitions, state that affects future results, and anything a device does outside the block. Private clocks advance on their own schedule. On large digital hierarchies, the workbench publishes the root and active instance's nets when that selection is substantially smaller than a full snapshot. The simulator retains the full state and samples internal traces directly, including probes on closed instances.

The whole-block executor remains a separate prototype. Start with an eligible combinational block evaluated on input changes. Check known, unknown, floating, and conflicting values against the current flattened simulator. Compare port traces with the instance open and closed, and check a timed fixture with state before extending optimization to such blocks. Measure construction and steady-state cost separately. [Execution proposal](execute-mode.md) · [Execute prototype](https://github.com/hugoferreira/logicraft/issues/8)

On Apple silicon, the release benchmark with 256 instances of a 24-gate block measured a median of 8.32 µs per full snapshot and 1.67 µs per root-only snapshot, with 46 µs to prepare the set of 512 root nets. Each sample publishes a frame and reads one visible pin. Reproduce it with `cargo bench --locked -p logicraft-digital --bench kernels -- --subcircuit-snapshots`.
