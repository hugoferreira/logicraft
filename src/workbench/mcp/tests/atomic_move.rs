use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use serde_json::json;

fn pin(node: &Node, output: bool) -> Point {
    node.positioned_pins()
        .find(|(pin, _)| pin.output == output)
        .unwrap()
        .1
}

#[test]
fn a_combined_move_and_rotation_does_not_join_a_temporary_contact() {
    let mut session = Session::new();
    let gate = Node::new(Kind::Not, Point(0, 0), "Gate");
    let delta = Point(200, 200);
    let temporary = pin(&gate, true) + delta;
    let wire = Wire(temporary - Point(20, 0), temporary + Point(20, 0));
    let original = Circuit {
        nodes: vec![gate],
        wires: vec![wire],
        ..Circuit::default()
    };
    session
        .editor
        .load(original.clone(), "Transient contact".into(), None);
    let moved = session.call(
        "move_items",
        json!({"components": [0], "dx": 200, "dy": 200, "rotate": "clockwise"}),
    );
    assert_eq!(moved["components"][0]["at"], json!([200, 200]));
    assert_eq!(moved["components"][0]["rotation"], 1);
    assert_eq!(session.editor.circuit.wires, [wire]);
    assert_eq!(session.editor.history.undo_len(), 1);
    let after = session.editor.circuit.clone();
    session.call("undo", json!({}));
    assert_eq!(session.editor.circuit, original);
    session.call("redo", json!({}));
    assert_eq!(session.editor.circuit, after);
}

#[test]
fn a_combined_group_transform_keeps_its_live_connections_through_undo_and_redo() {
    let mut session = Session::new();
    let input = Node::new(Kind::Input, Point(0, 0), "A");
    let gate = Node::new(Kind::Not, Point(160, 0), "Gate");
    let output = Node::new(Kind::Output, Point(400, 0), "Y");
    let separation = output.pos - gate.pos;
    let original = Circuit {
        wires: vec![
            Wire(pin(&input, true), pin(&gate, false)),
            Wire(pin(&gate, true), pin(&output, false)),
        ],
        nodes: vec![input, gate, output],
        ..Circuit::default()
    };
    session
        .editor
        .load(original.clone(), "Inverter".into(), None);
    let table = session.call("truth_table", json!({}));
    session.call(
        "move_items",
        json!({"components": [1, 2], "wires": [1], "dx": 320, "dy": 360,
            "rotate": "counterclockwise"}),
    );
    let moved = &session.editor.circuit;
    assert_eq!(moved.nodes[0], original.nodes[0]);
    assert_eq!(moved.nodes[1].rotation, 3);
    assert_eq!(
        moved.nodes[2].pos - moved.nodes[1].pos,
        Point(-separation.1, separation.0)
    );
    assert_eq!(session.editor.history.undo_len(), 1);
    let after = moved.clone();
    assert_eq!(session.call("truth_table", json!({})), table);
    session.call("undo", json!({}));
    assert_eq!(session.editor.circuit, original);
    session.call("redo", json!({}));
    assert_eq!(session.editor.circuit, after);
    assert_eq!(session.call("truth_table", json!({})), table);
}

#[test]
fn an_extreme_negative_offset_is_rejected_before_editing() {
    let mut session = Session::new();
    session.half_adder();
    let before = session.editor.circuit.clone();
    let history = session.editor.history.undo_len();
    let error = session.error(
        "move_items",
        json!({"components": [2], "dx": i32::MIN, "rotate": "clockwise"}),
    );
    assert!(error.contains("coordinates must be within"), "{error}");
    assert_eq!(session.editor.circuit, before);
    assert_eq!(session.editor.history.undo_len(), history);
}
