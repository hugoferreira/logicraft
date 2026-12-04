//! Round trips over the bundled examples, agreement between the tool list,
//! its sources and its documentation, and the tools with a single scenario.
use super::Session;
use crate::analog::Part;
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use crate::circuit::SymbolLayout;
use crate::examples::Example;
use crate::workbench::mcp::definitions;
use rstest::rstest;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const GUIDE: &str = include_str!("../../../../docs/mcp.md");
const TOOL_SOURCES: [&str; 10] = [
    include_str!("../../../mcp/mod.rs"),
    include_str!("../mod.rs"),
    include_str!("../edit.rs"),
    include_str!("../simulate.rs"),
    include_str!("../analyse.rs"),
    include_str!("../scope_control.rs"),
    include_str!("../scope_view.rs"),
    include_str!("../view.rs"),
    include_str!("../author/mod.rs"),
    include_str!("../netlist.rs"),
];

fn resistor_junction(rail_voltage: f64, parallel_route: bool) -> Session {
    let mut circuit = Circuit::analog_circuit();
    let wire = Wire(Point(0, 0), Point(200, 0));
    let mut rail = Node::new(Kind::Analog(Part::DcRail), wire.0, "Supply");
    rail.analog.set_value(Part::DcRail, rail_voltage);
    circuit.nodes.push(rail);
    for x in [80, 200] {
        let mut load = Node::new(Kind::Analog(Part::Resistor), Point(x, 0), "Load");
        load.rotation = 3;
        load.analog.set_value(Part::Resistor, 1000.0);
        circuit.nodes.push(load);
        circuit.nodes.push(Node::new(Kind::Analog(Part::Ground), Point(x, 80), ""));
    }
    circuit.wires.push(wire);
    if parallel_route {
        circuit.wires.extend([
            Wire(Point(0, 0), Point(0, -40)),
            Wire(Point(0, -40), Point(80, -40)),
            Wire(Point(80, -40), Point(80, 0)),
        ]);
    }
    assert!(circuit.join_contacts());
    let mut session = Session::new();
    session.editor.load(circuit, "Resistor junction".into(), None);
    session
}

fn horizontal_wire_probes(session: &Session) -> [Value; 2] {
    [30, 130].map(|x| {
        let wire = session.editor.circuit().wires.iter()
            .position(|wire| wire.contains(Point(x, 0))).unwrap();
        json!({"wire": wire, "at": [x, 0]})
    })
}

#[rstest]
#[case::positive(5.0)]
#[case::negative(-5.0)]
#[case::zero(0.0)]
fn wire_probes_measure_the_signed_load_split_without_enabling_flow_display(
    #[case] voltage: f64,
) {
    let mut session = resistor_junction(voltage, false);
    let circuit = session.editor.circuit().clone();
    let probes = horizontal_wire_probes(&session);
    assert!(session.editor.sample.analog.as_ref().unwrap().wire_flow.is_empty());
    let reply = session.call("read_signals", json!({"wire_currents": probes, "points": [[0, 0]]}));
    let readings = reply["wire_currents"].as_array().unwrap();
    assert_eq!(readings.len(), 2);
    for (reading, expected, endpoints) in [
        (&readings[0], 2.0 * voltage / 1000.0, [0, 80]),
        (&readings[1], voltage / 1000.0, [80, 200]),
    ] {
        assert_eq!(reading["from"], json!([endpoints[0], 0]));
        assert_eq!(reading["to"], json!([endpoints[1], 0]));
        let measured = reading["current_a"].as_f64().expect("a unique current, including zero");
        assert!((measured - expected).abs() < 1e-12, "{reading}");
        assert_eq!(reading["voltage"], reply["points"][0]["voltage"]);
    }
    assert_eq!(*session.editor.circuit(), circuit);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.analog_flow_sampling);
    assert!(session.editor.sample.analog.as_ref().unwrap().wire_flow.is_empty());
}

#[test]
fn wire_probes_distinguish_loop_current_and_keep_active_flow_sampling() {
    let mut session = resistor_junction(5.0, true);
    session.editor.update_analog_flow_sampling(true);
    let probes = horizontal_wire_probes(&session);
    let reply = session.call("read_signals", json!({"wire_currents": probes}));
    assert_eq!(reply["wire_currents"][0]["current_a"], Value::Null);
    assert_eq!(reply["wire_currents"][0]["voltage"], 5.0);
    let downstream = reply["wire_currents"][1]["current_a"].as_f64().unwrap();
    assert!((downstream - 0.005).abs() < 1e-12);
    assert!(session.editor.analog_flow_sampling);
    assert!(!session.editor.sample.analog.as_ref().unwrap().wire_flow.is_empty());
}

#[test]
fn wire_probes_validate_the_domain_index_and_position_before_sampling() {
    let mut digital = Session::new();
    let error = digital.error("read_signals", json!({"wire_currents": [{"wire": 0, "at": [0, 0]}]}));
    assert!(error.contains("only in an analog circuit"));
    let mut analog = resistor_junction(5.0, false);
    let [valid, _] = horizontal_wire_probes(&analog);
    for (invalid, reason) in [
        (json!({"wire": 1000, "at": [0, 0]}), "No wire"),
        (json!({"wire": valid["wire"], "at": [30, 1]}), "not on wire"),
        (json!({"wire": valid["wire"]}), "needs `at`"),
    ] {
        let error = analog.error("read_signals", json!({"wire_currents": [valid, invalid]}));
        assert!(error.contains(reason), "{error}");
    }
    assert!(!analog.editor.analog_flow_sampling);
    assert!(analog.editor.sample.analog.as_ref().unwrap().wire_flow.is_empty());
}

fn example_ids() -> Vec<String> {
    let digital = Example::GROUPS
        .iter()
        .flat_map(|(_, group)| group.iter())
        .map(|example| format!("digital:{}", example.title()));
    let analog = crate::analog::examples::Example::GROUPS
        .iter()
        .flat_map(|(_, group)| group.iter())
        .map(|example| format!("analog:{}", example.id));
    digital.chain(analog).collect()
}

