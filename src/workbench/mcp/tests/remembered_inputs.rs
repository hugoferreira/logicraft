use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Signal};
use serde_json::json;

fn banks() -> Session {
    let mut first = Node::new(Kind::DipSwitch, Point(0, 0), "Bank A");
    first.bits = 4;
    first.initial = 1;
    first.remember_dip = true;
    let mut live = Node::new(Kind::Input, Point(0, 120), "Live");
    live.bits = 4;
    let mut second = Node::new(Kind::DipSwitch, Point(0, 240), "Bank B");
    second.bits = 4;
    second.initial = 2;
    second.remember_dip = true;
    let mut session = Session::new();
    session.editor.load(
        Circuit {
            nodes: vec![first, live, second],
            ..Circuit::default()
        },
        "Switch banks".into(),
        None,
    );
    session.call("set_simulation", json!({"running": false}));
    session
}

fn startup_values(session: &Session) -> Vec<u64> {
    session
        .editor
        .circuit()
        .nodes
        .iter()
        .map(|node| node.initial)
        .collect()
}

#[test]
fn a_mixed_input_batch_undoes_all_remembered_banks_together() {
    let mut session = banks();
    let original = session.editor.mcp_document();
    let set = session.call(
        "set_inputs",
        json!({"values": [
            {"component": 0, "value": 3},
            {"component": 2, "value": 6},
            {"component": 1, "value": 5},
            {"component": 0, "value": 7},
        ]}),
    );
    assert_eq!(startup_values(&session), [7, 0, 6]);
    assert_eq!(set["set"][2]["value"]["value"], 5);
    assert_eq!(session.editor.session.document().undo_len(), 1);
    let edited = session.editor.mcp_document();
    let undone = session.call("undo", json!({}));
    assert_eq!(undone["steps"], 1);
    assert_eq!(undone["can_undo"], false);
    assert_eq!(session.editor.mcp_document(), original);
    assert!(!session.editor.dirty());

    let redone = session.call("redo", json!({}));
    assert_eq!(redone["steps"], 1);
    assert_eq!(session.editor.mcp_document(), edited);
    assert_eq!(startup_values(&session), [7, 0, 6]);
}

#[test]
fn repeated_live_writes_still_propagate_when_saved_positions_return_to_start() {
    let mut session = banks();
    session.call(
        "set_inputs",
        json!({"values": [{"component": 2, "value": 6}]}),
    );
    session.call("undo", json!({}));
    let before = session.editor.mcp_document();

    let scope = session.call(
        "scope_configure",
        json!({"open": true, "add": [{"at": {"component": 0}, "label": "Checked bank output"}]}),
    );
    let channel = scope["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|channel| channel["label"] == "Checked bank output")
        .unwrap()["channel"]
        .as_u64()
        .unwrap() as usize;
    session.call(
        "set_inputs",
        json!({"values": [
            {"component": 0, "value": 3},
            {"component": 0, "value": 1},
        ]}),
    );
    let trace = session.call("scope_read", json!({"last": 2}));
    let recent: Vec<_> = trace["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["values"][channel].as_str().unwrap())
        .collect();
    assert_eq!(
        recent,
        [Signal::Bits(3, 4).display(), Signal::Bits(1, 4).display()]
    );

    assert_eq!(session.editor.mcp_document(), before);
    assert!(!session.editor.dirty());
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(session.editor.session.document().can_redo());

    assert!(
        session
            .error(
                "set_inputs",
                json!({"values": [
                    {"component": 0, "value": 5},
                    {"component": 2, "value": 16},
                ]}),
            )
            .contains("does not fit")
    );
    assert_eq!(session.editor.mcp_document(), before);
    assert!(session.editor.session.document().can_redo());
    session.call("redo", json!({}));
    assert_eq!(startup_values(&session), [1, 0, 6]);
}
