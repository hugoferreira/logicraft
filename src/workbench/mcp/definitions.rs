//! Tool definitions and the instructions every client receives.
use super::view::{ELECTRON_DISPLAY, VOLTAGE_DISPLAY, background_id};
use crate::render::paint::CanvasBackground;
use crate::workbench::analog_ui::ELECTRON_SPEED;
use serde_json::{Value, json};
use solidcraft_mcp_server::{Effect, object, string, tool};
use std::sync::OnceLock;

fn signal_probe_schema() -> Value {
    object(
        json!({
            "components": component_refs("Components in the active scope"),
            "points": list(&format!("Points to probe; each is {ENDPOINT}"), json!({})),
            "wire_currents": list("Analog wire-current probes. Choose a wire index from get_circuit and a point on that wire.",
                object(json!({"wire": integer("Wire index"),
                    "at": list("Integer circuit coordinates [x, y]", json!({"type": "integer"}))}),
                    &["wire", "at"])),
        }),
        &[],
    )
}

pub const INSTRUCTIONS: &str = "Logicraft is a schematic editor and simulator for digital and analog circuits, and these \
tools drive it: with its window open the person watches each change, otherwise a session without a window runs the same \
editor. Every edit is one step in the editor's undo history.\n\n\
Model: a circuit is digital or analog, never both. Components are addressed by index in `get_circuit`; indices above a \
removed component shift down. A unique component label is also a reference. Read digital connections with `netlist`. Coordinates are integers on a 20-unit grid, x to the right and y down. A component's `at` is \
its anchor; each pin has its own position in `pins`. Wires are straight segments between two points and \
connect only at their ends: to a pin at the same point, or to another wire that ends there. Two wires that cross stay \
separate. The editor makes every contact a junction: when an edit puts a pin or a wire end on the middle of a wire, it \
splits that wire there, so a new wire or a part that touches a wire is connected to it. `connect` and `add_wires` return \
`warnings` when a route joins a net other than the ones it starts and ends on.\n\n\
Build: `author` previews a digital schematic from named components and nets. `list_components` gives the kinds, `describe_component` the applicable properties and pins of one or more kinds. Place parts with \
`add_components` (the reply gives each pin position), then join pins with `connect`, which accepts \
{\"component\": index, \"pin\": name} endpoints, or with `add_wires` for an exact route. Component properties use the native file \
format's names; `update_component` changes them.\n\n\
Layout: prefer `arrange` to move, align or distribute digital components. A move uses a direction and a step count. \
Use `move_items` for exact offsets or rotation: dx and dy are circuit units, and one grid step is 20 units.\n\n\
Verify: `list_issues` reports conflicts, width mismatches, unsupported parts and solver errors. For a digital circuit use \
`set_inputs` and `read_signals`, or `truth_table` for combinational logic; clocked circuits advance with `step`, `press` on \
a clock, or `wait` while running. Use `stimulus` for ordered input changes, selected clock edges, and observations. For an analog circuit `read_signals` gives node voltages and part readings. \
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

fn component_ref(description: &str) -> Value {
    json!({"description":description, "anyOf":[{"type":"integer"},{"type":"string"},{
        "type":"object", "properties":{"path":{"type":"array"},"label":{"type":"string"},"index":{"type":"integer"}}
    }]})
}

fn component_refs(description: &str) -> Value {
    list(description, component_ref("Component index, unique label, or {path, label} reference"))
}

fn page(description: &str) -> Value {
    let mut schema = object(
        json!({
            "offset": integer("First zero-based index (default 0)"),
            "limit": integer("Number of items, from 1 to 4096 (default 128)"),
        }),
        &[],
    );
    schema["description"] = json!(description);
    schema
}

const ENDPOINT: &str = "[x, y], or {\"component\": index, unique label, or scoped reference, \"pin\": pin name or pin index}";
const DISCARD: &str = "Replace the open circuit even though it has unsaved edits";

fn endpoint(description: &str) -> Value {
    json!({
        "description": format!("{description}: {ENDPOINT}"),
        "anyOf": [{"type": "array"}, {"type": "object"}],
    })
}