#[test]
fn every_bundled_example_survives_reading_and_writing_back_through_the_tools() {
    let mut session = Session::new();
    for id in example_ids() {
        session.call("open_example", json!({"id": id, "discard_changes": true}));
        let opened = session.editor.circuit().clone();

        let document = session.call("get_circuit", json!({"document": true}));
        session.call("replace_circuit", json!({"document": document["document"]}));
        assert_eq!(*session.editor.circuit(), opened, "{id}: replace_circuit");
        assert!(
            !session.editor.dirty(),
            "{id}: replace_circuit left an edit"
        );

        let listed = session.call("get_circuit", json!({"wires": false}));
        for component in listed["components"].as_array().unwrap() {
            let mut own = component.as_object().unwrap().clone();
            let index = own.remove("index").unwrap();
            for derived in ["name", "pins", "error"] {
                own.remove(derived);
            }
            let updated = session.call("update_component", json!({"component": index, "set": own}));
            assert_eq!(updated["changed"], false, "{id}: component {index}");
        }
        assert_eq!(*session.editor.circuit(), opened, "{id}: update_component");
    }
}

#[test]
fn circuit_pages_return_original_indices_and_independent_continuations() {
    let mut session = Session::new();
    session.half_adder();
    let full = session.call("get_circuit", json!({}));
    let components = full["components"].as_array().unwrap();
    let wires = full["wires"].as_array().unwrap();
    let page = session.call(
        "get_circuit",
        json!({"component_page": {"offset": 2, "limit": 2},
               "wire_page": {"offset": 1, "limit": 3}}),
    );
    assert_eq!(page["components"], json!(components[2..4]));
    assert_eq!(page["wires"], json!(wires[1..4]));
    assert_eq!(page["component_count"], components.len());
    assert_eq!(page["wire_count"], wires.len());
    assert_eq!(page["next_component_offset"], 4);
    assert_eq!(page["next_wire_offset"], 4);
    assert_eq!(page["wire_offset"], 1);

    let tail = session.call(
        "get_circuit",
        json!({"component_page": {"offset": page["next_component_offset"]},
               "wire_page": {"offset": page["next_wire_offset"]}}),
    );
    assert_eq!(tail["components"], json!(components[4..]));
    assert_eq!(tail["wires"], json!(wires[4..]));
    assert!(tail.get("next_component_offset").is_none());
    assert!(tail.get("next_wire_offset").is_none());

    let wire_index = page["wire_offset"].as_u64().unwrap() as usize + 2;
    session.call("remove_items", json!({"wires": [wire_index]}));
    let mut expected_wires = wires.clone();
    expected_wires.remove(wire_index);
    let edited = session.call("get_circuit", json!({"components": []}));
    assert_eq!(edited["wires"], json!(expected_wires));
    session.call("undo", json!({}));
    assert_eq!(session.call("get_circuit", json!({})), full);
}

#[test]
fn circuit_page_reads_keep_the_active_subcircuit_indices() {
    let mut session = Session::new();
    session.half_adder();
    let extracted = session.call(
        "subcircuit",
        json!({"action": "extract", "components": [2, 3], "name": "Gates"}),
    );
    session.call("set_view", json!({"open_subcircuit": extracted["index"]}));
    let full = session.call("get_circuit", json!({}));
    let page = session.call(
        "get_circuit",
        json!({"component_page": {"offset": 1, "limit": 1}, "wires": false}),
    );
    assert_eq!(page["components"], json!([full["components"][1]]));
    assert_eq!(page["subcircuit_path"], json!([extracted["index"]]));
    assert_eq!(page["wire_count"], full["wires"].as_array().unwrap().len());
    assert!(page.get("wires").is_none());
}

#[test]
fn circuit_pages_validate_limits_and_read_empty_tails() {
    let mut session = Session::new();
    session.half_adder();
    for (args, expected) in [
        (
            json!({"component_page": {"offset": -1}}),
            "must not be negative",
        ),
        (json!({"wire_page": {"limit": 0}}), "between 1 and 4096"),
        (json!({"wire_page": {"limit": 4097}}), "between 1 and 4096"),
        (
            json!({"components": [1], "component_page": {}}),
            "Choose either",
        ),
        (json!({"wires": false, "wire_page": {}}), "requires `wires`"),
        (
            json!({"document": true, "wire_page": {}}),
            "apply to listing",
        ),
    ] {
        assert!(session.error("get_circuit", args).contains(expected));
    }
    let tail = session.call(
        "get_circuit",
        json!({"component_page": {"offset": 100_000}, "wire_page": {"offset": 100_000}}),
    );
    assert_eq!(tail["components"], json!([]));
    assert_eq!(tail["wires"], json!([]));
    assert_eq!(tail["wire_offset"], tail["wire_count"]);
    assert!(tail.get("next_component_offset").is_none());
    assert!(tail.get("next_wire_offset").is_none());
    let by_index = session.call(
        "get_circuit",
        json!({"components": [3, 1, 3], "wires": false}),
    );
    assert_eq!(by_index["components"][0]["index"], 1);
    assert_eq!(by_index["components"][1]["index"], 3);
    assert_eq!(by_index["components"].as_array().unwrap().len(), 2);
    assert!(by_index.get("wires").is_none());
    assert!(session.call("get_circuit", json!({"document": true}))["document"].is_string());
}

