//! Tool definitions and the instructions every client receives.
use serde_json::{Value, json};
use solidcraft_mcp_server::{Effect, object, string, tool};

pub const INSTRUCTIONS: &str = "Logicraft is a schematic editor and simulator for digital and analog circuits, and these \
tools drive it: with its window open the person watches each change, otherwise a session without a window runs the same \
editor. Every edit is one step in the editor's undo history.\n\n\
Model: a circuit is digital or analog, never both. Components are addressed by index in `get_circuit`; indices above a \
removed component shift down. Coordinates are integers on a 20-unit grid, x to the right and y down. A component's `at` is \
its anchor; each pin has its own position in `pins`. Wires are straight segments between two points and \
connect only at their ends: to a pin at the same point, or to another wire that ends there. Two wires that cross stay \
separate. The editor makes every contact a junction: when an edit puts a pin or a wire end on the middle of a wire, it \
splits that wire there, so a new wire or a part that touches a wire is connected to it. `connect` and `add_wires` return \
`warnings` when a route joins a net other than the ones it starts and ends on.\n\n\
Build: `list_components` gives the kinds, `describe_component` every property and pin of one kind. Place parts with \
`add_components` (the reply gives each pin position), then join pins with `connect`, which accepts \
{\"component\": index, \"pin\": name} endpoints, or with `add_wires` for an exact route. Component properties use the native file \
format's names; `update_component` changes them. `move_items` moves or rotates parts and stretches their wires.\n\n\
Verify: `list_issues` reports conflicts, width mismatches, unsupported parts and solver errors. For a digital circuit use \
`set_inputs` and `read_signals`, or `truth_table` for combinational logic; clocked circuits advance with `step`, `press` on \
a clock, or `wait` while running. For an analog circuit `read_signals` gives node voltages and part readings. \
`scope_configure` selects signals, `scope_control` sets triggers and capture options, and `scope_read` reads waveforms \
and measurements. `screenshot` shows the window.\n\n\
Files: `open_circuit` reads Logicraft, Digital, Logisim-evolution and CircuitJS1 files, `save_circuit` writes the native \
format. Tools that replace the open circuit refuse while it has unsaved edits unless `discard_changes` is true.";

fn integer(description: &str) -> Value {
    json!({"type": "integer", "description": description})
}

fn boolean(description: &str) -> Value {
    json!({"type": "boolean", "description": description})
}

fn list(description: &str, items: Value) -> Value {
    json!({"type": "array", "description": description, "items": items})
}

fn choice(description: &str, options: &[&str]) -> Value {
    json!({"type": "string", "description": description, "enum": options})
}

fn any_object(description: &str) -> Value {
    json!({"type": "object", "description": description})
}

fn indices(description: &str) -> Value {
    list(description, json!({"type": "integer"}))
}

const ENDPOINT: &str = "[x, y], or {\"component\": index, \"pin\": pin name or pin index}";
const DISCARD: &str = "Replace the open circuit even though it has unsaved edits";

fn endpoint(description: &str) -> Value {
    json!({
        "description": format!("{description}: {ENDPOINT}"),
        "anyOf": [{"type": "array"}, {"type": "object"}],
    })
}

