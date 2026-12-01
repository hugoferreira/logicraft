//! Round trips over the bundled examples, agreement between the tool list,
//! its sources and its documentation, and the tools with a single scenario.
use super::Session;
use crate::circuit::SymbolLayout;
use crate::examples::Example;
use crate::workbench::mcp::definitions;
use rstest::rstest;
use serde_json::{Value, json};
use std::collections::BTreeSet;

const GUIDE: &str = include_str!("../../../../docs/mcp.md");
const TOOL_SOURCES: [&str; 8] = [
    include_str!("../../../mcp/mod.rs"),
    include_str!("../mod.rs"),
    include_str!("../edit.rs"),
    include_str!("../simulate.rs"),
    include_str!("../analyse.rs"),
    include_str!("../scope_control.rs"),
    include_str!("../scope_view.rs"),
    include_str!("../view.rs"),
];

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
        let opened = session.editor.circuit.clone();

        let document = session.call("get_circuit", json!({"document": true}));
        session.call("replace_circuit", json!({"document": document["document"]}));
        assert_eq!(session.editor.circuit, opened, "{id}: replace_circuit");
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
        assert_eq!(session.editor.circuit, opened, "{id}: update_component");
    }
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
    assert_eq!(session.editor.circuit.symbol.layout, SymbolLayout::Dil);
    assert_eq!(session.editor.circuit.nodes[4].pin_number, Some(7));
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
    assert_eq!(session.editor.circuit.symbol.layout, SymbolLayout::Default);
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
    assert_eq!(session.editor.history.undo_len(), 1);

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
    assert_eq!(session.editor.circuit.nodes.len(), 6);
}

fn scope_channel(scope: &Value, label: &str) -> u64 {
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

#[test]
fn an_spi_command_and_its_reply_decode_from_the_scope() {
    use crate::runtime::Command;
    use crate::storage::sdcard::image_factory;

    let folder = tempfile::tempdir().unwrap();
    let image = folder.path().join("card.img");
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
    session.editor.command(Command::MountSdImage {
        image: image.to_str().unwrap().into(),
        open: image_factory(),
    });
    session.editor.settle();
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

    let clock_byte = |session: &mut Session, byte: u8| {
        for shift in (0..u8::BITS).rev() {
            clock_rising_bit(session, 2, 1, byte & (1 << shift) != 0);
        }
    };
    // CMD8 (0x48, argument 0x000001AA, CRC 0x87), then six dummy bytes to read
    // the reply. The card answers R7: a leading 0xFF, then the status 0x01
    // and the echoed argument 0x000001AA.
    for byte in [0x48, 0x00, 0x00, 0x01, 0xAA, 0x87] {
        clock_byte(&mut session, byte);
    }
    for _ in 0..6 {
        clock_byte(&mut session, 0xFF);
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
    let wires = session.editor.circuit.wires.len();
    let placed = session.call(
        "add_components",
        json!({"components": [{"kind": "input", "at": [200, 700], "label": "MID"}]}),
    );
    assert!(placed["note"].as_str().unwrap().contains("now connected"));
    assert_eq!(session.editor.circuit.wires.len(), wires + 1);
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