/// Backticked tool-like words in `text`.
fn named_tools(text: &str) -> BTreeSet<&str> {
    text.split('`')
        .skip(1)
        .step_by(2)
        .filter(|word| !word.is_empty() && word.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .collect()
}

#[test]
fn the_guide_lists_exactly_the_served_tools() {
    let tools = definitions();
    let served: BTreeSet<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    // The guide comes from the checkout, so its line endings are `\n` on
    // Unix and `\r\n` on Windows; normalize once so the searches below
    // work on both.
    let guide = GUIDE.replace("\r\n", "\n");
    let section = |heading: &str| {
        let start = guide
            .find(heading)
            .unwrap_or_else(|| panic!("no section {heading}"));
        let rest = &guide[start + heading.len()..];
        &rest[..rest
            .find("\n## ")
            .or_else(|| rest.find("\n### "))
            .unwrap_or(rest.len())]
    };
    assert_eq!(named_tools(section("\n## Tools\n")), served);

    let mapped = named_tools(section("\n### Window actions and their tools\n"));
    let unknown: Vec<_> = mapped.difference(&served).collect();
    assert!(unknown.is_empty(), "the guide maps actions to {unknown:?}");
}

#[test]
fn every_declared_argument_is_read_by_a_tool() {
    fn collect(schema: &Value, names: &mut BTreeSet<String>) {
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
    for tool in definitions() {
        let mut names = BTreeSet::new();
        collect(&tool["inputSchema"], &mut names);
        for name in names {
            let quoted = format!("\"{name}\"");
            assert!(
                TOOL_SOURCES.into_iter().chain([include_str!("../model_library.rs")])
                    .any(|source| source.contains(&quoted)),
                "{} declares `{name}`, which no tool reads",
                tool["name"]
            );
        }
    }
}

#[rstest]
#[case::number("add_components", json!({"components": 3}), "must be of type")]
#[case::unknown("get_circuit", json!({"component": [0]}), "unknown argument")]
#[case::missing("update_component", json!({"component": 0}), "missing required")]
#[case::choice("new_circuit", json!({"domain": "mixed"}), "must be one of")]
fn the_listed_schema_rejects_arguments_before_a_tool_runs(
    #[case] tool: &str,
    #[case] arguments: Value,
    #[case] reason: &str,
) {
    let refusal = solidcraft_mcp_server::check_arguments(&definitions(), tool, &arguments)
        .expect_err("the schema refuses the call");
    assert!(refusal.contains(reason), "{refusal}");
}

#[test]
fn a_chip_layout_numbers_the_pins_and_refuses_a_clash() {
    let mut session = Session::new();
    let layout = session.call(
        "set_chip_layout",
        json!({
            "enabled": true,
            "pin_count": 8,
            "pins": [
                {"component": 0, "number": 1},
                {"component": 1, "number": 2},
                {"component": 4, "number": 7},
                {"component": 5, "number": 6},
            ],
        }),
    );
    assert_eq!(layout["enabled"], true);
    assert_eq!(layout["pin_count"], 8);
    assert_eq!(session.editor.circuit().symbol.layout, SymbolLayout::Dil);
    assert_eq!(session.editor.circuit().nodes[4].pin_number, Some(7));
    let carry = layout["pins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|pin| pin["name"] == "CARRY")
        .unwrap();
    assert_eq!(carry["number"], 6);
    assert_eq!(carry["direction"], "output");

    let clash = session.error(
        "set_chip_layout",
        json!({"pins": [{"component": 0, "number": 2}]}),
    );
    assert!(clash.contains("own pin number"), "{clash}");
    assert!(
        session
            .error(
                "set_chip_layout",
                json!({"pins": [{"component": 2, "number": 3}]})
            )
            .contains("not an input")
    );
    session.call("undo", json!({}));
    assert_eq!(session.editor.circuit().symbol.layout, SymbolLayout::Default);
}

#[test]
fn bad_chip_package_dimensions_leave_the_layout_and_history_intact() {
    let mut session = Session::new();
    let original = session.editor.mcp_document();
    for (field, value, message) in [
        ("width", 0, "width"),
        ("width", 101, "width"),
        ("width", 70_000, "too large"),
        ("pin_spacing", 0, "spacing"),
        ("pin_spacing", 17, "spacing"),
        ("pin_count", 0, "between 2 and 2048"),
        ("pin_count", 2050, "between 2 and 2048"),
        ("pin_count", 7, "even"),
    ] {
        let mut arguments = json!({"enabled": true});
        arguments[field] = json!(value);
        let error = session.error("set_chip_layout", arguments);
        assert!(error.contains(message), "{error}");
        assert_eq!(session.editor.mcp_document(), original);
        assert_eq!(session.editor.session.document().undo_len(), 0);
    }
}

#[test]
fn chip_layout_auto_number_and_disabling_follow_the_window() {
    let mut session = Session::new();
    let setup = session.call(
        "set_chip_layout",
        json!({
            "enabled": true, "pin_count": 8, "width": 6, "pin_spacing": 3,
            "pins": [{"component": 0, "number": 8}, {"component": 4, "number": 6}],
        }),
    );
    let before = session.editor.mcp_document();
    assert_eq!(session.call("set_chip_layout", json!({})), setup);
    assert_eq!(session.editor.mcp_document(), before);
    assert_eq!(session.editor.session.document().undo_len(), 1);

    let rejected = session.error(
        "set_chip_layout",
        json!({"enabled": false, "pins": [{"component": 0, "number": 31}]}),
    );
    assert!(rejected.contains("Enable the chip package"), "{rejected}");
    assert_eq!(session.editor.mcp_document(), before);
    assert_eq!(session.editor.session.document().undo_len(), 1);

    let disabled = session.call("set_chip_layout", json!({"enabled": false}));
    assert_eq!(disabled["enabled"], false);
    assert_eq!(disabled["pins"], setup["pins"]);
    assert_eq!(session.editor.circuit().nodes[0].pin_number, Some(8));

    let numbered = session.call(
        "set_chip_layout",
        json!({"enabled": true, "auto_number": true, "pins": [{"component": 0, "number": 8}]}),
    );
    let numbers: Vec<_> = numbered["pins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|pin| pin["number"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, [8, 2, 3, 4]);
    assert_eq!(numbered["pin_count"], 8);
    assert_eq!(session.editor.session.document().undo_len(), 3);
    session.call("undo", json!({}));
    assert_eq!(session.call("set_chip_layout", json!({})), disabled);
}

#[test]
fn a_replacement_document_is_one_edit_of_the_same_domain() {
    let mut session = Session::new();
    let text = session.call("get_circuit", json!({"document": true}));
    let mut document: Value = serde_json::from_str(text["document"].as_str().unwrap()).unwrap();
    document["components"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind": "not", "at": [200, 300]}));
    let replaced = session.call("replace_circuit", json!({"document": document}));
    assert_eq!(replaced["components"], 7);
    assert_eq!(session.editor.session.document().undo_len(), 1);

    let analog = json!({"format": "logicraft", "version": 2, "domain": "analog"});
    assert!(
        session
            .error("replace_circuit", json!({"document": analog}))
            .contains("domain")
    );
    let foreign = session.error(
        "replace_circuit",
        json!({"document": "{\"format\": \"other\"}"}),
    );
    assert!(foreign.contains("not a Logicraft circuit"), "{foreign}");
    session.call("undo", json!({}));
    assert_eq!(session.editor.circuit().nodes.len(), 6);
}

pub(super) fn scope_channel(scope: &Value, label: &str) -> u64 {
    scope["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|channel| channel["label"] == label)
        .unwrap_or_else(|| panic!("no {label} channel in {scope}"))["channel"]
        .as_u64()
        .unwrap()
}

fn set_input(session: &mut Session, component: u64, high: bool) {
    session.call(
        "set_inputs",
        json!({"values": [{"component": component, "value": u64::from(high)}]}),
    );
}

fn clock_rising_bit(session: &mut Session, data: u64, clock: u64, high: bool) {
    set_input(session, data, high);
    set_input(session, clock, true);
    set_input(session, clock, false);
}

fn assert_decoded(capture: &Value, expected: &[&str]) -> Vec<(u64, u64)> {
    let events = capture["decoded"].as_array().expect("decoded event list");
    let labels: Vec<_> = events
        .iter()
        .map(|event| event["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, expected);
    let spans: Vec<_> = events
        .iter()
        .map(|event| {
            let first = event["first_update"].as_u64().unwrap();
            let last = event["last_update"].as_u64().unwrap();
            assert_eq!(event["error"], false, "{event}");
            assert!(first <= last, "reversed event span: {event}");
            (first, last)
        })
        .collect();
    assert!(
        spans.windows(2).all(|pair| pair[0].1 < pair[1].0),
        "overlapping or unordered {labels:?} spans: {spans:?}"
    );
    spans
}

#[test]
fn typed_text_reaches_a_terminal_and_decodes_from_the_scope() {
    let mut session = Session::new();
    session.call(
        "open_example",
        json!({"id": "digital:UART keyboard and terminal", "discard_changes": true}),
    );
    let scope = session.call(
        "scope_configure",
        json!({"open": true, "depth": 512, "add": [{"at": {"component": 0, "pin": "TX"}, "label": "TX"}]}),
    );
    let channel = scope_channel(&scope, "TX");

    let typed = session.call("type_text", json!({"component": 0, "text": "Ok"}));
    assert_eq!(typed["bytes_sent"], 2);
    // Two frames of ten bits at 9600 baud take about 2 ms.
    let mut now = 0.0;
    while now < 0.02 {
        now += 1.0 / 9600.0 / 4.0;
        session.editor.advance_clocks(now);
    }

    let screen = session.call("read_display", json!({"component": 1}));
    assert_eq!(screen["kind"], "terminal");
    assert_eq!(screen["lines"], json!(["Ok"]));
    let decoded = session.call(
        "scope_read",
        json!({"last": 512, "decode": {"protocol": "uart", "data": channel, "baud": 9600}}),
    );
    let bytes: Vec<&str> = decoded["decoded"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["label"].as_str().unwrap())
        .collect();
    assert_eq!(bytes.len(), 2, "{decoded}");
    assert!(
        bytes[0].contains("4F") && bytes[1].contains("6B"),
        "{bytes:?}"
    );
    assert!(
        session
            .error(
                "scope_read",
                json!({"decode": {"protocol": "spi", "data": channel}})
            )
            .contains("clock")
    );
}

#[rstest]
#[case::write(false, &["START", "0x50 W ACK", "0x52 NACK", "STOP"])]
#[case::read_after_restart(
    true,
    &["START", "0x50 W ACK", "0x52 ACK", "RESTART", "0x50 R ACK", "0xC3 ACK", "0x96 NACK", "STOP"],
)]
fn an_i2c_transaction_decodes_from_the_scope(
    #[case] read_after_restart: bool,
    #[case] expected: &[&str],
) {
    let mut session = Session::new();
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "input", "at": [0, 0], "label": "SDA"},
            {"kind": "input", "at": [0, 160], "label": "SCL"},
        ]}),
    );
    let scope = session.call(
        "scope_configure",
        json!({"open": true, "depth": 2048, "add": [
            {"at": {"component": 0}, "label": "SDA"},
            {"at": {"component": 1}, "label": "SCL"},
        ]}),
    );
    let (sda, scl) = (scope_channel(&scope, "SDA"), scope_channel(&scope, "SCL"));

    let byte = |session: &mut Session, byte: u8, ack: bool| {
        for shift in (0..u8::BITS).rev() {
            clock_rising_bit(session, 0, 1, byte & (1 << shift) != 0);
        }
        // The ninth pulse is the acknowledgement: low for ACK, high for NACK.
        clock_rising_bit(session, 0, 1, !ack);
    };

    // Idle high, then a START and the address in write mode.
    set_input(&mut session, 0, true);
    set_input(&mut session, 1, true);
    set_input(&mut session, 0, false);
    set_input(&mut session, 1, false);
    byte(&mut session, 0xA0, true);
    byte(&mut session, 0x52, read_after_restart);
    if read_after_restart {
        // After the register write, hold SCL high while SDA falls again.
        set_input(&mut session, 0, true);
        set_input(&mut session, 1, true);
        set_input(&mut session, 0, false);
        set_input(&mut session, 1, false);
        byte(&mut session, 0xA1, true);
        byte(&mut session, 0xC3, true);
        byte(&mut session, 0x96, false);
    }
    set_input(&mut session, 0, false);
    set_input(&mut session, 1, true);
    set_input(&mut session, 0, true);

    let decoded = session.call(
        "scope_read",
        json!({"decode": {"protocol": "i2c", "data": sda, "clock": scl}}),
    );
    for ((first, last), label) in assert_decoded(&decoded, expected).into_iter().zip(expected) {
        assert_eq!(
            first == last,
            matches!(*label, "START" | "RESTART" | "STOP"),
            "unexpected width of {label} span {first}..={last}"
        );
    }
}

fn sd_card_with_spi(image: &std::path::Path) -> Session {
    let mut session = Session::new();
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "sdCard", "at": [200, 0], "label": "Storage", "sdImage": image.to_str().unwrap(), "sdSizeMiB": 1},
            {"kind": "input", "at": [0, 0], "label": "SCK"},
            {"kind": "input", "at": [0, 20], "label": "MOSI"},
            {"kind": "input", "at": [0, 40], "label": "CS#", "initial": 1},
        ]}),
    );
    session.call(
        "connect",
        json!({"links": [
            {"from": {"component": 1}, "to": {"component": 0, "pin": "SCK"}},
            {"from": {"component": 2}, "to": {"component": 0, "pin": "MOSI"}},
            {"from": {"component": 3}, "to": {"component": 0, "pin": "CS#"}},
        ]}),
    );
    session
}

