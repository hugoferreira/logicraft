use super::{Session, coverage::scope_channel};
use crate::circuit::{Point, Signal};
use serde_json::json;

fn keyboard(mode: &str) -> Session {
    let mut session = Session::new();
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "keyboard", "at": [0, 0], "terminal": {"keyboardMode": mode}}
        ]}),
    );
    session
}

#[test]
fn unsupported_text_does_not_send_a_valid_prefix_to_ps2() {
    let mut session = keyboard("ps2");
    assert!(
        session
            .error("type_text", json!({"component": 0, "text": "aé"}))
            .contains("no key")
    );

    session.editor.advance_clocks(0.0);
    session.editor.advance_clocks(1.1 / 36_000.0);
    assert_eq!(
        session.editor.sample.signals.at(Point(140, 20)),
        Signal::Bits(1, 1)
    );
}

#[test]
fn shifted_text_and_named_shortcuts_send_ps2_make_and_break_codes() {
    let mut session = keyboard("ps2");
    let typed = session.call("type_text", json!({"component": 0, "text": "?"}));
    assert_eq!(typed["bytes_sent"], 6);
    let pressed = session.call(
        "press_key",
        json!({"component": 0, "key": "ArrowUp", "modifiers": {"ctrl": true}}),
    );
    assert_eq!(pressed["bytes_sent"], 8);

    let expected = [
        0x12, 0x4a, 0xf0, 0x4a, 0xf0, 0x12, 0x14, 0xe0, 0x75, 0xe0, 0xf0, 0x75, 0xf0, 0x14,
    ];
    session.editor.advance_clocks(0.0);
    for (frame, byte) in expected.into_iter().enumerate() {
        let mut data = 0;
        for bit in 0..11 {
            let phase = (frame * 11 + bit) * 3 + 1;
            session
                .editor
                .advance_clocks((phase as f64 + 0.1) / 36_000.0);
            assert_eq!(
                session.editor.sample.signals.at(Point(140, 20)),
                Signal::Bits(0, 1)
            );
            match session.editor.sample.signals.at(Point(140, 0)) {
                Signal::Bits(value, 1) => data |= value << bit,
                other => panic!("PS/2 data pin is {other:?}"),
            }
        }
        assert_eq!(data & 1, 0, "start bit");
        assert_eq!(data >> 10, 1, "stop bit");
        assert_eq!((data >> 1) & 0xff, byte, "frame {frame}");
        assert_eq!(((data >> 1) & 0x1ff).count_ones() % 2, 1, "odd parity");
    }
}

#[test]
fn full_printable_layout_and_shortcuts_drive_matrix_pins() {
    let mut session = keyboard("matrix");
    let printable: String = (' '..='~').collect();
    let typed = session.call("type_text", json!({"component": 0, "text": printable}));
    assert_eq!(typed["characters"], 95);
    assert_eq!(typed["bytes_sent"], 0);
    session.call(
        "scope_configure",
        json!({"open": true, "depth": 32, "add": [
            {"at": {"component": 0, "pin": "Columns"}, "label": "Columns"},
            {"at": {"component": 0, "pin": "Rows"}, "label": "Rows"}
        ]}),
    );
    assert!(
        session
            .error(
                "press_key",
                json!({"component": 0, "key": "F1", "modifiers": {"shift": true}})
            )
            .contains("does not send")
    );
    session.call("type_text", json!({"component": 0, "text": "?"}));
    session.call(
        "press_key",
        json!({"component": 0, "key": "ArrowUp", "modifiers": {"ctrl": true}}),
    );
    let trace = session.call("scope_read", json!({}));
    let mut rows = trace["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["values"].clone())
        .collect::<Vec<_>>();
    rows.dedup();
    assert!(
        rows.ends_with(&[
            json!(["0xFC", "0x3F"]),
            json!(["0xFF", "0xFF"]),
            json!(["0xF5", "0x3F"]),
            json!(["0xFF", "0xFF"]),
        ]),
        "{rows:?}"
    );
}

#[test]
fn uart_shortcuts_transmit_window_control_sequences() {
    let mut session = keyboard("uart");
    let scope = session.call(
        "scope_configure",
        json!({"open": true, "depth": 512, "add": [
            {"at": {"component": 0, "pin": "TX"}, "label": "TX"}
        ]}),
    );
    let channel = scope_channel(&scope, "TX");
    assert!(
        session
            .error("press_key", json!({"component": 0, "key": "A"}))
            .contains("does not send")
    );
    assert_eq!(
        session.call(
            "press_key",
            json!({"component": 0, "key": "C", "modifiers": {"ctrl": true}})
        )["bytes_sent"],
        1
    );
    assert_eq!(
        session.call("press_key", json!({"component": 0, "key": "ArrowUp"}))["bytes_sent"],
        3
    );
    for sample in 0..220 {
        session.editor.advance_clocks(f64::from(sample) / 38_400.0);
    }
    let decoded = session.call(
        "scope_read",
        json!({"decode": {"protocol": "uart", "data": channel, "baud": 9600}}),
    );
    let labels = decoded["decoded"]
        .as_array()
        .unwrap()
        .iter()
        .map(|event| event["label"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(labels.len(), 4, "{decoded}");
    for (label, expected) in labels.into_iter().zip(["03", "1B", "5B", "41"]) {
        assert!(label.contains(expected), "{label} expected {expected}");
    }
}
