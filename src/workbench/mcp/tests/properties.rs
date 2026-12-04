//! Properties over families of tool calls.
use super::Session;
use crate::circuit::Circuit;
use crate::format::CircuitDocument as _;
use crate::workbench::mcp::definitions;
use proptest::prelude::*;
use serde_json::{Map, Value, json};

/// Steps a hostile `step` call may take. Larger counts are bounded by the
/// tool and only cost time.
const HOSTILE_STEPS: u64 = 64;

/// Strings that tools give a meaning to. None is an absolute path, so a
/// hostile call cannot write outside the test.
const WORDS: &[&str] = &[
    "",
    "and",
    "input",
    "output",
    "clock",
    "rom",
    "sram",
    "keyboard",
    "terminal",
    "subcircuit",
    "analog.resistor",
    "analog.dcVoltage",
    "7400",
    "Z",
    "0x1F",
    "-1",
    "A9 01 2*FF",
    "clockwise",
    "counterclockwise",
    "scope",
    "truth",
    "none",
    "rows",
    "measurements",
    "csv",
    "vcd",
    "uart",
    "i2c",
    "spi",
    "digital",
    "analog",
    "builtin",
    "click",
    "press",
    "release",
    "signals",
    "wire",
    "hybrid",
    "fullScan",
    "analog:rc",
    "digital:Half-adder",
    "relative/file.logicraft",
    "Hi\n",
];

fn hostile_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        (-3i64..40).prop_map(Value::from),
        prop::sample::select(vec![
            i64::MIN,
            -1_000_000_000_000,
            i64::from(i32::MAX),
            (1 << 53) + 1,
            i64::MAX
        ])
        .prop_map(Value::from),
        Just(json!(u64::MAX)),
        (-1.0e12f64..1.0e12).prop_map(Value::from),
        prop::sample::select(WORDS).prop_map(Value::from),
        "[a-z0-9 :._-]{0,6}".prop_map(Value::from),
    ];
    leaf.prop_recursive(3, 24, 4, |inner| {
        let keys = property_names();
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
            prop::collection::vec((prop::sample::select(keys), inner), 0..4)
                .prop_map(|members| Value::Object(members.into_iter().collect())),
        ]
    })
}

/// Every property name any tool schema declares, at any depth.
fn property_names() -> Vec<String> {
    fn collect(schema: &Value, names: &mut Vec<String>) {
        match schema {
            Value::Object(members) => {
                if let Some(Value::Object(properties)) = members.get("properties") {
                    names.extend(properties.keys().cloned());
                }
                members.values().for_each(|member| collect(member, names));
            }
            Value::Array(items) => items.iter().for_each(|item| collect(item, names)),
            _ => {}
        }
    }
    let mut names = vec!["component".to_owned(), "pin".to_owned(), "kind".to_owned()];
    for tool in definitions() {
        collect(&tool["inputSchema"], &mut names);
    }
    names.sort_unstable();
    names.dedup();
    names
}

/// A component index. The larger ones are the memories of the 6502 example.
fn index() -> impl Strategy<Value = Value> {
    prop_oneof![
        4 => (0u64..8).prop_map(Value::from),
        1 => prop::sample::select(vec![15u64, 19, 36]).prop_map(Value::from),
    ]
}

fn indices() -> impl Strategy<Value = Value> {
    prop::collection::vec(0u64..8, 0..4).prop_map(Value::from)
}

fn point_value() -> impl Strategy<Value = Value> {
    (-4i32..24, -4i32..16).prop_map(|(x, y)| json!([x * 20, y * 20]))
}

fn endpoint() -> impl Strategy<Value = Value> {
    prop_oneof![
        point_value(),
        (0u64..8, 0u64..4).prop_map(|(component, pin)| json!({"component": component, "pin": pin})),
        (
            0u64..8,
            prop::sample::select(vec!["Out", "In", "TX", "A", "+", "CLK"])
        )
            .prop_map(|(component, pin)| json!({"component": component, "pin": pin})),
        index().prop_map(|component| json!({"component": component})),
    ]
}