fn clock_sd_byte(session: &mut Session, byte: u8) {
    for shift in (0..u8::BITS).rev() {
        clock_rising_bit(session, 2, 1, byte & (1 << shift) != 0);
    }
}

fn reset_sd_card(session: &mut Session) {
    set_input(session, 3, false);
    // CMD0 with the reset CRC. Unlike CMD8, reset attempts to open the image.
    for byte in [0x40, 0, 0, 0, 0, 0x95] {
        clock_sd_byte(session, byte);
    }
    set_input(session, 3, true);
}

#[test]
fn an_spi_command_and_its_reply_decode_from_the_scope() {
    let folder = tempfile::tempdir().unwrap();
    let image = folder.path().join("card.img");
    let mut session = sd_card_with_spi(&image);
    let history = session.editor.session.document().undo_len();
    let insert = json!({"component": 0});
    let mounted = session.call("mount_sd_image", insert.clone());
    assert_eq!(mounted["inserted"], true);
    assert_eq!(mounted["path_changed"], false);
    assert_eq!(session.call("mount_sd_image", insert.clone()), mounted);
    assert_eq!(session.editor.session.document().undo_len(), history);
    assert!(!image.exists());
    let scope = session.call(
        "scope_configure",
        json!({"open": true, "depth": 2048, "add": [
            {"at": {"component": 2}, "label": "MOSI"},
            {"at": {"component": 1}, "label": "SCK"},
            {"at": {"component": 3}, "label": "CS#"},
            {"at": {"component": 0, "pin": "MISO"}, "label": "MISO"},
        ]}),
    );
    let [mosi, sck, cs, miso] =
        ["MOSI", "SCK", "CS#", "MISO"].map(|label| scope_channel(&scope, label));

    // With the card selected, MISO is driven high while it has nothing to say.
    set_input(&mut session, 3, false);
    let miso_high = session.call(
        "read_signals",
        json!({"points": [{"component": 0, "pin": "MISO"}]}),
    );
    assert_eq!(miso_high["points"][0]["value"]["value"], 1, "{miso_high}");

    // CMD8 (0x48, argument 0x000001AA, CRC 0x87), then six dummy bytes to read
    // the reply. The card answers R7: a leading 0xFF, then the status 0x01
    // and the echoed argument 0x000001AA.
    for byte in [0x48, 0x00, 0x00, 0x01, 0xAA, 0x87] {
        clock_sd_byte(&mut session, byte);
    }
    for _ in 0..6 {
        clock_sd_byte(&mut session, 0xFF);
    }
    set_input(&mut session, 3, true);

    let sent = session.call(
        "scope_read",
        json!({"decode": {"protocol": "spi", "data": mosi, "clock": sck, "select": cs}}),
    );
    let sent_spans = assert_decoded(
        &sent,
        &[
            "0x48", "0x00", "0x00", "0x01", "0xAA", "0x87", "0xFF", "0xFF", "0xFF", "0xFF", "0xFF",
            "0xFF",
        ],
    );
    let reply = session.call(
        "scope_read",
        json!({"decode": {"protocol": "spi", "data": miso, "clock": sck, "select": cs}}),
    );
    let reply_spans = assert_decoded(
        &reply,
        &[
            "0xFF", "0xFF", "0xFF", "0xFF", "0xFF", "0xFF", "0xFF", "0x01", "0x00", "0x00", "0x01",
            "0xAA",
        ],
    );
    assert_eq!(
        sent_spans, reply_spans,
        "MOSI and MISO must share clock edges"
    );
    assert!(sent_spans.iter().all(|(first, last)| first < last));
    assert!(!image.exists());
    reset_sd_card(&mut session);
    assert_eq!(image.metadata().unwrap().len(), 1 << 20);
    assert_eq!(session.call("mount_sd_image", insert)["storage_error"], Value::Null);
}