/// Every tool, as `tools/list` serves it.
pub fn definitions() -> Vec<Value> {
    vec![
        tool(
            "get_status",
            "Get status",
            "The open circuit and its simulation: title, file, domain, unsaved edits, counts, whether it runs, solver \
             settings, conflicts, and the active view.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "model_library",
            "Manage analog model libraries",
            "List, create, import, export and reload saved model libraries. Save a new preset, revise an existing preset by its family, ID and revision, or apply a saved preset to an analog component as one circuit edit.",
            object(json!({
                "action": choice("List by default", &["list", "create", "import", "export", "reload", "save_preset", "apply_preset"]),
                "library": string("Library name, case-insensitive. Omit for the catalog listing"),
                "path": string("Path for import or export. Export requires an absolute path and replaces the destination file"),
                "name": string("Name of the saved preset"),
                "family": choice("Model family for filtering, applying, or revising. Also selects the default model for a new preset", &["opAmp", "diode", "bjt", "mosfet"]),
                "preset_id": integer("ID to apply or revise, as returned by the library listing"),
                "revision": integer("Expected current revision when revising"),
                "component": integer("Component to apply the preset to, or source of the effective settings to save"),
                "model": any_object("Native preset fields, as returned by list. Supply enabledEffects and parameters, with family and optional negative polarity"),
                "offset": integer("First library or preset in the page, zero-based"),
                "limit": integer("Page size, 64 by default and at most 128"),
                "show": boolean("Show Model Libraries in the attached window after the operation succeeds"),
            }), &[]),
            Effect::Files,
        ),
        tool(
            "new_circuit",
            "New circuit",
            "Start an empty digital or analog circuit, replacing the open one.",
            object(
                json!({
                    "domain": choice("Simulation domain (default digital)", &["digital", "analog"]),
                    "discard_changes": boolean(DISCARD),
                }),
                &[],
            ),
            Effect::Replaces,
        ),
        tool(
            "open_circuit",
            "Open or import a circuit",
            "Open a .logicraft file, or import a Digital (.dig, .fsm), Logisim-evolution (.circ) or CircuitJS1 text file. \
             An import opens untitled and returns what the conversion left out.",
            object(
                json!({
                    "path": string("Absolute path of the file"),
                    "discard_changes": boolean(DISCARD),
                }),
                &["path"],
            ),
            Effect::Files,
        ),
        tool(
            "save_circuit",
            "Save the circuit",
            "Write the circuit as a native .logicraft file. Without `path` it saves to the file it was opened from.",
            object(
                json!({"path": string("Absolute path to save to; .logicraft is added when it has no extension")}),
                &[],
            ),
            Effect::Files,
        ),
        tool(
            "list_examples",
            "List examples",
            "The example circuits of File → Browse examples, with the ids `open_example` takes.",
            object(
                json!({
                    "source": choice(
                        "builtin (default), or the examples of an installed Digital or CircuitJS1",
                        &["builtin", "digital-library", "circuitjs-library"],
                    ),
                    "query": string("Words the title or category must contain"),
                    "limit": integer("Most examples to return (default 200)"),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "open_example",
            "Open an example",
            "Open an example circuit, replacing the open one. Analog examples start running with their scope traces.",
            object(
                json!({
                    "id": string("An id from list_examples"),
                    "discard_changes": boolean(DISCARD),
                }),
                &["id"],
            ),
            Effect::Replaces,
        ),
        tool(
            "get_circuit",
            "Read the circuit",
            "The components and wires of the visible circuit. Each component has its index, its native properties \
             (those that differ from the defaults), and the position and name of every pin, with its direction in a \
             digital circuit. Wires are \
             [x1, y1, x2, y2].",
            object(
                json!({
                    "components": indices("Only these component indices (default all)"),
                    "wires": boolean("Include the wires (default true)"),
                    "all_properties": boolean("Include properties that are at their default"),
                    "document": boolean("Return the whole native .logicraft document as text instead"),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "list_components",
            "List the component library",
            "The kinds of component the library offers for a domain, by category, with what each does. A query also \
             searches the 74xx chips.",
            object(
                json!({
                    "query": string("Words the name, kind or category must contain"),
                    "domain": choice("Default: the domain of the open circuit", &["digital", "analog"]),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "describe_component",
            "Describe a component kind",
            "Every property of one kind at its default, in the names `add_components` and `update_component` take, and \
             its pins for a part at [0, 0].",
            object(
                json!({
                    "kind": string("A kind from list_components, such as and, dFlipFlop or analog.resistor"),
                    "builtin": string("With kind subcircuit: the 74xx chip number"),
                }),
                &["kind"],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "add_components",
            "Place components",
            "Place components as one undoable edit. Each is a native component object: `kind`, `at` [x, y], and any \
             properties, for example {\"kind\": \"and\", \"at\": [200, 0], \"inputs\": 3}, \
             {\"kind\": \"subcircuit\", \"at\": [0, 0], \"builtin\": \"7400\"}, or \
             {\"kind\": \"subcircuit\", \"at\": [0, 0], \"file\": absolute path}. Use `definition` with a name from `subcircuit` for an embedded definition. A part without `label` gets the \
             label the library gives it, such as I1 for the first input. Returns each new index with its pin positions.",
            object(
                json!({"components": list("Component objects", json!({"type": "object"}))}),
                &["components"],
            ),
            Effect::Edits,
        ),
        tool(
            "update_component",
            "Change a component's properties",
            "Set native properties of one component as one undoable edit: label, at, rotation (quarter turns 0 to 3), \
             and any property `describe_component` lists. null restores a default. Wires on pins that move follow \
             them.",
            object(
                json!({
                    "component": integer("Component index"),
                    "set": any_object("Properties to set, for example {\"label\": \"CLK\", \"frequency\": 4}"),
                }),
                &["component", "set"],
            ),
            Effect::Edits,
        ),
        tool(
            "move_items",
            "Move or rotate components and wires",
            "Move components and wires together by an offset, rotate them a quarter turn about their centre, or both. \
             Wires attached to the moved items stretch to stay connected, as when dragging.",
            object(
                json!({
                    "components": indices("Component indices"),
                    "wires": indices("Wire indices"),
                    "dx": integer("Offset to the right, in grid units of 20"),
                    "dy": integer("Offset downward"),
                    "rotate": choice("Quarter turn", &["clockwise", "counterclockwise"]),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "remove_items",
            "Delete components and wires",
            "Delete components and wires as one undoable edit. Wires attached to a deleted component stay.",
            object(
                json!({
                    "components": indices("Component indices"),
                    "wires": indices("Wire indices"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "duplicate_items",
            "Duplicate components and wires",
            "Copy components and wires at an offset. Returns the indices of the copies.",
            object(
                json!({
                    "components": indices("Component indices"),
                    "wires": indices("Wire indices"),
                    "dx": integer("Offset to the right (default 20)"),
                    "dy": integer("Offset downward (default 20)"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "clipboard",
            "Copy, cut, or paste a circuit selection",
            "Copy or cut component and wire indices, or use the current selection. Copy and cut return a portable \
             fragment with resolved subcircuit definitions embedded. Paste it into a circuit of the same domain, \
             optionally centred near a world point, and receive the inserted component and wire indices. Cut and \
             paste are each one undoable edit.",
            object(
                json!({
                    "action": choice("Clipboard operation", &["copy", "cut", "paste"]),
                    "components": indices("Copy or cut these component indices"),
                    "wires": indices("Copy or cut these wire indices"),
                    "fragment": string("Paste this fragment returned by copy or cut"),
                    "at": list("Paste near this world point [x, y]. Omit to offset by one grid cell", json!({"type": "integer"})),
                }),
                &["action"],
            ),
            Effect::Edits,
        ),
        tool(
            "connect",
            "Wire pins together",
            "Draw a wire for each link between two endpoints, routed with one bend as the wire tool does. An endpoint \
             that lies on an existing wire joins it. The reply carries `warnings` when a route joins a pin or wire of \
             another net, which shorts the two.",
            object(
                json!({
                    "links": list(
                        "Links to draw",
                        json!({
                            "type": "object",
                            "properties": {
                                "from": endpoint("Start"),
                                "to": endpoint("End"),
                                "bend": choice("Which leg comes first (default horizontalFirst)", &["horizontalFirst", "verticalFirst"]),
                                "via": list("Corner points to pass through instead of one bend", json!({"type": "array"})),
                            },
                            "required": ["from", "to"],
                        }),
                    ),
                }),
                &["links"],
            ),
            Effect::Edits,
        ),
        tool(
            "add_wires",
            "Draw wire paths",
            "Draw wires along exact paths as one undoable edit. Each path is a list of two or more endpoints; \
             consecutive points should share x or y.",
            object(
                json!({"paths": list(&format!("Paths; each point is {ENDPOINT}"), json!({"type": "array"}))}),
                &["paths"],
            ),
            Effect::Edits,
        ),
        tool(
            "replace_circuit",
            "Replace the circuit's contents",
            "Replace every component, wire, embedded definition and the symbol with a native .logicraft document, as \
             one undoable edit. The domain must match the open circuit.",
            object(
                json!({"document": json!({
                    "description": "The native document, as text or as an object",
                    "anyOf": [{"type": "string"}, {"type": "object"}],
                })}),
                &["document"],
            ),
            Effect::Edits,
        ),
        tool(
            "set_chip_layout",
            "Edit the chip pin layout",
            "How this circuit is drawn when used as a subcircuit (File → Chip pin layout): turn the dual in-line \
             package on or off and number its pins. Returns the resulting pin table.",
            object(
                json!({
                    "enabled": boolean("Draw the circuit as a chip package"),
                    "pin_count": integer("Pins of the package (even)"),
                    "width": integer("Body width in grid cells"),
                    "pin_spacing": integer("Grid cells between pins"),
                    "pins": list(
                        "Pin numbers of inputs, outputs and clocks",
                        json!({
                            "type": "object",
                            "properties": {"component": {"type": "integer"}, "number": {"type": "integer"}},
                            "required": ["component", "number"],
                        }),
                    ),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "subcircuit",
            "Create, inspect, or edit subcircuit definitions",
            "List embedded definitions and parameters, or extract components and wires into a block. `preview` shows the inferred ports before extraction. Edit opens a definition draft for the ordinary workbench tools. Apply saves it to the shared definition in one edit. Cancel drops the draft. Make unique embeds a separate definition for one instance. Set library remembers a folder of native circuits and library searches it for files to place.",
            object(
                json!({
                    "action": choice("Default: list", &["list", "extract", "edit", "apply", "cancel", "make_unique", "library", "set_library"]),
                    "components": indices("For extract, component indices. Omitting both lists uses the selection."),
                    "wires": indices("For extract, wire indices"),
                    "preview": boolean("Preview extraction without changing the document"),
                    "name": string("Name of the extracted definition"),
                    "port_names": list("Optional replacement names in the order returned by preview", json!({"type": "string"})),
                    "component": integer("Subcircuit instance for edit or make_unique"),
                    "definition": string("An embedded definition name for edit, in place of a component index"),
                    "folder": string("Absolute local folder for set_library"),
                    "query": string("File name search for library"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "undo",
            "Undo",
            "Undo the last edits, the person's or these tools'.",
            object(json!({"steps": integer("Edits to undo (default 1)")}), &[]),
            Effect::Edits,
        ),
        tool(
            "redo",
            "Redo",
            "Redo edits that were undone.",
            object(json!({"steps": integer("Edits to redo (default 1)")}), &[]),
            Effect::Edits,
        ),
        tool(
            "set_simulation",
            "Run, pause and configure the simulation",
            "Run or pause the simulation, restart it from its initial state, and choose the solver: the digital \
             execution kernel, or the analog integration method and time step (saved with the circuit).",
            object(
                json!({
                    "running": boolean("true runs, false pauses"),
                    "restart": boolean("Reset the simulation to its initial state"),
                    "kernel": choice("Digital execution kernel", &["changedSignals", "combinationalPlan", "fullScan"]),
                    "integration": choice("Analog integration method", &["trapezoidal", "backwardEuler", "hybrid"]),
                    "step_ns": integer("Analog time step in nanoseconds, 1 to 10,000,000"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "step",
            "Step the simulation",
            "Pause and advance: one analog time step, or one edge on every digital clock, per count.",
            object(json!({"count": integer("Steps to take (default 1)")}), &[]),
            Effect::Edits,
        ),
        tool(
            "wait",
            "Let the simulation run",
            "Wait while the simulation runs in real time, then return its status. Use it to let clocks tick or an \
             analog circuit settle.",
            object(
                json!({"ms": integer("Milliseconds to wait, up to 30000 (default 250)")}),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "set_inputs",
            "Set digital inputs",
            "Set the live value of inputs and DIP switch banks, as clicking them does. A live value is not saved with \
             the circuit and returns to the stored one when the simulation restarts. The stored starting value is the \
             `initial` property, set with `update_component`.",
            object(
                json!({
                    "values": list(
                        "Inputs to set",
                        json!({
                            "type": "object",
                            "properties": {
                                "component": {"type": "integer"},
                                "value": {"description": "A number, a number as text such as \"0x1F\", or \"Z\" to disconnect"},
                            },
                            "required": ["component", "value"],
                        }),
                    ),
                }),
                &["values"],
            ),
            Effect::Edits,
        ),
        tool(
            "press",
            "Press a control",
            "Operate a control as a click on the canvas does: press or release a button, pulse a clock, toggle a \
             one-bit input, flip one DIP switch or keypad key (`bit`), or throw an analog switch.",
            object(
                json!({
                    "component": integer("Component index"),
                    "action": choice("Default click: press and release", &["click", "press", "release"]),
                    "bit": integer("The switch of a DIP bank or the key of a keypad"),
                }),
                &["component"],
            ),
            Effect::Edits,
        ),
        tool(
            "type_text",
            "Type on a keyboard or terminal",
            "Type text on a keyboard component or a terminal with a transmit pin, as keyboard capture does.",
            object(
                json!({
                    "component": integer("Component index"),
                    "text": string("Text to type; \\n is Return"),
                }),
                &["component", "text"],
            ),
            Effect::Edits,
        ),
        tool(
            "read_signals",
            "Read live signals",
            "Live values from the simulation. Digital: the value of components (default: every input, output and \
             clock) and of the net at any point. Analog: part readings, branch currents and pin voltages of \
             components (default: meters and probes), and the voltage at any point.",
            object(
                json!({
                    "components": indices("Component indices"),
                    "points": list(&format!("Points to probe; each is {ENDPOINT}"), json!({})),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "read_display",
            "Read a display",
            "What a display component shows: the text of a terminal, or the pixels of an LED matrix or screen.",
            object(
                json!({
                    "component": integer("Component index"),
                    "colors": boolean("Include pixel RGB colours. For a large CRT frame, give a row."),
                    "row": integer("CRT row to read, zero based"),
                }),
                &["component"],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "list_issues",
            "List problems",
            "Problems in the circuit: conflicting drivers, width mismatches, oscillation, unusable subcircuits, \
             unsupported parts, analog solver errors and floating nodes.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
        tool(
            "model_curve",
            "Read analog model characteristic curves",
            "Read the Inspector's characteristic curves for a configurable op-amp or semiconductor. The reply \
             lists the applicable plots, condition keys, units, ranges, and curve samples. In a window-attached \
             session, `show` opens the component's Inspector with the requested plot and conditions.",
            object(
                json!({
                    "component": integer("Analog component's index"),
                    "plot": string("Plot ID from the reply. Omit for the Inspector's default plot"),
                    "conditions": any_object("Preview condition IDs and values in the units listed in the reply"),
                    "reference": boolean("Include and show the datasheet overlay when available"),
                    "show": boolean("Show the preview in the attached window (default false)"),
                }),
                &["component"],
            ),
            Effect::Edits,
        ),
        tool(
            "truth_table",
            "Compute the truth table",
            "The truth table of a combinational digital circuit, over its labelled inputs and outputs.",
            object(
                json!({
                    "limit": integer("Most rows to return (default 256)"),
                    "show": boolean("Also open the truth table panel in the window"),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "scope_configure",
            "Configure the scope",
            "Open or close the scope and choose what it records. Digital: inputs, outputs and clocks are recorded \
             automatically, `add` records the net at a point, and `remove` drops one added net. Analog: `add` plots a voltage (`at`, optionally \
             `minus` another point) or a component's branch `current`, up to four traces.",
            object(
                json!({
                    "open": boolean("Open or close the scope"),
                    "add": list(
                        "Traces to add",
                        json!({
                            "type": "object",
                            "properties": {
                                "at": endpoint("Point whose net or voltage is recorded"),
                                "minus": endpoint("Analog: record the voltage of `at` minus this point"),
                                "current": {"type": "integer", "description": "Analog: component whose current is recorded"},
                                "label": {"type": "string"},
                            },
                        }),
                    ),
                    "remove": indices("Trace channels to remove: an analog slot, or a digital added-net channel"),
                    "clear": boolean("Remove every analog trace"),
                    "depth": integer("Digital: samples of history to keep, 2 to 2048"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "scope_control",
            "Control scope capture",
            "Read or change the open scope's capture settings. Freeze holds the displayed capture while the simulation runs. \
             Trigger settings are updated together and single captures can be rearmed.",
            object(
                json!({
                    "mode": choice("Acquisition mode", &["live", "auto", "normal", "single"]),
                    "channel": integer("Trigger channel from scope_configure; digital channels must be one-bit"),
                    "edge": choice("Trigger slope", &["rising", "falling", "either"]),
                    "level": {"type": "number", "description": "Analog trigger level in the channel's units"},
                    "hysteresis": {"type": "number", "description": "Analog hysteresis band in the channel's units, 0 to 1,000,000"},
                    "samples": integer("Trigger record length, from 2 to the scope capacity, or 0 for automatic"),
                    "pretrigger": integer("Percentage of the record before the trigger, 0 to 90"),
                    "holdoff_ms": {"type": "number", "description": "Minimum interval between triggers in simulation milliseconds, 0 to 60,000"},
                    "rearm": boolean("Arm a single trigger for the next edge"),
                    "frozen": boolean("Freeze the current capture or resume following new samples"),
                    "persistence": choice("How long earlier sweeps are displayed", &["off", "fade", "hold"]),
                    "clear_persistence": boolean("Clear earlier displayed sweeps"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "scope_view",
            "Navigate the scope",
            "Read or change the visible sample interval, signal visibility, A/B cursors, digital axis and docking. \
             Sample indices start at zero in the current stored frame. Panning and placing cursors can freeze it.",
            object(
                json!({
                    "zoom": choice("Zoom once, or fit the full capture", &["in", "out", "fit"]),
                    "pan": integer("Samples to pan after zooming. Negative pans earlier, positive pans later"),
                    "visible_channels": indices("Exactly the channels to display, using scope_configure IDs"),
                    "cursor_a": integer("Frame sample index for cursor A"),
                    "cursor_b": integer("Frame sample index for cursor B"),
                    "clear_cursors": boolean("Clear A and B before placing any requested cursors"),
                    "axis": choice("Digital horizontal axis", &["auto", "time", "updates"]),
                    "floating": boolean("Float or dock the scope in a window-attached session"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "scope_read",
            "Read the scope capture",
            "The scope's current live, frozen or triggered recording: the latest rows, per-channel measurements \
             (frequency, duty, min, max, mean, RMS), \
             the CSV or VCD export as text or written to `path`, and UART, I²C or SPI bytes decoded from digital \
             channels.",
            object(
                json!({
                    "format": choice("Default rows", &["rows", "measurements", "csv", "vcd"]),
                    "last": integer("Latest samples to return or measure (default 64 for the capture, all for a visible or cursor interval)"),
                    "range": choice("Read the capture (default), the visible interval, or the inclusive A/B interval", &["capture", "visible", "cursors"]),
                    "path": string("Absolute path to write a csv or vcd export to"),
                    "decode": json!({
                        "type": "object",
                        "description": "Decode a serial protocol from one-bit digital channels",
                        "properties": {
                            "protocol": {"type": "string", "enum": ["uart", "i2c", "spi"]},
                            "data": {"type": "integer", "description": "Data channel"},
                            "clock": {"type": "integer", "description": "Clock channel (I²C, SPI)"},
                            "select": {"type": "integer", "description": "Active-low chip select channel (SPI)"},
                            "baud": {"type": "integer", "description": "UART baud rate (default 9600)"},
                            "falling": {"type": "boolean", "description": "SPI: sample on the falling edge"},
                            "lsb_first": {"type": "boolean", "description": "SPI: least significant bit first"},
                        },
                        "required": ["protocol", "data"],
                    }),
                }),
                &[],
            ),
            Effect::Files,
        ),
        tool(
            "memory_read",
            "Read a memory",
            "Words of a ROM, RAM or register file as hexadecimal, with the address of the last write.",
            object(
                json!({
                    "component": integer("Component index"),
                    "start": integer("First address (default 0)"),
                    "count": integer("Words to read (default 64, at most 4096)"),
                }),
                &["component"],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "memory_write",
            "Write a memory",
            "Write words into a ROM or RAM from `start`. A ROM write, or a RAM write with `startup`, edits the \
             circuit; another RAM write patches the running memory.",
            object(
                json!({
                    "component": integer("Component index"),
                    "start": integer("First address (default 0)"),
                    "words": json!({
                        "description": "Hexadecimal words as text (\"A9 01 8D\", with count*word runs) or as an array",
                        "anyOf": [{"type": "string"}, {"type": "array"}],
                    }),
                    "file": string("Absolute path of a binary file, for 8-bit memories"),
                    "startup": boolean("RAM: save the words as startup data"),
                }),
                &["component"],
            ),
            Effect::Files,
        ),
        tool(
            "cpu_trace",
            "Trace a 6502",
            "Start the instruction trace of a 6502 and read the latest executed instructions, disassembled.",
            object(
                json!({
                    "component": integer("The processor to trace; omit to read the running trace"),
                    "last": integer("Latest instructions to return (default 32)"),
                    "stop": boolean("Stop tracing"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "find_component",
            "Find components in the active view",
            "Search component labels and types in the active circuit or read-only subcircuit view. All \
             case-insensitive words must match. Returns matching indices in circuit order. Use `set_view` \
             with `focus_component` to select and centre a match.",
            object(
                json!({
                    "query": string("Words to match. Empty returns all components"),
                    "offset": integer("Skip this many matches (default 0)"),
                    "limit": integer("Most matches to return (default 64, maximum 4096)"),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "next_conflict",
            "Jump to the next conflicting net",
            "Select, centre, and highlight the next conflicting net in a top-level digital circuit view. \
             Uses the window’s conflict cursor and wraps after the last conflict. Returns a null point when \
             the circuit has no conflicting nets.",
            object(json!({}), &[]),
            Effect::Edits,
        ),
        tool(
            "set_view",
            "Change the view",
            "What the window shows: the selection, the active tab (0 is the circuit; `open_subcircuit` opens a \
             read-only tab inside a subcircuit), zoom, panels, the analysis panel and the active tool. Returns the \
             view state.",
            object(
                json!({
                    "select": json!({
                        "type": "object",
                        "description": "Select these items; empty lists clear the selection",
                        "properties": {
                            "components": {"type": "array", "items": {"type": "integer"}},
                            "wires": {"type": "array", "items": {"type": "integer"}},
                        },
                    }),
                    "tab": integer("Tab to switch to"),
                    "focus_component": integer("Select and centre this component in the active tab after any other view changes"),
                    "open_subcircuit": integer("Component whose definition opens in a tab"),
                    "close_tab": boolean("Close the active tab"),
                    "fit": boolean("Fit the circuit in the canvas"),
                    "show_symbol_labels": boolean("Show automatic names on digital gates, clocks and speakers"),
                    "zoom": json!({"type": "number", "description": "Zoom factor, 1 is actual size"}),
                    "center": json!({"type": "array", "description": "Circuit point [x, y] to centre on"}),
                    "analysis": choice("Analysis panel", &["scope", "truth", "none"]),
                    "inspector": choice("Inspector tab", &["properties", "signals"]),
                    "tool": choice("Canvas tool", &["select", "wire", "pan"]),
                    "panels": json!({
                        "type": "object",
                        "description": "Show or hide panels: library, inspector, status, map, controls",
                    }),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "screenshot",
            "Take a screenshot",
            "A picture of the whole window as it is now: canvas, library, inspector and any open analysis panel.",
            object(
                json!({
                    "path": string("Absolute path to also save the PNG to"),
                    "width": json!({"type": "number", "description": "Width in points (default 1440)"}),
                    "height": json!({"type": "number", "description": "Height in points (default 900)"}),
                    "scale": json!({"type": "number", "description": "Pixels per point, 0.5 to 3 (default 1)"}),
                    "fit": boolean("Fit the circuit in the canvas first"),
                }),
                &[],
            ),
            Effect::Files,
        ),
    ]
}