fn word(options: &'static [&'static str]) -> BoxedStrategy<Value> {
    prop::sample::select(options).prop_map(Value::from).boxed()
}

fn component_object() -> impl Strategy<Value = Value> {
    let kinds = prop::sample::select(vec![
        "input",
        "output",
        "clock",
        "and",
        "not",
        "rom",
        "sram",
        "keyboard",
        "terminal",
        "dipSwitch",
        "matrixDisplay",
        "subcircuit",
        "analog.resistor",
        "analog.dcVoltage",
        "analog.capacitor",
    ]);
    let property = prop::sample::select(vec![
        "label",
        "rotation",
        "bits",
        "inputs",
        "builtin",
        "initial",
        "addressBits",
        "value",
        "rom",
        "frequency",
        "mirrored",
    ]);
    (
        kinds,
        point_value(),
        prop::collection::vec((property, hostile_value()), 0..3),
    )
        .prop_map(|(kind, at, properties)| {
            let mut component = json!({"kind": kind, "at": at});
            for (name, value) in properties {
                component[name] = value;
            }
            component
        })
}

/// A value `tool` is likely to accept for argument `key`.
fn plausible(tool: &str, key: &str, schema: &Value) -> BoxedStrategy<Value> {
    if let Some(options) = schema["enum"].as_array() {
        return prop::sample::select(options.clone()).boxed();
    }
    match (tool, key) {
        // Include the memories of the 6502 example.
        ("memory_read", "component") => {
            return prop::sample::select(vec![15u64, 19, 0])
                .prop_map(Value::from)
                .boxed();
        }
        ("memory_write", "component") => return Just(json!(0)).boxed(),
        ("update_component", "component") => return (0u64..3).prop_map(Value::from).boxed(),
        ("press", "component") => return (0u64..2).prop_map(Value::from).boxed(),
        ("type_text" | "press_key", "component") => return (0u64..2).prop_map(Value::from).boxed(),
        ("press_key", "key") => return word(&["ArrowUp", "Enter", "F1", "C", "nope"]),
        ("press_key", "modifiers") => {
            return (any::<bool>(), any::<bool>(), any::<bool>(), any::<bool>())
                .prop_map(|(shift, ctrl, alt, super_key)| {
                    json!({"shift": shift, "ctrl": ctrl, "alt": alt, "super": super_key})
                })
                .boxed();
        }
        ("model_curve", "component") => return (0u64..4).prop_map(Value::from).boxed(),
        ("set_inputs", "values") => {
            return prop::collection::vec((0u64..3, 0u64..3), 1..3)
                .prop_map(|values| {
                    values
                        .into_iter()
                        .map(|(component, value)| json!({"component": component, "value": value}))
                        .collect()
                })
                .boxed();
        }
        _ => {}
    }
    match key {
        "components" if schema["items"]["type"] == "object" => {
            prop_oneof![
                point_value().prop_map(|at| json!([{"kind": "input", "at": at}])),
                prop::collection::vec(component_object(), 1..4).prop_map(Value::from),
            ].boxed()
        }
        "components" | "wires" | "remove" => indices().boxed(),
        "links" => prop_oneof![
            // A coordinate route exercises wiring without depending on
            // which components are present in the current circuit.
            2 => (-4i32..24, -4i32..16, 1i32..8).prop_map(|(x, y, grid_steps)| {
                json!([{"from": [20 * x, 20 * y], "to": [20 * (x + grid_steps), 20 * y]}])
            }),
            3 => prop::collection::vec(
                (endpoint(), endpoint(), prop::option::of(prop::collection::vec(point_value(), 0..3))),
                1..3,
            )
            .prop_map(|links| {
                links
                    .into_iter()
                    .map(|(from, to, via)| match via {
                        Some(via) => json!({"from": from, "to": to, "via": via}),
                        None => json!({"from": from, "to": to}),
                    })
                    .collect()
            }),
        ]
        .boxed(),
        "paths" => prop::collection::vec(prop::collection::vec(endpoint(), 1..4), 1..3)
            .prop_map(Value::from)
            .boxed(),
        "points" => prop::collection::vec(endpoint(), 0..3).prop_map(Value::from).boxed(),
        "center" => point_value().boxed(),
        "values" => prop::collection::vec((index(), hostile_value()), 1..3)
            .prop_map(|values| {
                values
                    .into_iter()
                    .map(|(component, value)| json!({"component": component, "value": value}))
                    .collect()
            })
            .boxed(),
        "pins" => prop::collection::vec((index(), 0u64..20), 0..4)
            .prop_map(|pins| {
                pins.into_iter()
                    .map(|(component, number)| json!({"component": component, "number": number}))
                    .collect()
            })
            .boxed(),
        "add" => prop::collection::vec(
            prop_oneof![
                endpoint().prop_map(|at| json!({"at": at})),
                (endpoint(), endpoint()).prop_map(|(at, minus)| json!({"at": at, "minus": minus})),
                index().prop_map(|current| json!({"current": current, "label": "I"})),
            ],
            1..3,
        )
        .prop_map(Value::from)
        .boxed(),
        "set" => prop::collection::vec(
            (
                prop::sample::select(vec![
                    "label", "rotation", "bits", "inputs", "at", "initial", "addressBits",
                    "value", "frequency", "kind", "builtin", "mirrored",
                ]),
                hostile_value(),
            ),
            0..3,
        )
        .prop_map(|members| Value::Object(members.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()))
        .boxed(),
        "select" => (indices(), indices())
            .prop_map(|(components, wires)| json!({"components": components, "wires": wires}))
            .boxed(),
        "decode" => (word(&["uart", "i2c", "spi"]), 0u64..6, 0u64..6, prop::option::of(0u64..6))
            .prop_map(|(protocol, data, clock, select)| {
                json!({"protocol": protocol, "data": data, "clock": clock, "select": select})
            })
            .boxed(),
        "panels" => (any::<bool>(), any::<bool>())
            .prop_map(|(library, map)| json!({"library": library, "map": map}))
            .boxed(),
        "document" => prop_oneof![
            Just(json!({"format": "logicraft", "version": 2, "domain": "digital",
                "components": [{"kind": "and", "at": [0, 0]}], "wires": [[0, 0, 40, 0]]})),
            Just(json!({"format": "logicraft", "version": 2, "domain": "analog"})),
            Just(json!("{\"format\": \"logicraft\", \"version\": 2, \"domain\": \"digital\"}")),
        ]
        .boxed(),
        "words" => prop_oneof![
            word(&["A9 01 2*FF", "0", "FFFF", "zz"]),
            prop::collection::vec(0u64..300, 0..5).prop_map(Value::from),
        ]
        .boxed(),
        "id" => word(&[
            "digital:Half-adder",
            "digital:MOS 6502 with RAM and ROM",
            "digital:UART keyboard and terminal",
            "analog:rc",
            "analog:nope",
        ]),
        "kind" => word(&["and", "clock", "rom", "subcircuit", "analog.resistor", "nope"]),
        "builtin" => word(&["7400", "7474", "nope"]),
        "query" => word(&["", "and", "resistor", "74", "zzz"]),
        "text" => word(&["Hi\n", "a", "", "é"]),
        "zoom" | "width" | "height" | "scale" => (0.1f64..3000.0).prop_map(Value::from).boxed(),
        "start" => prop_oneof![(0u64..40).prop_map(Value::from), Just(json!(0x200))].boxed(),
        _ => match schema["type"].as_str() {
            Some("integer") => index().boxed(),
            Some("boolean") => any::<bool>().prop_map(Value::from).boxed(),
            Some("string") => prop::sample::select(WORDS).prop_map(Value::from).boxed(),
            _ => hostile_value().boxed(),
        },
    }
}