#[test]
fn an_inserted_sd_card_reports_a_storage_error_without_resizing_the_image() {
    let folder = tempfile::tempdir().unwrap();
    let image = folder.path().join("wrong-size.img");
    std::fs::write(&image, [1, 2, 3]).unwrap();
    let mut session = sd_card_with_spi(&image);
    let insert = json!({"component": 0});
    assert_eq!(session.call("mount_sd_image", insert.clone())["storage_error"], Value::Null);
    reset_sd_card(&mut session);
    let status = session.call("mount_sd_image", insert);
    assert_eq!(status["inserted"], true);
    let error = status["storage_error"].as_str().unwrap();
    assert!(error.contains("3 bytes") && error.contains("1048576 bytes"), "{error}");
    assert_eq!(std::fs::read(image).unwrap(), [1, 2, 3]);
}

#[test]
fn sd_image_path_selection_is_undoable_and_live_subcircuits_keep_their_path() {
    let folder = tempfile::tempdir().unwrap();
    let image = folder.path().join("card.img");
    let other = folder.path().join("other.img");
    let document = folder.path().join("device.logicraft");
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call("add_components", json!({"components": [
        {"kind": "sdCard", "at": [200, 0], "sdSizeMiB": 1},
        {"kind": "input", "at": [0, 0]},
    ]}));
    let history = session.editor.session.document().undo_len();
    for arguments in [json!({"component": 0}), json!({"component": 0, "path": "relative.img"})] {
        assert!(session.error("mount_sd_image", arguments).contains("absolute"));
    }
    assert!(session.error("mount_sd_image", json!({"component": 1, "path": image})).contains("not an SD card"));
    assert_eq!(session.editor.session.document().undo_len(), history);

    let mounted = session.call("mount_sd_image", json!({"component": 0, "path": image}));
    assert_eq!(mounted["capacity_mib"], 1);
    assert_eq!(mounted["path_changed"], true);
    assert_eq!(session.editor.session.document().undo_len(), history + 1);
    session.call("undo", json!({}));
    assert!(session.editor.circuit().nodes[0].sd_card.image.is_empty());
    session.call("redo", json!({}));
    assert_eq!(session.editor.circuit().nodes[0].sd_card.image, image.to_str().unwrap());

    let block = session.call("subcircuit", json!({"action": "extract", "components": [0], "name": "Storage"}));
    session.call("save_circuit", json!({"path": document}));
    session.call("open_circuit", json!({"path": document}));
    session.call("set_view", json!({"open_subcircuit": block["index"]}));
    assert!(!session.editor.sample.signals.sd_image_mounted(image.to_str().unwrap()));
    assert!(session.error("mount_sd_image", json!({"component": 0, "path": other})).contains("read-only"));
    let mounted = session.call("mount_sd_image", json!({"component": 0}));
    assert_eq!(mounted["path"], image.to_str().unwrap());
    assert_eq!(mounted["inserted"], true);
    assert!(!session.editor.dirty());
    assert!(!image.exists());
    assert!(!other.exists());
}

