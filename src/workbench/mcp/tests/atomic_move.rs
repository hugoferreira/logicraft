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

#[test]
fn arrange_vertical_alignment_reuses_the_router_and_retains_a_branch() {
    let mut session = Session::new();
    let source = Node::new(Kind::Input, Point(0, 0), "A");
    let anchor = Node::new(Kind::Output, Point(400, 0), "X");
    let moved = Node::new(Kind::Output, Point(480, 160), "Y");
    let junction = Point(160, 0);
    let corner = Point(160, 160);
    let original = Circuit {
        wires: vec![
            Wire(pin(&source, true), junction),
            Wire(junction, pin(&anchor, false)),
            Wire(junction, corner),
            Wire(corner, pin(&moved, false)),
        ],
        nodes: vec![source, anchor, moved],
        ..Circuit::default()
    };
    session.editor.load(original.clone(), "Fanout".into(), None);
    let table = session.call("truth_table", json!({}));
    let args = json!({"components": [1, 2], "action": "align", "axis": "vertical", "anchor": 1});

    assert_eq!(session.call("arrange", args.clone())["changed"], 1);
    let after = session.editor.circuit.clone();
    assert_eq!(after.nodes[2].pos, Point(400, 160));
    assert_eq!(after.nodes[..2], original.nodes[..2]);
    assert_eq!(session.call("truth_table", json!({})), table);
    assert_eq!(session.call("list_issues", json!({}))["layout"], json!([]));
    assert_eq!(session.editor.history.undo_len(), 1);

    assert_eq!(session.call("arrange", args)["changed"], 0);
    assert_eq!(session.editor.history.undo_len(), 1);
    session.call("undo", json!({}));
    assert_eq!(session.editor.circuit, original);
    session.call("redo", json!({}));
    assert_eq!(session.editor.circuit, after);
}

#[test]
fn arrange_rejects_an_accidental_short_without_an_edit() {
    let mut session = Session::new();
    let circuit = Circuit {
        nodes: vec![
            Node::new(Kind::Not, Point(0, 0), "First"),
            Node::new(Kind::Not, Point(160, 0), "Second"),
        ],
        ..Circuit::default()
    };
    session
        .editor
        .load(circuit.clone(), "Separate gates".into(), None);
    let error = session.error(
        "arrange",
        json!({"components": [0], "action": "move", "direction": "right", "steps": 8}),
    );
    assert!(error.contains("join previously separate nets"), "{error}");
    assert_eq!(session.editor.circuit, circuit);
    assert_eq!(session.editor.history.undo_len(), 0);
}

#[test]
fn arrange_routes_around_an_obstacle_after_moving_a_gate() {
    let mut session = Session::new();
    let source = Node::new(Kind::Input, Point(0, 0), "A");
    let blocker = Node::new(Kind::Not, Point(200, 0), "Other gate");
    let moved = Node::new(Kind::Not, Point(420, 160), "Moved gate");
    let sink = Node::new(Kind::Output, Point(720, 0), "Y");
    let mut circuit = Circuit::default();
    circuit.wire_path(&[
        pin(&source, true),
        Point(100, 0),
        Point(100, 160),
        pin(&moved, false),
    ]);
    circuit.wire_path(&[
        pin(&moved, true),
        Point(560, 160),
        Point(560, 0),
        pin(&sink, false),
    ]);
    circuit.nodes = vec![source, blocker, moved, sink];
    session.editor.load(circuit, "Obstacle".into(), None);
    let table = session.call("truth_table", json!({}));

    let reply = session.call(
        "arrange",
        json!({"components": [2], "action": "move", "direction": "up", "steps": 8}),
    );
    assert_eq!(reply["changed"], 1);
    assert_eq!(session.editor.circuit.nodes[2].pos, Point(420, 0));
    assert_eq!(session.call("truth_table", json!({})), table);
    let lint = session.call("list_issues", json!({}));
    assert_eq!(lint["layout_metrics"]["bends"], 4);
    assert!(lint["layout"].as_array().unwrap().iter().all(|finding| {
        // The unused blocker starts with an open input.
        finding["rule"] == "C2" && finding["components"] == json!([1])
    }));
}