/// A tool with its required arguments and some optional ones. Most values
/// are plausible, so calls reach the tool's work, and some are hostile.
fn hostile_call() -> impl Strategy<Value = (String, Value)> {
    prop::sample::select(definitions()).prop_flat_map(|tool| {
        let name = tool["name"].as_str().unwrap().to_owned();
        if name == "stimulus" {
            return prop_oneof![
                4 => Just(json!({"steps":[{"observe":{"components":[]}}]})),
                1 => hostile_value(),
            ].prop_map(move |arguments| (name.clone(), arguments)).boxed();
        }
        if name == "author" {
            return prop_oneof![
                4 => Just(json!({"components":[{"id":"A","kind":"input"},{"id":"Y","kind":"output"}],
                    "nets":[{"id":"wire","pins":[{"component":"A"},{"component":"Y"}]}]})),
                1 => hostile_value(),
            ].prop_map(move |arguments| (name.clone(), arguments)).boxed();
        }
        if name == "arrange" {
            return prop_oneof![
                4 => word(&["horizontal", "vertical"]).prop_map(|axis| json!({
                    "action": "align", "components": [0, 1], "axis": axis,
                })),
                1 => hostile_value(),
            ]
            .prop_map(move |arguments| (name.clone(), arguments))
            .boxed();
        }
        if name == "reroute" {
            return prop_oneof![
                4 => word(&["horizontalFirst", "verticalFirst"]).prop_map(|bend| json!({
                    "nets": [[0, 0]], "links": [{"from": [0, 0], "to": [80, 60], "bend": bend}],
                })),
                1 => hostile_value(),
            ]
            .prop_map(move |arguments| (name.clone(), arguments))
            .boxed();
        }
        if name == "wiring" {
            return prop_oneof![
                4 => (0u64..6).prop_map(|wire| json!({"action": "convert", "wire": wire})),
                2 => (index(), word(&["copper", "aluminium"]), 5u8..=15).prop_map(
                    |(component, material, gauge)| json!({
                        "action": "wire_preset", "component": component, "material": material, "awg": gauge * 2,
                    })
                ),
                2 => (index(), word(&["1505A", "9201"])).prop_map(|(component, cable)| {
                    json!({"action": "cable_preset", "component": component, "cable": cable})
                }),
                1 => hostile_value(),
            ]
            .prop_map(move |arguments| (name.clone(), arguments))
            .boxed();
        }
        let required: Vec<&str> = tool["inputSchema"]["required"]
            .as_array()
            .map(|names| names.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let arguments: Vec<BoxedStrategy<Option<(String, Value)>>> =
            tool["inputSchema"]["properties"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(key, schema)| {
                    let value =
                        prop_oneof![4 => plausible(&name, key, schema), 1 => hostile_value()];
                    let present = match (name.as_str(), key.as_str()) {
                        // A view update usually sets one or two of the many options.
                        ("set_view", _) => 0.15,
                        // A memory write takes words or a file, and no file exists here.
                        ("memory_write", "words") => 0.9,
                        ("memory_write", "file") => 0.05,
                        // Listing the catalog needs no fields. The other
                        // actions take different sets of arguments.
                        ("model_library", "action") => 0.25,
                        ("model_library", _) => 0.1,
                        _ if required.contains(&key.as_str()) => 0.95,
                        _ => 0.4,
                    };
                    let key = key.clone();
                    (prop::bool::weighted(present), value)
                        .prop_map(move |(present, value)| present.then(|| (key.clone(), value)))
                        .boxed()
                })
                .collect();
        arguments
            .prop_map(move |arguments| {
                let mut arguments: Map<String, Value> = arguments.into_iter().flatten().collect();
                if name == "step"
                    && arguments
                        .get("count")
                        .is_some_and(|count| count.as_f64().is_some_and(|n| n > HOSTILE_STEPS as f64))
                {
                    arguments.insert("count".into(), json!(HOSTILE_STEPS));
                }
                (name.clone(), Value::Object(arguments))
            })
            .boxed()
    })
}

const STARTS: [&str; 4] = [
    "digital:Half-adder",
    "analog:rc",
    "digital:MOS 6502 with RAM and ROM",
    "digital:UART keyboard and terminal",
];

fn open_start(session: &mut Session, start: usize) {
    let id = STARTS[start];
    session.call("open_example", json!({"id": id, "discard_changes": true}));
}

/// The cases of a property that opens a workbench and draws a frame per case.
/// `PROPTEST_CASES` overrides it.
fn workbench_cases(default: u32) -> ProptestConfig {
    let mut config = ProptestConfig::default();
    if std::env::var_os("PROPTEST_CASES").is_none() {
        config.cases = default;
    }
    config
}

proptest! {
    #![proptest_config(workbench_cases(96))]

    /// A panic would end a session without a window and close a person's
    /// window, so every call has to return a result whatever it is sent.
    #[test]
    fn hostile_arguments_return_a_result_and_leave_a_drawable_document(
        start in 0..STARTS.len(),
        calls in prop::collection::vec(hostile_call(), 1..6),
    ) {
        let mut session = Session::new();
        open_start(&mut session, start);
        for (name, arguments) in &calls {
            let result = session.unchecked(name, arguments);
            let content = result["content"].as_array();
            prop_assert!(
                content.is_some_and(|content| !content.is_empty()),
                "{name} {arguments} returned {result}"
            );
        }
        prop_assert!(Circuit::from_json(&session.editor.circuit().to_json()).is_ok());
        session.draw();
    }
}

#[derive(Clone, Debug)]
enum Edit {
    Add {
        kind: &'static str,
        at: (i32, i32),
    },
    Connect {
        from: (i32, i32),
        to: (i32, i32),
        vertical_first: bool,
    },
    Wire {
        path: Vec<(i32, i32)>,
    },
    Move {
        picks: u16,
        dx: i32,
        dy: i32,
        clockwise: Option<bool>,
    },
    Rotate {
        picks: u16,
        clockwise: bool,
    },
    Remove {
        picks: u16,
    },
    Duplicate {
        picks: u16,
        dx: i32,
    },
    Update {
        pick: usize,
        label: String,
        rotation: u8,
    },
}

fn grid_point() -> impl Strategy<Value = (i32, i32)> {
    (-6i32..24, -6i32..16).prop_map(|(x, y)| (x * 20, y * 20))
}

fn edit() -> impl Strategy<Value = Edit> {
    let kinds = prop::sample::select(vec![
        "input",
        "output",
        "clock",
        "and",
        "or",
        "xor",
        "not",
        "jkFlipFlop",
        "dipSwitch",
        "note",
    ]);
    prop_oneof![
        (kinds, grid_point()).prop_map(|(kind, at)| Edit::Add { kind, at }),
        (grid_point(), grid_point(), any::<bool>()).prop_map(|(from, to, vertical_first)| {
            Edit::Connect {
                from,
                to,
                vertical_first,
            }
        }),
        prop::collection::vec(grid_point(), 2..4).prop_map(|path| Edit::Wire { path }),
        (
            any::<u16>(),
            -4i32..5,
            -4i32..5,
            prop::option::of(any::<bool>())
        )
            .prop_map(|(picks, dx, dy, clockwise)| Edit::Move {
                picks,
                dx: dx * 20,
                dy: dy * 20,
                clockwise,
            }),
        (any::<u16>(), any::<bool>())
            .prop_map(|(picks, clockwise)| Edit::Rotate { picks, clockwise }),
        any::<u16>().prop_map(|picks| Edit::Remove { picks }),
        (any::<u16>(), 1i32..4).prop_map(|(picks, dx)| Edit::Duplicate { picks, dx: dx * 20 }),
        (any::<usize>(), "[A-Z]{0,3}", 0u8..4).prop_map(|(pick, label, rotation)| Edit::Update {
            pick,
            label,
            rotation
        }),
    ]
}

/// Up to three components and two wires chosen by the bits of `picks`.
fn picked(session: &Session, picks: u16) -> Value {
    let choose = |count: usize, bits: u16, most: usize| -> Vec<usize> {
        (0..count)
            .filter(|index| bits >> (index % 8) & 1 == 1)
            .take(most)
            .collect()
    };
    let circuit = &session.editor.circuit();
    json!({
        "components": choose(circuit.nodes.len(), picks, 3),
        "wires": choose(circuit.wires.len(), picks >> 8, 2),
    })
}

fn apply(session: &mut Session, edit: &Edit) -> Value {
    let point = |(x, y): (i32, i32)| json!([x, y]);
    let with = |mut selection: Value, extra: Value| {
        for (key, value) in extra.as_object().unwrap() {
            selection[key] = value.clone();
        }
        selection
    };
    let (name, arguments) = match edit {
        Edit::Add { kind, at } => (
            "add_components",
            json!({"components": [{"kind": kind, "at": point(*at)}]}),
        ),
        Edit::Connect {
            from,
            to,
            vertical_first,
        } => (
            "connect",
            json!({"links": [{
                "from": point(*from),
                "to": point(*to),
                "bend": if *vertical_first { "verticalFirst" } else { "horizontalFirst" },
            }]}),
        ),
        Edit::Wire { path } => (
            "add_wires",
            json!({"paths": [path.iter().copied().map(point).collect::<Vec<_>>()]}),
        ),
        Edit::Move {
            picks,
            dx,
            dy,
            clockwise,
        } => (
            "move_items",
            with(
                picked(session, *picks),
                json!({"dx": dx, "dy": dy,
                    "rotate": clockwise.map(|turn| if turn { "clockwise" } else { "counterclockwise" })}),
            ),
        ),
        Edit::Rotate { picks, clockwise } => (
            "move_items",
            with(
                picked(session, *picks),
                json!({"rotate": if *clockwise { "clockwise" } else { "counterclockwise" }}),
            ),
        ),
        Edit::Remove { picks } => ("remove_items", picked(session, *picks)),
        Edit::Duplicate { picks, dx } => (
            "duplicate_items",
            with(picked(session, *picks), json!({"dx": dx, "dy": 40})),
        ),
        Edit::Update {
            pick,
            label,
            rotation,
        } => {
            let count = session.editor.circuit().nodes.len();
            if count == 0 {
                return Value::Null;
            }
            (
                "update_component",
                json!({"component": pick % count, "set": {"label": label, "rotation": rotation}}),
            )
        }
    };
    session.raw(name, arguments)
}

proptest! {
    #![proptest_config(workbench_cases(96))]

    /// Each editing call is at most one step of the history, and the history
    /// returns exactly to the opened circuit and forward to the edited one.
    #[test]
    fn edits_take_one_history_step_each_and_undo_exactly(
        edits in prop::collection::vec(edit(), 1..12),
    ) {
        let mut session = Session::new();
        let original = session.editor.circuit().clone();
        for edit in &edits {
            let before = session.editor.session.document().undo_len();
            let result = apply(&mut session, edit);
            let steps = session.editor.session.document().undo_len() - before;
            prop_assert!(steps <= 1, "{edit:?} took {steps} history steps: {result}");
            if result["isError"] == true {
                prop_assert_eq!(steps, 0, "{:?} failed after editing: {}", edit, result);
            }
        }
        let edited = session.editor.circuit().clone();

        session.call("undo", json!({"steps": 100}));
        prop_assert_eq!(session.editor.circuit(), &original);
        prop_assert!(!session.editor.dirty());
        session.call("redo", json!({"steps": 100}));
        prop_assert_eq!(session.editor.circuit(), &edited);
        session.draw();
    }
}

/// These tools have dedicated workflows for file paths or a graphics device.
const UNREACHED: [&str; 4] = ["open_circuit", "save_circuit", "mount_sd_image", "screenshot"];

// Some tools require a particular component or open panel. Try the same
// generated arguments with a suitable fixture when the mixed workflow fails.
fn completes_in_fixture(name: &str, arguments: &Value) -> bool {
    let mut session = match name {
        "model_curve" => super::model_curves::fixture(),
        "memory_write" => {
            let mut session = Session::new();
            session.call("new_circuit", json!({"discard_changes":true}));
            session.call(
                "add_components",
                json!({"components": [{"kind": "rom", "at": [0, 0], "bits": 8, "addressBits": 12}]}),
            );
            session
        }
        "clipboard" => {
            // Copy needs a selection or valid indices: the 6502 system has
            // more components and wires than the generator ever names.
            let mut session = Session::new();
            open_start(&mut session, 2);
            session.call("set_view", json!({"select": {"components": [0]}}));
            session
        }
        "type_text" => {
            // Only a keyboard or a transmitting terminal takes text: the
            // UART example has a keyboard at index 0.
            let mut session = Session::new();
            open_start(&mut session, 3);
            session
        }
        "press" => {
            let mut session = Session::new();
            open_start(&mut session, 0);
            session
        }
        "press_key" => {
            let mut session = Session::new();
            open_start(&mut session, 3);
            session
        }
        "scope_control" => {
            let mut session = Session::new();
            open_start(&mut session, 0);
            session.call("scope_configure", json!({"open": true}));
            session
        }
        "arrange" => {
            let mut session = Session::new();
            session.call("new_circuit", json!({}));
            session.call("add_components", json!({"components": [
                {"kind": "not", "at": [0, 0]},
                {"kind": "not", "at": [200, 160]},
            ]}));
            session
        }
        "reroute" => {
            let mut session = Session::new();
            session.call("new_circuit", json!({}));
            session.call("add_wires", json!({"paths": [[[0, 0], [0, 60], [80, 60]]]}));
            session
        }
        "wiring" if arguments["action"] == "convert" => {
            let mut session = Session::new();
            open_start(&mut session, 1);
            session
        }
        _ => return false,
    };
    session.unchecked(name, arguments)["isError"] != true
}

#[test]
fn generated_calls_complete_every_tool_that_needs_no_file_or_device() {
    use proptest::strategy::ValueTree as _;
    use proptest::test_runner::TestRunner;
    let mut runner = TestRunner::deterministic();
    let mut completed = std::collections::BTreeMap::<String, u32>::new();
    for round in 0..600 {
        let mut session = Session::new();
        open_start(&mut session, round % STARTS.len());
        session.call("scope_configure", json!({"open": true}));
        for _ in 0..4 {
            let (name, arguments) = hostile_call().new_tree(&mut runner).unwrap().current();
            // Capture controls require an open scope. Exercise valid scope
            // workflows without relying on an earlier random call to open it.
            if matches!(name.as_str(), "scope_control" | "scope_view") {
                session.call("scope_configure", json!({"open": true}));
            }
            let result = session.unchecked(&name, &arguments);
            let success = result["isError"] != true || completes_in_fixture(&name, &arguments);
            *completed.entry(name).or_default() += u32::from(success);
        }
    }
    // File-only tools have dedicated coverage with temporary paths.
    let needs_path: Vec<String> = definitions()
        .into_iter()
        .filter(|tool| {
            tool["inputSchema"]["required"]
                .as_array()
                .is_some_and(|required| required.iter().any(|field| field == "path"))
        })
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    let never: Vec<&String> = completed
        .iter()
        .filter(|(name, count)| {
            **count == 0 && !UNREACHED.contains(&name.as_str()) && !needs_path.contains(name)
        })
        .map(|(name, _)| name)
        .collect();
    assert!(
        never.is_empty(),
        "no generated call completed {never:?}: {completed:?}"
    );
}