#[test]
fn spi_options_decode_selected_bytes_from_the_scope() {
    let mut session = Session::new();
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "input", "at": [0, 0], "label": "DATA"},
            {"kind": "input", "at": [0, 60], "label": "SCK"},
            {"kind": "input", "at": [0, 120], "label": "CS#", "initial": 1},
        ]}),
    );
    let scope = session.call("scope_configure", json!({"open": true, "depth": 512}));
    let [data, clock, select] = ["DATA", "SCK", "CS#"].map(|label| scope_channel(&scope, label));
    let clock_bit = |session: &mut Session, rising: bool, falling: bool| {
        set_input(session, 0, rising);
        set_input(session, 1, true);
        set_input(session, 0, falling);
        set_input(session, 1, false);
    };

    // Deselect mid-byte, then send a complete byte while deselected.
    set_input(&mut session, 2, false);
    for _ in 0..3 {
        clock_bit(&mut session, true, true);
    }
    set_input(&mut session, 2, true);
    for _ in 0..u8::BITS {
        clock_bit(&mut session, true, true);
    }

    // The selected byte carries different, non-palindromic patterns on the two edges.
    set_input(&mut session, 2, false);
    for shift in (0..u8::BITS).rev() {
        clock_bit(
            &mut session,
            0x96 & (1 << shift) != 0,
            0x35 & (1 << shift) != 0,
        );
    }
    set_input(&mut session, 2, true);

    for (falling, lsb_first, expected) in [
        (false, false, "0x96"),
        (false, true, "0x69"),
        (true, false, "0x35"),
        (true, true, "0xAC"),
    ] {
        let decoded = session.call(
            "scope_read",
            json!({"last": 1, "decode": {
                "protocol": "spi", "data": data, "clock": clock,
                "select": select, "falling": falling, "lsb_first": lsb_first
            }}),
        );
        let (first, last) = assert_decoded(&decoded, &[expected])[0];
        let rows = decoded["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert!(first < last && last < rows[0]["update"].as_u64().unwrap());
    }
}

#[rstest]
#[case::ps2("ps2")]
#[case::matrix("matrix")]
fn key_presses_reach_keyboards_without_a_serial_port(#[case] mode: &str) {
    let mut session = Session::new();
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call(
        "add_components",
        json!({"components": [{"kind": "keyboard", "at": [0, 0], "terminal": {"keyboardMode": mode}}]}),
    );
    let typed = session.call("type_text", json!({"component": 0, "text": "aB\n"}));
    assert_eq!(typed["characters"], 3);
    // A PS/2 port sends make and break codes; a matrix changes its lines.
    assert_eq!(typed["bytes_sent"].as_u64().unwrap() > 0, mode == "ps2");
    assert!(
        session
            .error("type_text", json!({"component": 0, "text": "é"}))
            .contains("no key")
    );
    assert!(session.editor.keyboard_capture.is_none());
}

