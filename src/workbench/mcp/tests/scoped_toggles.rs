use super::Session;
use crate::circuit::{Circuit, GRID, Kind, Node, Point, Wire};
use crate::keypad::KeypadMode;
use crate::render::paint::{self, View};
use crate::subcircuit::{self, Module};
use serde_json::json;
use std::sync::Arc;

fn two_control_instances() -> Session {
    let mut switches = Node::new(Kind::DipSwitch, Point(0, 0), "Switches");
    switches.bits = 4;
    switches.initial = 1;
    switches.remember_dip = true;
    let mut output = Node::new(Kind::Output, Point(300, 0), "Q");
    output.bits = 4;
    let mut telephone = Node::new(Kind::DigitKeypad, Point(140, 340), "Tone keypad");
    telephone.keypad_mode = KeypadMode::Tone;
    let leaf = Circuit {
        wires: vec![Wire(switches.pos, output.pos)],
        nodes: vec![
            switches,
            Node::new(Kind::DigitKeypad, Point(140, 140), "Key bus"),
            output,
            telephone,
        ],
        ..Circuit::default()
    };
    let leaf = Arc::new(Module::from_circuit("Panel".into(), leaf).unwrap());
    let parent = Arc::new(
        Module::from_circuit(
            "Parent".into(),
            Circuit {
                nodes: vec![
                    subcircuit::component(leaf.clone(), Point(0, 0)),
                    subcircuit::component(leaf, Point(0, 180)),
                    Node::new(Kind::Output, Point(300, 0), "Y"),
                ],
                ..Circuit::default()
            },
        )
        .unwrap(),
    );
    let mut session = Session::new();
    session.editor.load(
        Circuit {
            nodes: vec![subcircuit::component(parent, Point(0, 0))],
            ..Circuit::default()
        },
        "Scoped controls".into(),
        None,
    );
    session.call("set_simulation", json!({"running": false}));
    session
}

fn open_panel(session: &mut Session, instance: usize) {
    session.call("set_view", json!({"tab": 0, "open_subcircuit": 0}));
    session.call("set_view", json!({"open_subcircuit": instance}));
}

fn control_values(session: &mut Session) -> Vec<u64> {
    let sample = session.call(
        "read_signals",
        json!({"points": [{"component": 0}, {"component": 1}, {"component": 2}]}),
    );
    sample["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|point| point["value"]["value"].as_u64().unwrap())
        .collect()
}

#[test]
fn mcp_toggles_only_the_active_instances_live_switches_and_key_bus() {
    let mut session = two_control_instances();
    let document = session.editor.mcp_document();
    open_panel(&mut session, 0);
    assert_eq!(control_values(&mut session), [1, 0, 1]);
    let toggle = session.call("press", json!({"component": 0, "bit": 2}));
    assert_eq!(toggle["value"]["value"], 5);
    let highest_key = session.call("press", json!({"component": 1, "bit": 11}));
    assert_eq!(highest_key["value"]["value"], 1 << 11);
    assert_eq!(control_values(&mut session), [5, 1 << 11, 5]);

    for (args, expected) in [
        (json!({"component": 0}), "with `bit`"),
        (json!({"component": 0, "bit": -1}), "between 0 and 3"),
        (json!({"component": 1, "bit": 12}), "between 0 and 11"),
        (
            json!({"component": 0, "bit": 0, "action": "press"}),
            "Use `click`",
        ),
        (json!({"component": 3, "bit": 12}), "must be below 12"),
    ] {
        assert!(session.error("press", args).contains(expected));
    }
    assert_eq!(control_values(&mut session), [5, 1 << 11, 5]);

    open_panel(&mut session, 1);
    assert_eq!(control_values(&mut session), [1, 0, 1]);
    open_panel(&mut session, 0);
    assert_eq!(control_values(&mut session), [5, 1 << 11, 5]);
    session.call("press", json!({"component": 0, "bit": 2}));
    session.call("press", json!({"component": 1, "bit": 11}));
    assert_eq!(control_values(&mut session), [1, 0, 1]);
    assert_eq!(session.editor.visible_circuit().nodes[0].initial, 1);
    assert_eq!(session.editor.mcp_document(), document);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.dirty());
}

#[test]
fn canvas_clicks_flip_a_switch_and_a_bus_key_in_one_instance() {
    let mut session = two_control_instances();
    open_panel(&mut session, 1);
    assert_eq!(control_values(&mut session), [1, 0, 1]);
    let circuit = session.editor.visible_circuit();
    let switches = &circuit.nodes[0];
    let keypad = &circuit.nodes[1];
    let switch = View::WORLD.at(switches.transform(Point(-2 * GRID, 0)));
    let key = View::WORLD.at(keypad.transform(Point(26, -42)));
    assert_eq!(paint::dip_bit_at(&View::WORLD, switches, switch), Some(1));
    assert_eq!(paint::keypad_digit_at(&View::WORLD, keypad, key), Some(1));
    session.editor.canvas_click(&View::WORLD, switch, false);
    session.editor.canvas_click(&View::WORLD, key, false);
    assert_eq!(control_values(&mut session), [3, 2, 3]);

    open_panel(&mut session, 0);
    assert_eq!(control_values(&mut session), [1, 0, 1]);
    assert!(!session.editor.dirty());
}

#[test]
fn root_keypad_rejects_keys_outside_the_simulator_control_width() {
    let mut keypad = Node::new(Kind::DigitKeypad, Point(0, 0), "Key bus");
    keypad.bits = 4;
    let mut session = Session::new();
    session.editor.load(
        Circuit {
            nodes: vec![keypad],
            ..Circuit::default()
        },
        "Narrow keypad".into(),
        None,
    );
    let accepted = session.call("press", json!({"component": 0, "bit": 3}));
    assert_eq!(accepted["value"]["value"], 8);
    let error = session.error("press", json!({"component": 0, "bit": 4}));
    assert!(error.contains("must be below 4"), "{error}");
    let sample = session.call("read_signals", json!({"points": [{"component": 0}]}));
    assert_eq!(sample["points"][0]["value"]["value"], 8);
}