fn links_schema() -> Value {
    list(
        "Links to draw",
        json!({
            "type": "object",
            "properties": {
                "from": endpoint("Start"),
                "to": endpoint("End"),
                "bend": choice("Route automatically or pick the first leg (default horizontalFirst)", &["horizontalFirst", "verticalFirst", "auto"]),
                "via": list("Corner points to pass through instead of one bend", json!({"type": "array"})),
            },
            "required": ["from", "to"],
        }),
    )
}

/// Every tool, as `tools/list` serves it.
pub fn definitions() -> Vec<Value> {
    catalog().to_vec()
}

// With T tools, maximum name length L, and a matching schema of size S,
// lookup takes O(T × L + S) time and O(1) scratch, plus O(S) for the reply.
pub(crate) fn tool_definition(name: &str) -> Option<Value> {
    catalog()
        .iter()
        .find(|tool| tool["name"].as_str() == Some(name))
        .cloned()
}

// Build once in O(B) time with O(B) retained space for B total schema bytes.
// Subsequent calls borrow the catalog in O(1) time and space.
fn catalog() -> &'static [Value] {
    static TOOLS: OnceLock<Vec<Value>> = OnceLock::new();
    TOOLS.get_or_init(build_catalog)
}

fn build_catalog() -> Vec<Value> {
    let mut tools = vec![
        tool(
            "get_status",
            "Get status",
            "The open circuit and its simulation: title, file, domain, unsaved edits, counts, whether it runs, solver \
             settings, conflicts, and the active view. sample_current indicates whether simulation fields are available.",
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
            "set_example_folder",
            "Choose an installed example folder",
            "Select the Digital or CircuitJS1 installation or examples folder for this session. Use list_examples again after selecting a folder.",
            object(
                json!({
                    "source": choice("Installed example library", &["digital-library", "circuitjs-library"]),
                    "path": string("Absolute path of the installation or examples folder"),
                }),
                &["source", "path"],
            ),
            Effect::Files,
        ),
        tool(
            "quit",
            "Quit the workbench",
            "Schedule the workbench to close and return an acknowledgement. Shutdown follows a short grace \
             period, so send this as a standalone request. Refuses while the circuit has unsaved edits \
             unless `discard_changes` is true, and while a definition draft is open.",
            object(
                json!({
                    "discard_changes": boolean("Close even though the circuit has unsaved edits"),
                }),
                &[],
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
                    "component_page": page("Read a range of components instead of listing explicit indices"),
                    "wires": boolean("Include the wires (default true)"),
                    "wire_page": page("Read a range of wires. Add the response's wire_offset to the array index to get the circuit index."),
                    "all_properties": boolean("Include properties that are at their default"),
                    "document": boolean("Return the whole native .logicraft document as text instead"),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "netlist",
            "Inspect electrical connectivity by scope",
            "List digital nets with terminal references, drivers, loads, bus widths, aliases, and hierarchy.              Driver and load entries index the terminals array. Use a named pin anchor for one net. Geometry is optional.",
            object(json!({
                "path": list("Subcircuit instance labels or indices from root, default active view", component_ref("Subcircuit instance")),
                "anchor": endpoint("Named pin in the requested scope"),
                "geometry": boolean("Include pin coordinates"),
                "offset": integer("First returned net"),
                "limit": integer("Maximum number of nets, default 128"),
            }), &[]),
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
            "Describe one or more component kinds",
            "Applicable native property names, types, choices, bounds and defaults, and pins for a part at [0, 0]. Use kind for the legacy single-part reply or kinds for compact descriptions in request order.",
            object(
                json!({
                    "kind": string("A kind from list_components, such as and, dff or analog.resistor"),
                    "builtin": string("With kind subcircuit: the 74xx chip number"),
                    "kinds": list("One to 64 kind strings or {kind, builtin} objects", json!({
                        "anyOf": [{"type": "string"}, object(json!({
                            "kind": {"type": "string"}, "builtin": {"type": "string"},
                        }), &["kind"])]
                    })),
                }),
                &[],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "author",
            "Author a digital schematic from named components and nets",
            "Preview a schematic from native component kinds and named terminals. Components each have an id, kind, and optional row, column, or at placement. Nets each have an id and a list of component-and-pin references. Use pin auto on interchangeable gate inputs to let the router choose their order. Apply with the returned expected_revision after reviewing the draft.",
            object(json!({
                "components":list("Parts with an id, kind, optional placement and native properties", json!({"type":"object"})),
                "nets":list("Named nets connecting component IDs and pins", object(json!({
                    "id":string("Unique net ID"),
                    "pins":list("Terminals on this net", object(json!({
                        "component":string("Declared component ID"),
                        "pin":{"description":"Pin name or index. Omit for a one-pin component. Use the string auto to delegate an AND, NAND, OR, NOR, XOR or XNOR input; name the output explicitly."},
                    }), &["component"])),
                }), &["id","pins"])),
                "column_gap":integer("Minimum gap between columns in grid steps, default 5"),
                "row_gap":integer("Gap between rows in grid steps, default 5"),
                "discard_changes":boolean(DISCARD),
                "expected_revision":string("Apply the verified draft only if previewed at this revision"),
            }), &["components","nets"]),
            Effect::Edits,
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
                    "component": component_ref("Component in the active view"),
                    "set": any_object("Properties to set, for example {\"label\": \"CLK\", \"frequency\": 4}"),
                }),
                &["component", "set"],
            ),
            Effect::Edits,
        ),
        tool(
            "move_items",
            "Move or rotate components and wires",
            "Move components and wires by an offset, rotate them a quarter turn, or do both in one undoable edit. \
             Wires attached to the moved items stretch to stay connected, as when dragging.",
            object(
                json!({
                    "components": component_refs("Components in the active view"),
                    "wires": indices("Wire indices"),
                    "dx": integer("Horizontal offset in circuit units (20 units per grid step)"),
                    "dy": integer("Vertical offset in circuit units (positive down)"),
                    "rotate": choice("Quarter turn", &["clockwise", "counterclockwise"]),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "arrange",
            "Align, distribute or move components",
            "Arrange digital components without coordinates. Align anchors in a horizontal row (same y) or vertical column (same x). \
             Distribute anchors along the given axis between the two outermost components, on the grid. \
             Move the group in a direction by grid steps. Reroutes attached wires, rejects connectivity changes or new layout errors, \
             and applies the whole operation as one undoable edit.",
            object(
                json!({
                    "components": component_refs("Individual components to arrange"),
                    "groups": list("Groups to move together while retaining internal offsets", component_refs("Components in one group")),
                    "action": choice("Diagram command", &["align", "distribute", "move"]),
                    "axis": choice("Axis for align or distribute", &["horizontal", "vertical"]),
                    "anchor": component_ref("For align: component that stays put, default first selection"),
                    "spacing": choice("For distribute: equal anchor spacing or equal visual gaps", &["anchors", "gaps"]),
                    "direction": choice("Direction for move", &["left", "right", "up", "down"]),
                    "steps": integer("For move: number of grid steps, default 1"),
                    "include_tunnels": boolean("Include tunnels directly attached to each selected group"),
                    "preview": boolean("Return a draft, layout metrics and revision without changing the document"),
                    "expected_revision": string("Apply only at the revision returned by preview"),
                    "quality": object(json!({
                        "max_added_crossings": integer("Upper limit on added wire crossings"),
                        "max_added_bends": integer("Upper limit on added wire bends"),
                        "max_added_wire_length": integer("Upper limit on added wire length in circuit units"),
                        "max_added_warnings": integer("Upper limit on added layout warnings"),
                    }), &[]),
                }),
                &["action"],
            ),
            Effect::Edits,
        ),
        tool(
            "remove_items",
            "Delete components and wires",
            "Delete components and wires as one undoable edit. Wires attached to a deleted component stay.",
            object(
                json!({
                    "components": component_refs("Components in the active view"),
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
                    "components": component_refs("Components in the active view"),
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
             another net, which shorts the two. For digital circuits, require_clean checks the candidate first and returns applied=false and diagnostics if any findings would remain.",
            object(
                json!({
                    "links": links_schema(),
                    "require_clean": boolean("Apply the batch only if the candidate has no connectivity, electrical, or layout findings"),
                }),
                &["links"],
            ),
            Effect::Edits,
        ),
        tool(
            "reroute",
            "Preview or replace digital net routes",
            "Choose existing wired nets by one pin or wire endpoint each. Replacement links must preserve the existing terminal connections. Omit expected_revision to preview paths and diagnostics. Supply the preview revision to apply a connectivity-preserving replacement in one undoable edit. Electrical diagnostics use the candidate circuit's initial digital simulation state.",
            object(json!({
                "nets": list("One pin or wire endpoint per selected net", endpoint("Net anchor")),
                "links": links_schema(),
                "expected_revision": string("Preview revision to apply, or omit for preview"),
                "require_clean": boolean("Also require the candidate to have no electrical or layout findings"),
            }), &["nets", "links"]),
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
             one undoable edit. The domain must match the open circuit. Absolute file links resolve directly. \
             Relative links use the saved circuit's folder.",
            object(
                json!({"document": json!({
                    "description": "The native document, as text or as an object",
                    "anyOf": [{"type": "string"}, {"type": "object"}],
                })}),
                &["document"],
            ),
            Effect::Files,
        ),
        tool(
            "wiring",
            "Convert an analog wire or apply a wiring preset",
            "Convert an ideal wire into a physical wire at the same endpoints, or apply an Inspector preset to a physical wire or cable. Each change is one undoable edit. Presets preserve length and pin positions.",
            object(
                json!({
                    "action": choice("Wiring operation", &["convert", "wire_preset", "cable_preset"]),
                    "wire": integer("Convert the ideal wire at this index from get_circuit"),
                    "component": integer("Apply a preset to this physical wire, cable, or distributed cable component"),
                    "material": choice("Wire conductor", &["copper", "aluminium"]),
                    "awg": integer("Wire gauge, an even number from 10 to 30 AWG"),
                    "cable": choice("Belden cable model", &crate::analog::wiring::CABLES.each_ref().map(|preset| preset.number)),
                }),
                &["action"],
            ),
            Effect::Edits,
        ),
        tool(
            "set_chip_layout",
            "Edit the chip pin layout",
            "Read or edit how the circuit is drawn as a subcircuit (File → Chip pin layout). Enable the dual in-line \
             package before changing dimensions or pins. Disabling it preserves pin assignments. With no arguments, \
             returns the pin table without an edit.",
            object(
                json!({
                    "enabled": boolean("Draw the circuit as a chip package"),
                    "auto_number": boolean("Run Auto-number before applying any explicit settings or pin numbers"),
                    "pin_count": integer("Even package pin count from 2 to 2048"),
                    "width": integer("Body width from 2 to 100 grid cells"),
                    "pin_spacing": integer("Pin spacing from 1 to 16 grid cells"),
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
            "List embedded definitions with their ports, parameters, instance counts and removal eligibility. Define embeds a self-contained native document without loading linked files, and can place an instance in the same edit. Extract groups existing components and wires into a block. `preview` shows the inferred ports before extraction. Edit opens a definition draft for the ordinary workbench tools. Apply saves it to the shared definition in one edit. Cancel drops the draft. Open document opens a linked file or a standalone copy of an embedded definition in place of the current document. Make unique embeds a separate definition for one instance. `remove_definition` removes an unused embedded definition by name as one undoable edit. Set library remembers a folder of native circuits and library searches it for files to place.",
            object(
                json!({
                    "action": choice("Default: list", &["list", "define", "extract", "edit", "apply", "cancel", "open_document", "make_unique", "remove_definition", "library", "set_library"]),
                    "components": indices("For extract, component indices. Omitting both lists uses the selection."),
                    "wires": indices("For extract, wire indices"),
                    "preview": boolean("Preview extraction without changing the document"),
                    "name": string("Name of the extracted or directly embedded definition"),
                    "document": {"description": "Self-contained digital native document for define, as text or as an object", "anyOf": [{"type": "string"}, {"type": "object"}]},
                    "at": list("For define, [x, y] to place one instance", json!({"type": "integer"})),
                    "label": string("Optional label of the placed instance for define"),
                    "port_names": list("Optional replacement names in the order returned by preview", json!({"type": "string"})),
                    "component": integer("Subcircuit instance for edit, open_document, or make_unique"),
                    "discard_changes": boolean("Allow open_document to replace a circuit with unsaved edits"),
                    "definition": string("Embedded definition name for edit or remove_definition"),
                    "folder": string("Absolute local folder for set_library"),
                    "query": string("Search file names and relative paths in the library"),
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
             execution kernel, or the analog integration method and time step (saved with the circuit). \
             Read or change the display refresh rate without changing the simulation speed.",
            object(
                json!({
                    "running": boolean("true runs, false pauses"),
                    "restart": boolean("Reset the simulation to its initial state"),
                    "kernel": choice("Digital execution kernel", &["changedSignals", "combinationalPlan", "fullScan"]),
                    "integration": choice("Analog integration method", &["trapezoidal", "backwardEuler", "hybrid"]),
                    "step_ns": integer("Analog time step in nanoseconds, 1 to 10,000,000"),
                    "display_refresh_hz": integer("Display refresh in Hz (15, 30, 60, or 120)"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "step",
            "Step the simulation",
            "Pause and advance one analog time step or one edge per count. Digital steps normally advance every clock. Specify a clock to advance only that clock, optionally counting rising or falling edges. Intermediate opposite edges still propagate. Observe reads the resulting frame.",
            object(
                json!({
                    "count": integer("Steps or matching clock edges to take (default 1)"),
                    "clock": component_ref("One-bit digital clock index in the active view"),
                    "edge": choice("Edges to count on the selected clock (default either)", &["rising", "falling", "either"]),
                    "observe": signal_probe_schema()
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "stimulus",
            "Run a digital stimulus and watch sequence",
            "Validate then run up to 128 ordered rows of input changes and clock edges. Each row can override the default watch and returns its completed transition.",
            object(json!({
                "observe": signal_probe_schema(),
                "steps": list("Rows with values, an optional clock and edge, and an optional watch override",
                    object(json!({
                        "values": list("Digital input values", object(json!({
                            "component":component_ref("Input reference"),
                            "value": {"description":"Digital value or Z"}
                        }), &["component","value"])),
                        "clock":component_ref("Clock in the active scope"),
                        "edge":choice("Clock transition", &["either","rising","falling"]),
                        "observe":signal_probe_schema(),
                    }), &[])),
            }), &["steps"]),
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
            "Set digital inputs and DIP banks in order. Remembered DIP positions are saved as one undoable edit. \
             Other values are live and reset to their startup settings when the simulation restarts.",
            object(
                json!({
                    "values": list(
                        "Inputs in the active tab. A public subcircuit input follows its parent.",
                        json!({
                            "type": "object",
                            "properties": {
                                "component": component_ref("Input reference"),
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
             one-bit input, flip a DIP switch or bus keypad bit, tap, hold or release a tone keypad key, or throw \
             an analog switch. Digital buttons also work in the active subcircuit instance.",
            object(
                json!({
                    "component": integer("Index of the control in the active view"),
                    "action": choice("Default click: press and release", &["click", "press", "release"]),
                    "bit": integer("DIP switch index or keypad key: 0–9 for digits, 10 for *, 11 for #. A tone keypad release can omit it."),
                }),
                &["component"],
            ),
            Effect::Edits,
        ),
        tool(
            "type_text",
            "Type on a keyboard or terminal",
            "Type text on a keyboard or transmitting terminal. PS/2 and matrix mode support the printable US layout. Use press_key for named keys and shortcuts.",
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
            "press_key",
            "Send a keystroke to a keyboard or terminal",
            "Press and release a named key with optional modifiers. Supported keys depend on the keyboard mode. Use type_text for printable characters over UART.",
            object(
                json!({
                    "component": integer("Keyboard or transmitting terminal component index"),
                    "key": string("Key name, for example ArrowUp, Enter, F1, C, or Slash"),
                    "modifiers": object(json!({
                        "shift": boolean("Hold Shift"),
                        "ctrl": boolean("Hold Control"),
                        "alt": boolean("Hold Alt"),
                        "super": boolean("Hold the left GUI key on PS/2"),
                    }), &[]),
                }),
                &["component", "key"],
            ),
            Effect::Edits,
        ),
        tool(
            "read_signals",
            "Read live signals",
            "Live values from the simulation in the active tab. Digital: the value of components (default: every input, output and \
             clock) and of the net at any point. Analog: part readings, branch currents and pin voltages of \
             components (default: meters and probes), point voltages, and current along a selected wire.",
            signal_probe_schema(),
            Effect::ReadOnly,
        ),
        tool(
            "mount_sd_image",
            "Insert an SD card image",
            "Authorize the SD card in the active circuit view to read and write its configured image. An optional path chooses the image on an editable card. The simulator opens or creates the file on the first card command that needs it.",
            object(
                json!({
                    "component": integer("SD card index in the active view"),
                    "path": string("Absolute image path to set on an editable card. Omit to insert the existing path."),
                }),
                &["component"],
            ),
            Effect::Files,
        ),
        tool(
            "read_display",
            "Read a display",
            "What a display component shows: the text of a terminal, or the pixels of an LED matrix or screen.",
            object(
                json!({
                    "component": integer("Component index"),
                    "colors": boolean("Include RGB colours. For a large CRT or LED matrix, request a row to limit the reply."),
                    "row": integer("Zero-based CRT or LED matrix row. A matrix reply contains just that row's text, optional colours, and lit-pixel count."),
                }),
                &["component"],
            ),
            Effect::ReadOnly,
        ),
        tool(
            "list_issues",
            "List problems",
            "Problems in the circuit: conflicting drivers, width mismatches, oscillation, unusable subcircuits, \
             unsupported parts, analog solver errors and floating nodes. `layout` lists readability findings of a \
             digital schematic by rule: overlapping bodies (G1), a wire through a body or a tunnel label (G2), a \
             wire end without a connection (C1), a pin left open without a no-connect marker (C2), a pin under a wire (P5), a wire that meets a pin from the side \
             (R5), several wires ending on one pin (R6), a net that crosses its own wire (R7), a crossing avoidable by swapping equivalent gate inputs (R8), \
             a wire closer than a grid step to a body (S7), a terminal off the axis of its pin (A1), terminals almost aligned (A2) and a \
             supply symbol that is turned or far from its pin (O1, O2). Each has a level of error or warning. \
             `layout_metrics` counts bends, crossings and wire length.",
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
            "The truth table of the active digital view. In a subcircuit it uses the public ports and the instance's \
             configured parameters.",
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
            "export_truth_table",
            "Export a truth table as CSV",
            "Write the complete digital truth table to a CSV file with the desktop column and row order.",
            object(json!({"path": string("Absolute CSV destination. Replaces the file on success.")}), &["path"]),
            Effect::Files,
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
                    "source": endpoint("Pin or point already recorded by the scope, instead of a channel number"),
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
            "export_memory",
            "Export a memory range",
            "Write consecutive words of the memory in the active view. 8-bit words are raw bytes. Other widths use one hexadecimal word per line.",
            object(json!({
                "component": integer("Component index in the active view"),
                "start": integer("First address (default 0)"),
                "count": integer("Positive number of words to export"),
                "path": string("Absolute destination. Replaces the file on success."),
            }), &["component", "count", "path"]),
            Effect::Files,
        ),
        tool(
            "memory_write",
            "Write a memory",
            "Write words into a ROM or RAM from `start`. A ROM write, or a RAM write with `startup`, edits an \
             editable circuit. Other RAM writes patch the running memory in the active view, including a subcircuit instance.",
            object(
                json!({
                    "component": integer("Memory component index in the active view"),
                    "start": integer("First address (default 0)"),
                    "words": json!({
                        "description": "Hexadecimal words as text (\"A9 01 8D\", with count*word runs) or as an array",
                        "anyOf": [{"type": "string"}, {"type": "array"}],
                    }),
                    "file": string("Absolute binary file path for an 8-bit memory. The data must fit at the starting address."),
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
            "set_audio_capture",
            "Set speaker capture",
            "Enable or disable recent speaker capture in a session without a window. Capture uses the simulation and opens no playback device.",
            object(json!({"enabled": boolean("Whether to capture speaker audio")}), &["enabled"]),
            Effect::Edits,
        ),
        tool(
            "export_audio",
            "Export recent speaker audio",
            "Save up to 30 seconds of recent speaker audio as a WAV file, using the same audio monitor as the desktop Inspector.",
            object(json!({"path": string("Absolute destination WAV path")}), &["path"]),
            Effect::Files,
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
            "view_tabs",
            "Manage workbench view tabs",
            "List, rename, duplicate or close a view tab. Duplicating selects a new tab with the source's \
             camera, selection and subcircuit. Closing a background tab preserves the active view. Returns \
             ordered titles and the zero-based active index.",
            object(
                json!({
                    "action": choice("List by default", &["list", "rename", "duplicate", "close"]),
                    "tab": integer("Zero-based tab to change. Omit to use the active tab"),
                    "title": string("A single-line title when renaming. Empty uses Untitled view"),
                }),
                &[],
            ),
            Effect::Edits,
        ),
        tool(
            "next_conflict",
            "Jump to the next conflicting net",
            "Select, centre, and highlight the next conflicting net in the active digital view. Uses the window’s \
             cursor and wraps after the last conflict. Returns a null point when the view has no conflicts. \
             A live subcircuit reply also includes the instance path.",
            object(json!({}), &[]),
            Effect::Edits,
        ),
        tool(
            "set_view",
            "Change the view",
            "What the window shows: the selection, the active tab (0 is the circuit; `open_subcircuit` opens a \
             read-only tab inside a subcircuit), zoom, panels, canvas display options, the analysis panel and \
             the active tool. Returns the view state.",
            object(
                json!({
                    "select": json!({
                        "type": "object",
                        "description": "Select all or select explicit items; empty lists clear the selection",
                        "properties": {
                            "all": boolean("Select every component and wire in the resulting tab. Omit components and wires when true"),
                            "components": {"type": "array", "items": {"type": "integer"}},
                            "wires": {"type": "array", "items": {"type": "integer"}},
                        },
                    }),
                    "tab": integer("Tab to switch to"),
                    "focus_component": component_ref("Select and centre this component in the active tab after any other view changes"),
                    "open_subcircuit": component_ref("Component whose definition opens in a tab"),
                    "close_tab": boolean("Close the active tab"),
                    "fit": boolean("Fit the circuit in the canvas"),
                    "show_symbol_labels": boolean("Show automatic names on digital gates, clocks and speakers"),
                    "thick_bus_wires": boolean("Draw multibit digital wires with a thicker stroke"),
                    "show_bus_widths": boolean("Mark digital bus widths with a slash and bit count"),
                    "canvas_background": choice("Canvas background", &CanvasBackground::OPTIONS.map(|(background, _)| background_id(background))),
                    "analog_display": object(
                        json!({
                            "mode": choice("Analog signal display", &[VOLTAGE_DISPLAY, ELECTRON_DISPLAY]),
                            "show_voltage": boolean("Show voltage colours alongside moving electrons"),
                            "speed": {"type": "number", "description": "Electron animation speed multiplier",
                                "minimum": ELECTRON_SPEED.start(), "maximum": ELECTRON_SPEED.end()},
                        }),
                        &[],
                    ),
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
            "A picture of the whole window as it is now: canvas, library, inspector and any open analysis panel. \
             The scaled image must fit the graphics device’s texture and readback limits.",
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
        tool(
            "keyboard_shortcuts",
            "List keyboard shortcuts",
            "Read the desktop View options shortcut list for the platform running Logicraft.",
            object(json!({}), &[]),
            Effect::ReadOnly,
        ),
    ];
    for tool in &mut tools {
        if let Some(schema) = tool["name"].as_str().and_then(super::outputs::schema) {
            tool["outputSchema"] = schema();
        }
    }
    tools
}