#[test]
fn a_matrix_display_reports_its_pixels() {
    let mut session = Session::new();
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call(
        "add_components",
        json!({"components": [{"kind": "matrixDisplay", "at": [0, 0], "matrix": {"width": 8, "height": 4}}]}),
    );
    let screen = session.call("read_display", json!({"component": 0, "colors": true}));
    assert_eq!(screen["kind"], "matrix");
    assert_eq!(
        (&screen["width"], &screen["height"]),
        (&json!(8), &json!(4))
    );
    assert_eq!(screen["lit_pixels"], 0);
    assert!(screen["note"].as_str().unwrap().contains("no frame"));

    // The example drives X = 3, Y = 2 and a colour; a clock edge draws the pixel.
    session.call(
        "open_example",
        json!({"id": format!("digital:{}", Example::PixelPainter.title()), "discard_changes": true}),
    );
    let listed = session.call("get_circuit", json!({"wires": false}));
    let find = |key: &str, value: &str| {
        listed["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|component| component[key] == value)
            .unwrap_or_else(|| panic!("no component with {key} {value}"))["index"]
            .clone()
    };
    let (display, clock) = (find("kind", "matrixDisplay"), find("label", "CLK"));
    session.call("press", json!({"component": clock}));
    let screen = session.call(
        "read_display",
        json!({"component": display, "colors": true}),
    );
    assert_eq!(
        (&screen["width"], &screen["height"]),
        (&json!(8), &json!(6))
    );
    assert_eq!(screen["lit_pixels"], 1);
    assert_eq!(screen["rows"][2], "...#....");
    assert_eq!(screen["rows"].as_array().unwrap().len(), 6);
    assert_ne!(screen["rgb"][2 * 8 + 3], "000000");
    assert_eq!(screen["rgb"][0], "000000");
}

#[test]
fn led_matrix_rows_are_bounded_to_the_active_subcircuit_frame() {
    use crate::circuit::{Circuit, Kind, Node, Point, Wire};
    use crate::subcircuit::{self, Module};
    use std::sync::Arc;

    let mut matrix = Node::new(Kind::MatrixDisplay, Point(400, 0), "Matrix");
    matrix.matrix.width = 320;
    matrix.matrix.height = 320;
    let terminals: Vec<_> = matrix.positioned_pins().map(|(_, point)| point).collect();
    let mut leaf = Circuit {
        nodes: vec![matrix],
        ..Circuit::default()
    };
    for (point, (kind, label, bits, initial)) in terminals.into_iter().zip([
        (Kind::Constant, "X", 9, 319),
        (Kind::Constant, "Y", 9, 319),
        (Kind::Constant, "Color", 8, 0xE0),
        (Kind::Input, "Write", 1, 0),
    ]) {
        let mut source = Node::new(kind, Point(0, point.1), label);
        source.bits = bits;
        source.initial = initial;
        let output = source.positioned_pins().next().unwrap().1;
        leaf.nodes.push(source);
        leaf.wires.push(Wire(output, point));
    }
    let module = Arc::new(Module::from_circuit("Panel".into(), leaf).unwrap());
    let panel = subcircuit::component(module, Point(240, 0));
    let input = panel.positioned_pins().next().unwrap().1;
    let drive = Node::new(Kind::Input, Point(0, input.1), "Draw");
    let output = drive.positioned_pins().next().unwrap().1;
    let root = Circuit {
        nodes: vec![drive, panel],
        wires: vec![Wire(output, input)],
        ..Circuit::default()
    };
    let mut session = Session::new();
    session.editor.load(root, "Scoped matrix".into(), None);
    let open_panel = json!({"tab": 0, "open_subcircuit": 1});
    session.call("set_view", open_panel.clone());
    let empty = session.call("read_display", json!({"component": 0, "row": 319}));
    assert_eq!(empty["row"], 319);
    assert!(empty["note"].as_str().unwrap().contains("no frame"));
    for invalid in [-1, 320] {
        assert!(
            session
                .error("read_display", json!({"component": 0, "row": invalid}))
                .contains("row must be in 0..320")
        );
    }
    session.call("set_view", json!({"tab": 0}));
    session.call("set_inputs", json!({"values": [{"component": 0, "value": 1}]}));
    session.call("set_view", open_panel);
    let row = session.call("read_display", json!({"component": 0, "row": 319, "colors": true}));
    assert_eq!(row["height"], 320);
    assert_eq!(row["row"], 319);
    assert_eq!(row["lit_pixels"], 1);
    assert_eq!(row["rows"], json!([format!("{}#", ".".repeat(319))]));
    assert_eq!(row["rgb"].as_array().unwrap().len(), 320);
    assert_eq!(row["rgb"][319], "ff0000");
    let other = session.call("read_display", json!({"component": 0, "row": 318}));
    assert_eq!(other["rows"], json!([".".repeat(320)]));
    assert_eq!(other["lit_pixels"], 0);
    assert!(other.get("rgb").is_none());
    assert!(!session.editor.dirty());
}

#[test]
fn a_route_that_turns_on_another_net_is_reported() {
    let mut session = Session::new();
    // The automatic corner of B to the XOR's first input is at (200, 160),
    // the second input of the AND gate, which B already drives.
    let same_net = session.call(
        "connect",
        json!({"links": [{"from": {"component": 1}, "to": [200, 200]}]}),
    );
    assert!(same_net.get("warnings").is_none(), "{same_net}");

    // A corner on the second input of the AND gate, which neither end is on.
    let before = session.editor.circuit().clone();
    let blocked = session.call(
        "connect",
        json!({
            "require_clean": true,
            "links": [{"from": [200, 300], "to": [300, 160], "bend": "verticalFirst"}],
        }),
    );
    assert_eq!(blocked["applied"], false);
    assert!(
        blocked["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|issue| {
                issue["code"] == "unintendedContact" && issue["at"] == json!([200, 160])
            }),
        "{blocked}"
    );
    assert_eq!(*session.editor.circuit(), before);

    let shorted = session.call(
        "connect",
        json!({"links": [{"from": [200, 300], "to": [300, 160], "bend": "verticalFirst"}]}),
    );
    let warning = shorted["warnings"][0]
        .as_str()
        .expect("the corner is reported");
    assert!(
        warning.contains("[200, 160]") && warning.contains("component 3"),
        "{warning}"
    );

    // A corner on the wire to CARRY.
    let crossed = session.call(
        "connect",
        json!({"links": [{"from": [300, -60], "to": [460, 140], "bend": "verticalFirst"}]}),
    );
    assert!(
        crossed["warnings"][0]
            .as_str()
            .unwrap()
            .contains("an existing wire"),
        "{crossed}"
    );

    // A part placed with its pin on the middle of a wire joins that wire.
    session.call("add_wires", json!({"paths": [[[100, 700], [400, 700]]]}));
    let wires = session.editor.circuit().wires.len();
    let placed = session.call(
        "add_components",
        json!({"components": [{"kind": "input", "at": [200, 700], "label": "MID"}]}),
    );
    assert!(placed["note"].as_str().unwrap().contains("now connected"));
    assert_eq!(session.editor.circuit().wires.len(), wires + 1);
    let own = session.call(
        "connect",
        json!({"links": [{"from": {"component": 6}, "to": [300, 800]}]}),
    );
    assert!(own.get("warnings").is_none(), "{own}");

    // A digital route that passes over a pin joins it, as an analog one does.
    let passed = session.call(
        "connect",
        json!({"links": [{"from": [100, 20], "to": [300, 60], "via": [[100, 40], [300, 40]]}]}),
    );
    assert!(
        passed["warnings"][0]
            .as_str()
            .unwrap()
            .contains("[200, 40]"),
        "{passed}"
    );

    // The second route turns on the wire the first one has just drawn.
    let batch = session.call(
        "connect",
        json!({"links": [
            {"from": [0, 300], "to": [100, 400], "via": [[40, 300], [40, 400]]},
            {"from": [-40, 360], "to": [100, 500], "via": [[40, 360], [40, 500]]},
        ]}),
    );
    let warnings = batch["warnings"]
        .as_array()
        .expect("the crossing is reported");
    // The corner, and the corner of the first route that it then runs over.
    assert_eq!(warnings.len(), 2, "{batch}");
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .starts_with("Route 1 turns at [40, 360]")
    );
}

#[test]
fn an_analog_route_that_passes_over_a_pin_is_reported() {
    let mut session = Session::new();
    session.call(
        "new_circuit",
        json!({"domain": "analog", "discard_changes": true}),
    );
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "analog.resistor", "at": [0, 0]},
            {"kind": "analog.resistor", "at": [200, 0]},
        ]}),
    );
    // From the first resistor past the near pin of the second to its far pin.
    let passed = session.call(
        "connect",
        json!({"links": [{"from": [80, 0], "to": [280, 0]}]}),
    );
    let warning = passed["warnings"][0]
        .as_str()
        .expect("the contact is reported");
    assert!(
        warning.contains("[200, 0]") && warning.contains("pin `A` of component 1"),
        "{warning}"
    );

    session.call("undo", json!({}));
    let around = session.call(
        "connect",
        json!({"links": [{"from": [80, 0], "to": [280, 0], "via": [[80, 60], [280, 60]]}]}),
    );
    assert!(around.get("warnings").is_none(), "{around}");
}

#[test]
fn extracted_output_only_subcircuit_draws_with_its_output_on_the_right() {
    use crate::render::paint::{self, View};

    let mut session = Session::new();
    session.call(
        "open_example",
        json!({"id": "digital:MOS 6502 with RAM and ROM"}),
    );
    let extracted = session.call(
        "subcircuit",
        json!({"action": "extract", "components": [2]}),
    );
    let index = extracted["index"].as_u64().unwrap() as usize;
    let circuit = &session.editor.circuit();
    let block = &circuit.nodes[index];
    let pins: Vec<_> = block.positioned_pins().collect();
    assert_eq!(pins.len(), 1);
    let (pin, at) = &pins[0];
    assert!(pin.output);
    let body = paint::node_rect(&View::WORLD, block);
    assert!(body.is_positive());
    assert!(at.0 as f32 > body.right());
    assert!(
        circuit
            .wires
            .iter()
            .any(|wire| wire.0 == *at || wire.1 == *at)
    );

    session.draw();
}

