# Proposed schematic lint rules

Status: fourteen rules are implemented. G1 (intersection only), G2, C1, and the error case of P5 are errors. C2, R5, R6, R7, R8, S7, A1, A2, O1, and O2 are warnings. `list_issues` also returns `layout_metrics`, the bends, crossings, and wire length of the schematic, so two layouts of one circuit can be compared. The MCP `list_issues` tool returns their findings under `layout`, and the extraction tests assert that generated circuits are clean under them. The other rules are proposals. [Lint](../crates/logicraft-schematic/src/lint.rs) · [MCP tools](mcp.md#tools)

The built-in examples were reworked against the rules. At this head they report nothing in 36 of 40 circuits. What remains: a wire that leaves a terminal sideways (R5), once each in the Bit selector, 2-to-4 decoder, and Tri-state buffer examples, where the terminal stands straight below or above the select pin, reviewed and left as a warning; and, in the Signal router, the PICK wire under the SEND terminal (G2, two segments) with four A1 and two A2 warnings, all removed by the layout in the change that moves the select pin to the body edge. A wire that reaches a select pin inside the body head-on is not a finding. Print the counts with `cargo test --release --locked --lib built_in_examples_are_linted -- --nocapture`.

A schematic is readable when every body, wire, and label can be identified without tracing or guessing, and when its alignment, spacing, and relative sizes show how the parts relate. The rules below turn both into checks over a `Circuit` and the bounding boxes its scene computes. Structural rules cover overlap, connectivity, routing, flow, and naming. Aesthetic rules cover alignment, grid position, spacing, hierarchy, and text. They apply to hand-drawn circuits, imported circuits, and circuits the editor generates, such as the definition and the parent that **Create subcircuit** writes. [Subcircuit extraction](subcircuits.md#create-and-reuse)

## Evidence

Twelve window captures of a one-bit full adder, taken on 1 December 2026 at 1440 × 900 points through the windowless MCP session, at `developer` commit 2b91711 plus the subcircuit interface changes then in progress. [Captures](screenshots/diagram-lint/)

| Short name | Capture | Shows |
| --- | --- | --- |
| Parent | [parent-after-extraction.png](screenshots/diagram-lint/parent-after-extraction.png) | The circuit after its five gates became a block, with a second instance |
| Definition | [definition-extracted.png](screenshots/diagram-lint/definition-extracted.png) | The full-adder definition that extraction wrote |
| Nested extraction | [definition-nested-extraction.png](screenshots/diagram-lint/definition-nested-extraction.png) | The same definition after a half adder was extracted inside it |
| Nested definition | [nested-definition.png](screenshots/diagram-lint/nested-definition.png), [nested-live-view.png](screenshots/diagram-lint/nested-live-view.png) | The half-adder definition, in the editor and in a live view |
| Old pitch | [definition-overlapping-terminals.png](screenshots/diagram-lint/definition-overlapping-terminals.png), [live-overlapping-terminals.png](screenshots/diagram-lint/live-overlapping-terminals.png) | A definition with terminals one grid step apart, before the pitch became two |
| Shorted fixture | [parent-shorted-before.png](screenshots/diagram-lint/parent-shorted-before.png), [parent-shorted.png](screenshots/diagram-lint/parent-shorted.png), [definition-shorted.png](screenshots/diagram-lint/definition-shorted.png), [live-shorted.png](screenshots/diagram-lint/live-shorted.png) | A parent whose auto-routed wires shorted several nets, and the definition extracted from it |
| Unwired fixture | [fixture-unwired-block.png](screenshots/diagram-lint/fixture-unwired-block.png) | A block that was never wired |

[full-adder.logicraft](screenshots/diagram-lint/full-adder.logicraft) is the native document of the Parent capture, with the embedded definitions. Coordinates quoted below as measured come from it or from the symbol sizes in the renderer. Other values were read from the pictures. [Symbol bounds](../src/render/paint/bounds.rs)

Two sources produced the defects.

- **Extraction.** The definition and parent written by **Create subcircuit**: terminal placement, block placement, wire attachment, and the tunnel fallback.
- **Fixture.** Circuits built for the captures through MCP.

A lint rule applies regardless of the source.

### After the first rules

The same steps with the implemented rules applied to extraction: [parent](screenshots/diagram-lint/after-parent.png), [definition](screenshots/diagram-lint/after-definition.png), and [nested extraction](screenshots/diagram-lint/after-nested-extraction.png). Structural problems 1 to 9, 11, and 12 no longer appear, and no tunnel is generated. Extraction also satisfies R5 and R6: a route leaves and reaches a pin through a stub one grid step long, the point in front of every pin is kept free for that stub, a later branch joins the wire and not the pin, a terminal is level with a pin it joins, and the cheapest clear route by length, bends, and crossings is taken over every pair of contact and join point. Still visible: one-step jogs where a terminal could not be levelled (V2), parallel wires one step apart (V3), and placeholder pin names (15).

### Reworked examples

Built-in examples after the rework against the rules: [Clocked ROM display](screenshots/diagram-lint/examples/clocked-rom-display.png), [Bit selector](screenshots/diagram-lint/examples/bit-selector.png), [Hex display through a tunnel](screenshots/diagram-lint/examples/hex-display-through-a-tunnel.png), [MOS 6502](screenshots/diagram-lint/examples/mos-6502.png), [4-bit counter](screenshots/diagram-lint/examples/4-bit-counter.png), [4-bit adder](screenshots/diagram-lint/examples/4-bit-adder.png), [NAND gate](screenshots/diagram-lint/examples/nand-gate.png), and the unchanged [Tri-state bus with pull-up](screenshots/diagram-lint/examples/tri-state-bus-with-pull-up.png).

One defect in the captures changed behaviour and is fixed. In Nested extraction, a generated wire ran along the edge of the Half adder block and joined its two output pins, because each boundary connection was routed before the block was in the circuit. Six of eight truth-table rows read unknown and `list_issues` reported nothing. Rule P5 describes the general case.

## Structural problems observed

| # | Problem | Seen in | Source |
| --- | --- | --- | --- |
| 1 | Terminal bodies overlap each other. Three outputs were stacked one grid step apart. | Old pitch | Extraction |
| 2 | Tunnel labels are printed on top of each other and cannot be read. | Shorted fixture, Nested extraction | Extraction |
| 3 | A tunnel sits on a gate pin, so its label covers the gate body. | Definition, Nested definition | Extraction |
| 4 | A label is partly hidden behind a block. | Parent, Nested extraction | Extraction |
| 5 | A wire is drawn through label text. | Parent, Definition | Extraction |
| 6 | The new block is placed on top of existing wires and junctions. | Parent | Extraction |
| 7 | Wire stubs end at nothing. The parent had six after one extraction. | Parent, Nested extraction | Extraction, fixture |
| 8 | Pin names are truncated inside the block (`Ci…`, `C…`). | Every capture with a block | Symbol sizing |
| 9 | The block is about 40 units wide beside terminals 110 units wide, so the hierarchy reads as a detail. | Parent | Symbol sizing |
| 10 | A terminal is flush against the gate it feeds, with no visible wire. | Definition | Extraction |
| 11 | A tunnel pair joins two points less than 150 units apart. | Definition, Nested definition | Extraction |
| 12 | A tunnel label repeats the name of the definition that contains it (`Full adder · B` inside Full adder). | Definition, Nested definition | Extraction |
| 13 | Inputs sit below or to the right of the parts they drive. | Nested definition | Extraction |
| 14 | Crossings and junctions are hard to tell apart, and some crossings are avoidable. | Definition, Nested extraction | Extraction, fixture |
| 15 | Public pins carry placeholder names (`Out 1`, `Out 2`). | Nested definition, Shorted fixture | Extraction |
| 16 | A component label collides with a neighbouring wire or label. | Nested definition | Extraction |
| 17 | A block has no pins, or an instance has no connections. | Unwired fixture, Parent (second instance) | Fixture |
| 18 | Every net reads unknown or conflicting. | Shorted fixture | Fixture |
| 19 | The circuit covers under a third of the canvas, off centre, with long detours. | Parent, Unwired fixture | Layout |

## Aesthetic problems observed

Coordinates are in circuit units. "Measured" values come from the native document or the renderer's symbol sizes.

| # | Problem | Seen in | Principle | Basis |
| --- | --- | --- | --- | --- |
| V1 | A terminal sits one to four grid steps off the only pin it connects to, so the wire needs a jog. Input B at y = 100 against block pin B at y = 80. Sum at y = 120 against the XOR output at y = 40. | Parent, Definition, Nested definition | Alignment | Measured |
| V2 | Wire jogs are exactly one grid step long. | Parent, Nested definition, Shorted fixture | Alignment, rhythm | Measured, except the fixture |
| V3 | Parallel wires of different nets run one grid step apart, for up to ten steps. | Parent | Rhythm | Measured |
| V4 | Block pins are one grid step apart. Gate pins and terminals are two. | Every capture with a block | Grid position, repetition | Measured |
| V5 | Collinear segments of different nets end one grid step apart and read as one broken line. | Parent, Nested definition | Grid position, proximity | Measured |
| V6 | A wire runs along a pin column and over the pins of other components. In the Definition, one segment at x = −140 passes the B pin, the Cin pin, and three tunnel anchors. | Definition, Parent | Grid position, figure and ground | Measured |
| V7 | The channel between the terminal column and the first gate column is two grid steps wide and carries up to three vertical segments, all on pin columns. Extraction places terminals two steps outside the selection. | Nested definition | Whitespace | Measured |
| V8 | A terminal stack is not centred on the pins it connects to. The input stack of the Definition is centred at y = 40 and the pins it drives at y = 127. | Definition, Nested definition | Balance | Measured |
| V9 | A terminal is nearer to an unrelated part than to its own driver. Out 2 is 45 units from the XOR output and 146 from the AND output that drives it. | Nested definition | Proximity | Measured |
| V10 | The gaps on the two sides of the block are unequal: 10 grid steps to the inputs, 27 to the outputs. | Parent, Unwired fixture | Balance | Parent measured |
| V11 | Pitch varies within a column and between columns. Inputs at y = 0, 100, 300 and outputs at y = 40, 200. | Parent, Unwired fixture | Rhythm, repetition | Parent measured |
| V12 | Terminal bodies 34 units tall at a pitch of two grid steps are 6 units apart and read as one table. | Definition, Shorted fixture | Whitespace | Measured |
| V13 | The block ranks below the leaf parts: 50 × 62 units against terminals of about 115 × 34. | Parent | Hierarchy | Block measured |
| V14 | Tunnel labels outweigh the logic. One label is 134 units wide beside 60-unit gates, and the Old pitch definition has 13 tunnels for 3 gates. | Old pitch, Definition | Hierarchy | Measured |
| V15 | Every tunnel faces the same way, on a source or a sink, so the label lies over its own wire or the gate it feeds. | Parent, Definition | Label placement | Measured |
| V16 | Block titles, terminal names, gate designators, and tunnel labels share one type size. | Nested definition | Type scale | Estimated |
| V17 | Block pin names are 6 to 7 pixels tall when the circuit is fitted to the window. | Parent | Type scale | Estimated |
| V18 | Junction dots and pin end markers are nearly the same size. | Definition | Emphasis | Estimated |
| V19 | Detached tunnels are staggered by about three grid steps. | Old pitch | Alignment | Estimated |

Not violated in the captures: every coordinate in the native document is a multiple of the grid step, no component is rotated, gate and block labels sit above their bodies, gates of the same stage share a column in the Definition, and colour encodes signal state only.

## Rules

Lengths are in grid steps, `g`, of 20 units. A body is the bounding box of a component without its label. Levels: an **error** makes part of the schematic unreadable or electrically ambiguous, a **warning** makes it harder to read, and **info** is a style note.

### Geometry

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| G1 | Bodies do not overlap | No two bodies intersect, and the gap between them is at least 1g. | Error | 1, 6 |
| G2 | Wires stay out of bodies | A wire segment meets a body only at one of that component's pins. | Error | 6 |
| G3 | Labels are not occluded | A label box intersects no other label, no body, and no wire. | Error | 2, 3, 4, 5, 16 |
| G4 | Pin names fit | A pin name is drawn in full inside its symbol. | Warning | 8 |
| G5 | Symbols are sized for their pins | A block is at least 1g tall per pin on its longer side and wide enough for the longest pin names on both sides. | Warning | 8, 9 |
| G6 | Connections are visible | Two connected pins of different components are joined by a wire of at least 1g. | Warning | 10 |

### Connectivity

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| C1 | Wires end on something | Every wire end touches a pin, another wire end, or a tunnel. | Error | 7 |
| C2 | Pins are connected or marked unused | Every pin has a wire, another pin, or a no-connect marker on it. The supply pins of a chip package, drawn for reference, are exempt. The built-in examples mark each unused pin. | Warning | 17 |
| C3 | Blocks have an interface | A subcircuit instance has at least one pin. | Warning | 17 |
| C4 | Nets have one driver | A net has at most one driver that cannot go high-impedance. `list_issues` reports this today. | Error | 18 |

### Routing

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| R1 | Tunnels are a last resort | A tunnel pair is used only when its ends are more than 15g apart or no route with two bends avoids other contacts. | Warning | 11 |
| R2 | Tunnels keep clear of pins | A tunnel is at least 2g from the pins of other components, and its label points away from bodies. | Error | 3 |
| R3 | Crossings are limited and unambiguous | Crossings number at most half the nets. Three segments that meet carry a junction dot. No four-way junctions. | Warning | 14 |
| R5 | Wires meet pins head-on | The segment that ends on a pin runs along the pin's outward direction, the side of the body the pin is on. A pin on the left edge is entered from the left, never from above or below. | Warning | V6 |
| R6 | Pins are not junctions | At most one wire end touches a pin. A net that fans out branches on the wire, at least 1g from the pin. A pull resistor, whose one pin sits on the wire it pulls, is exempt from R5 and R6. | Warning | V6 |
| R7 | A net does not cross itself | Two wires joined end to end into one group do not cross. A crossing means a branch went around its own trunk when it could have joined it. | Warning | None in the first captures |
| R8 | Equivalent gate inputs can avoid a crossing | An input feed crosses the final approach to another input of the same AND, NAND, OR, NOR, XOR, or XNOR gate. A clear local detour can exchange the pins and remove the crossing. The finding names the pin indices used by `get_circuit`. | Warning | Carry OR in the authored full adder |
| S7 | Wires keep clear of bodies | A wire that does not end on a pin of a body runs at least 1g from it. Reported when more than 1g of the wire is closer. | Warning | Clocked ROM display example |
| R4 | Routes are direct | A connection between two pins has at most two bends and is at most 1.5 times their Manhattan distance. | Warning | 19 |

### Flow

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| F1 | Signals run left to right | For at least 90% of connections outside feedback loops, the driving pin is not to the right of the pins it drives. | Warning | 13 |
| F2 | The interface is on the edges | Public inputs sit on the left edge of a definition's bounding box and public outputs on the right. | Warning | 13 |
| F3 | Terminals are evenly spaced | Public terminals on one edge share an x coordinate and a constant pitch of at least 2g. | Warning | 1 |

### Naming

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| N1 | Names do not repeat their scope | A tunnel label does not begin with the name of the definition that contains it. | Warning | 12 |
| N2 | Pins have real names | A public pin name does not match `In N` or `Out N`. | Info | 15 |
| N3 | Labels identify one thing | Two public pins do not share a name. Tunnels that share a label are one net by definition, so overprinted tunnel labels fall under G1. | Error | 2 |

### Layout

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| L1 | The circuit is compact | After fitting, the circuit covers at least 40% of the shorter canvas side, and no part is more than 20g from every other part. | Info | 19 |

### Alignment

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| A1 | A terminal is level with its pin | A terminal that joins one pin facing it shares that pin's coordinate across the flow axis, at any offset. Not reported when the level position would leave less than 1g to another body. | Warning | V1 |
| A2 | No near-miss alignment | Two terminals of one kind that share part of a row do not differ in y, and two that share part of a column within 10g do not differ in x. A terminal level with its pin is exempt. | Warning | V11, V19 |
| A3 | Stages share a column | Parts at the same logic depth from the inputs share an x anchor. | Info | None observed |
| A4 | Terminal stacks are centred | The centroid of a terminal column is within 2g, across the flow axis, of the centroid of the pins it connects to. | Warning | V8 |

### Grid position

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| P1 | Everything is on the grid | Every anchor, pin, and wire end is a multiple of 1g. | Warning | None observed |
| P2 | One pin pitch | Adjacent pins on one side of a symbol are 2g apart, subcircuit blocks included. | Warning | V4, and the cause of V3 |
| P3 | Parallel wires keep their distance | Parallel segments of different nets that overlap by 2g or more are at least 2g apart. | Warning | V3 |
| P4 | Collinear nets are separated | Collinear segments of different nets have at least 2g between their nearest ends. | Warning | V5 |
| P5 | Wires stay off pins and pin columns | No segment interior contains a pin. No segment longer than 1g is collinear with a component's pin column within that body's extent plus 1g. | Error for a pin in the interior, warning otherwise | V6 |

### Spacing

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| S1 | No short jogs | No segment of 1g or less lies between two bends, or between a bend and a pin. | Warning | V2 |
| S2 | Gaps are balanced | For a part connected on both sides, the larger horizontal gap to its neighbours is at most twice the smaller. | Info | V10 |
| S3 | One pitch per column and per circuit | Bodies of one kind in a column have constant pitch, and the input and output columns use the same pitch. F3 covers public terminals on one edge. | Info | V11 |
| S4 | Channels fit their wires | The gap between adjacent pin columns is at least (t + 1)g for t cross-flow segments routed between them, and at least 3g. | Warning | V7 |
| S5 | Stacked bodies have clear space | Bodies stacked in a column are at least 1g apart. With 34-unit terminals this needs a pitch of 3g. | Warning | V12 |
| S6 | The nearest neighbour is a relative | The pin of another component nearest to a terminal is on the terminal's net. | Warning | V9 |

### Supply symbols

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| O1 | Supply symbols follow convention | A ground symbol is below its pin and a power symbol above it. | Warning | Clocked ROM display and counter examples |
| O2 | Supply symbols are local | A supply symbol is within 4g of a pin it serves. | Warning | Clocked ROM display and counter examples |

### Hierarchy and text

| ID | Rule | Criterion | Level | Problems |
| --- | --- | --- | --- | --- |
| H1 | Containers outrank leaves | A subcircuit body has at least twice the area of the largest terminal or gate body in the circuit. | Warning | V13 |
| H2 | Annotations are subordinate | Distinct tunnel labels number at most a quarter of the nets, and no tunnel label is wider than 4g. | Warning | V14 |
| T1 | Tunnels face free space | A tunnel label extends away from the pin's component and does not lie on a segment of its own net. Source and sink tunnels are mirrored. | Warning | V15 |
| T2 | Type scale follows role | Block title ≥ terminal name ≥ part designator > tunnel and pin-name text. | Info | V16 |
| T3 | Text is legible when fitted | At the zoom that fits the circuit in a reference window, the smallest text is at least 9 pixels. | Info | V17 |
| E1 | Junctions outweigh pin markers | A junction dot is at least three wire strokes wide and 1.5 times a pin marker. | Info | V18 |

T2 and E1 depend on renderer constants. Each needs one renderer test, not a check per circuit.

## Bends

A bend is not a defect by itself: a net that fans out needs them. Two cases are treated differently.

- **Avoidable bends are warnings.** A1 reports the two bends between a terminal and the one pin it faces, because moving the terminal removes both. S1 would report a jog of one grid step.
- **Every other bend is a cost.** `layout_metrics` counts bends, crossings, and wire length. Extraction scores a route the same way: its length, two grid steps for each bend, and four for each crossing.

## Principles without a rule

- **Repetition.** Equal things are drawn equally: one pin pitch for every symbol class, one pitch for every terminal column, one layout for two instances of a structure. P2 and S3 cover parts of it.
- **Stability across edits.** A generated edit leaves unchanged parts in place and does not raise the number of findings. This compares two states, so it is a test on the generator, not a rule on one circuit.

## Conflicts between rules

| Rules | Conflict | Proposed resolution |
| --- | --- | --- |
| G1, F3 | Terminal bodies are 34 units tall. A 2g pitch leaves a 6-unit gap, below the 1g that G1 asks for. | Done in extraction, which uses 3g. The implemented G1 reports intersections only; the 1g clearance moves to S5. F3 should read 3g. |
| G2, P5 | G2 permits a wire that meets a body at one of its pins, including a wire that runs over two pins of one block. | P5 takes precedence: a pin in a segment interior is an error. |
| A1, F3, S3 | Levelling each terminal with its pin gives the stack the pitch of the pins, which is not constant. | A1 for a terminal with one connection, constant pitch otherwise. |
| A1, A2 | A one-step offset between two gates can be what makes the wire between them straight. | Pin alignment outranks body alignment. |
| A1, S1, R3 | Removing a jog by moving a terminal can add a crossing. | State a cost order before implementing a router that optimises for them. |
| P3, S4, S2, L1 | Wider wire spacing and channels enlarge the drawing, against compactness. | Measure L1 after the spacing rules are satisfied. |
| H1, G5 | With a 2g pin pitch and full pin names, a block may already outrank its neighbours. | Re-evaluate H1 after G5 and P2. |
| H2, R1 | Every tunnel pair can satisfy R1 while the circuit exceeds the share in H2. | H2 reports the circuit, R1 the pair. |
| P5, extraction | The two-bend router puts one leg on the column of an endpoint, so most generated routes fail P5. | Offset the trunk by one track, which needs the channel width from S4. |

## Open questions

- The thresholds in R1, R3, R4, F1, L1, A1, A2, A4, S2, S4, H1, H2, T3, and E1 are estimates. Measure each rule against the built-in examples and the imported corpora, and set the threshold where well-drawn circuits pass. [Reference corpora](development.md#tests-and-benchmarks)
- F1 and F2 assume the left-to-right convention. Imported circuits that use rotated parts or top-to-bottom buses may need the rules scoped to generated circuits.
- G3 depends on rendered text size, which varies with zoom for some labels. Evaluate it at the default zoom.
- P2 fails imported 74xx packages and Digital or CircuitJS1 symbols that use a one-step pin pitch by design. Scope it to native symbols or report it once per symbol kind.
- P3 and P4 fail buses and ribbon-style routes, which are dense on purpose. Exempt segments that carry bits of one bus.
- A2, A3, and S3 assume parts are grouped by depth. Hand-drawn circuits group by function, and feedback paths and flip-flops have no single depth. Keep them at info and scope A3 to generated layouts.
- A4 and S2 fail circuits that are asymmetric for a reason, such as fan-out to distant stages.
- H1 cannot be met by a block with one or two pins without padding, and has nothing to compare against in a circuit made only of blocks.
- T3 depends on the window size. Fix a reference window, as G3 fixes the zoom.
- Feedback loops are exempt from F1. The rule needs a definition of a feedback edge that matches the simulator's.

## Order of work

1. Done: G1, G2, C1, C2, the error case of P5, R5, R6, R7, S7, A1, A2, O1, and O2, reported through `list_issues`, and extraction made clean under them. R8 also reports a safe swap of equivalent gate inputs. G3 is covered only where a tunnel label is involved, because the label is part of the tunnel's bounds. R2 no longer arises in the fixture because no tunnel is generated.
2. G3 for component names, which needs their label boxes, and N3.
3. P2 for subcircuit blocks. The default block layout puts pins one grid step apart, and changing it moves the pins of every existing instance, so it needs a migration or a per-definition setting.
4. Show the findings in the window, beside conflict navigation.
5. Calibrate and add the threshold rules, the aesthetic warnings first: S1, P3, A1, and the warning case of P5 for runs longer than the single step R5 covers.