#[test]
fn exporting_truth_tables_writes_the_desktop_csv_and_keeps_the_previous_file_on_failure() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("truth.csv");
    let mut session = Session::new();
    session.call(
        "update_component",
        json!({"component": 0, "set": {"label": "A,\"left\""}}),
    );
    let circuit = session.editor.circuit().clone();
    let history = session.editor.session.document().undo_len();
    let reply = session.call("export_truth_table", json!({"path": path}));
    assert_eq!(reply["saved"], json!(path));
    assert_eq!(reply["row_count"], 4);
    let expected = concat!(
        "\"A,\"\"left\"\"\",B,SUM,CARRY\r\n",
        "0,0,0,0\r\n0,1,1,0\r\n1,0,1,0\r\n1,1,0,1\r\n"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    assert_eq!(*session.editor.circuit(), circuit);
    assert_eq!(session.editor.session.document().undo_len(), history);
    assert!(session.editor.analysis.is_none());

    assert!(
        session
            .error("export_truth_table", json!({"path": "truth.csv"}))
            .contains("absolute")
    );
    session.call(
        "new_circuit",
        json!({"domain": "analog", "discard_changes": true}),
    );
    assert!(
        session
            .error("export_truth_table", json!({"path": path}))
            .contains("digital")
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), expected);
}

#[test]
fn exporting_memory_streams_a_live_byte_range_beyond_the_json_read_limit() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("memory.bin");
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "sram", "at": [0, 0], "bits": 8, "addressBits": 13}
        ]}),
    );
    let circuit = session.editor.circuit().clone();
    let history = session.editor.session.document().undo_len();
    session.call(
        "memory_write",
        json!({"component": 0, "start": 4095, "words": [254, 1, 169]}),
    );
    let reply = session.call(
        "export_memory",
        json!({"component": 0, "start": 1, "count": 4097, "path": path}),
    );
    assert_eq!(reply["format"], "binary");
    assert_eq!(reply["start"], 1);
    assert_eq!(reply["count"], 4097);
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes.len(), 4097);
    assert!(bytes[..4094].iter().all(|&byte| byte == 0));
    assert_eq!(&bytes[4094..], [254, 1, 169]);
    assert_eq!(*session.editor.circuit(), circuit);
    assert_eq!(session.editor.session.document().undo_len(), history);
    let error = session.error(
        "export_memory",
        json!({"component": 0, "start": 8191, "count": 2, "path": path}),
    );
    assert!(error.contains("must fit within 8192 words"));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn exporting_a_wide_rom_inside_a_live_subcircuit_writes_desktop_hex_lines() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("rom.hex");
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "rom", "at": [0, 0], "bits": 12, "addressBits": 4}
        ]}),
    );
    session.call(
        "memory_write",
        json!({"component": 0, "start": 2, "words": "FAB 123 0A"}),
    );
    let instance = session.call(
        "subcircuit",
        json!({"action": "extract", "components": [0], "name": "ROM fixture"}),
    );
    session.call("set_view", json!({"open_subcircuit": instance["index"]}));
    let reply = session.call(
        "export_memory",
        json!({"component": 0, "start": 2, "count": 4, "path": path}),
    );
    assert_eq!(reply["format"], "hex");
    assert_eq!(reply["word_bits"], 12);
    assert_eq!(std::fs::read_to_string(path).unwrap(), "FAB\n123\nA\n0\n");
}

#[test]
fn an_unknown_word_discards_partial_output_and_preserves_the_existing_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("memory.bin");
    std::fs::write(&path, b"previous contents").unwrap();
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "registerBank", "at": [200, 0], "bits": 8, "addressBits": 2},
            {"kind": "input", "at": [0, 20], "initial": 1},
            {"kind": "input", "at": [0, 40], "bits": 2, "initial": 1},
            {"kind": "input", "at": [0, 60]}
        ]}),
    );
    session.call(
        "connect",
        json!({"links": [
            {"from": {"component": 1}, "to": {"component": 0, "pin": "Write enable"}},
            {"from": {"component": 2}, "to": {"component": 0, "pin": "Write address"}},
            {"from": {"component": 3}, "to": {"component": 0, "pin": "Clock"}}
        ]}),
    );
    // Write word one with Data in undriven. The exporter writes word zero first.
    set_input(&mut session, 3, true);
    let error = session.error(
        "export_memory",
        json!({"component": 0, "count": 2, "path": path}),
    );
    assert!(error.contains("Address 0x1 has no known value"), "{error}");
    assert_eq!(std::fs::read(path).unwrap(), b"previous contents");
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn batched_component_discovery_uses_native_choices_and_drops_irrelevant_properties() {
    let mut session = Session::new();
    let reply = session.call("describe_component", json!({
        "kinds": ["mux", "add", "register", "clock", "analog.resistor", {"kind": "subcircuit", "builtin": "7400"}],
    }));
    let parts = reply["components"].as_array().unwrap();
    assert_eq!(parts.len(), 6);
    let properties = |index: usize| &parts[index]["property_schema"]["properties"];
    assert!(properties(0).get("selectorBits").is_some());
    assert!(properties(0).get("duty").is_none());
    assert_eq!(properties(1)["bits"]["anyOf"][0]["maximum"], 64);
    assert_eq!(properties(2)["enable"]["type"], "boolean");
    assert_eq!(properties(3)["realtime"]["default"], true);
    assert!(properties(4)["value"]["minimum"].is_number());
    assert!(properties(4).get("bits").is_none());
    assert_eq!(parts[5]["builtin"], "7400");

    let single = session.call("describe_component", json!({"kind": "output"}));
    let number_format = &single["property_schema"]["properties"]["numberFormat"];
    assert_eq!(number_format["default"], single["numberFormat"]);
    assert!(
        number_format["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("hexadecimal"))
    );
    assert!(
        !number_format["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("hex"))
    );
    session.error("describe_component", json!({"kinds": []}));
    session.error(
        "describe_component",
        json!({"kind": "clock", "kinds": ["clock"]}),
    );
}
