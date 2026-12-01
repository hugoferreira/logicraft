use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point};
use crate::render::paint::{self, View};
use crate::subcircuit::Module;
use crate::workbench::{Selected, tests::conflicting_circuit};
use eframe::egui::vec2;
use serde_json::json;
use std::sync::Arc;

#[test]
fn finder_matches_labels_and_types_and_focuses_the_window_result() {
    let mut person = Session::new();
    let mut agent = Session::new();
    for session in [&mut person, &mut agent] {
        session.half_adder();
        session.call(
            "set_view",
            json!({"zoom":0.4,"inspector":"signals","tool":"wire"}),
        );
    }
    let result = agent.call("find_component", json!({"query":" OUTput sUm "}));
    assert_eq!(result["count"], 1);
    assert_eq!(result["matches"][0]["index"], 4);
    assert_eq!(result["matches"][0]["label"], "SUM");
    assert_eq!(result["matches"][0]["kind"], "output");
    assert!(agent.editor.selected.is_none());

    let page = agent.call(
        "find_component",
        json!({"query":"output","offset":1,"limit":1}),
    );
    assert_eq!(page["count"], 2);
    assert_eq!(page["matches"].as_array().unwrap().len(), 1);
    assert_eq!(page["matches"][0]["label"], "CARRY");
    let empty = agent.call("find_component", json!({"query":"not-a-part"}));
    assert_eq!(empty["count"], 0);
    assert_eq!(empty["matches"], json!([]));

    let history = agent.editor.history.undo_len();
    person.editor.center_node(4);
    agent.editor.open_finder();
    let focused = agent.call("set_view", json!({"focus_component":4}));
    assert_eq!(focused["selection"]["components"], json!([4]));
    assert_eq!(agent.editor.zoom, 0.8);
    assert_eq!(agent.editor.pan, person.editor.pan);
    assert_eq!(agent.editor.fit, person.editor.fit);
    assert_eq!(agent.editor.signals_tab, person.editor.signals_tab);
    assert!(agent.editor.finder.is_none());
    assert_eq!(agent.editor.history.undo_len(), history);

    let before = agent.editor.pan;
    let error = agent.error("set_view", json!({"focus_component":80}));
    assert!(error.contains("no component"), "{error}");
    assert!(matches!(agent.editor.selected, Some(Selected::Node(4))));
    assert_eq!(agent.editor.pan, before);
}

#[test]
fn finder_uses_indices_from_the_nested_read_only_view() {
    let mut session = Session::new();
    let leaf = Circuit {
        nodes: vec![
            Node::new(Kind::Input, Point(20, 40), "Leaf drive"),
            Node::new(Kind::Output, Point(120, 40), "Leaf signal"),
        ],
        ..Circuit::default()
    };
    let leaf = Arc::new(Module::from_circuit("Leaf".into(), leaf).unwrap());
    let outer = Circuit {
        nodes: vec![
            Node::new(Kind::Input, Point(0, 0), "Outer drive"),
            crate::subcircuit::component(leaf, Point(100, 0)),
        ],
        ..Circuit::default()
    };
    let outer = Arc::new(Module::from_circuit("Outer".into(), outer).unwrap());
    let root = Circuit {
        nodes: vec![crate::subcircuit::component(outer, Point(0, 0))],
        ..Circuit::default()
    };
    session.editor.load(root, "Nested finder".into(), None);
    session.call("set_view", json!({"open_subcircuit":0}));
    session.call("set_view", json!({"open_subcircuit":1}));
    let result = session.call("find_component", json!({"query":"output leaf"}));
    assert_eq!(result["subcircuit_path"], json!([0, 1]));
    assert_eq!(result["count"], 1);
    assert_eq!(result["matches"][0]["index"], 1);
    assert_eq!(result["matches"][0]["label"], "Leaf signal");
    let state = session.call(
        "set_view",
        json!({"focus_component":result["matches"][0]["index"]}),
    );
    assert_eq!(state["read_only"], true);
    assert_eq!(state["selection"]["components"], json!([1]));
    let node = &session.editor.visible_circuit().nodes[1];
    let center = paint::node_rect(&View::WORLD, node).center();
    assert_eq!(session.editor.pan, -center.to_vec2() * session.editor.zoom);
    assert!(
        session
            .error("next_conflict", json!({}))
            .contains("top-level digital")
    );
    assert!(!session.editor.dirty());
}

#[test]
fn next_conflict_shares_the_window_cursor_and_highlight() {
    let mut person = Session::new();
    let mut agent = Session::new();
    for session in [&mut person, &mut agent] {
        session
            .editor
            .load(conflicting_circuit(), "Conflicts".into(), None);
    }
    for (point, wire) in [(Point(0, 0), 0), (Point(0, 160), 4), (Point(0, 0), 0)] {
        assert_eq!(person.editor.next_conflict(), Some(point));
        let result = agent.call("next_conflict", json!({}));
        assert_eq!(result["at"], json!([point.0, point.1]));
        assert_eq!(result["selection"]["wires"], json!([wire]));
        assert_eq!(result["issue"], json!(person.editor.notice));
        assert_eq!(agent.editor.conflict_cursor, person.editor.conflict_cursor);
        assert_eq!(
            agent.editor.highlighted_net(),
            person.editor.highlighted_net()
        );
        assert_eq!(agent.editor.pan, person.editor.pan);
    }
    let signals = &agent.editor.sample.signals;
    assert_eq!(
        agent.editor.highlighted_net(),
        signals.scoped_net(0, Point(400, 0))
    );
    assert_ne!(
        agent.editor.highlighted_net(),
        signals.scoped_net(0, Point(80, -20))
    );
    assert!(!agent.editor.dirty());
}

#[test]
fn empty_conflict_navigation_preserves_the_view() {
    let mut session = Session::new();
    session.half_adder();
    session.call(
        "set_view",
        json!({"select":{"components":[4]},"zoom":1,"center":[120,80]}),
    );
    let result = session.call("next_conflict", json!({}));
    assert!(result["at"].is_null());
    assert!(result["issue"].is_null());
    assert_eq!(result["selection"]["components"], json!([4]));
    assert_eq!(session.editor.pan, vec2(-120.0, -80.0));
    session.call(
        "open_example",
        json!({"id":"analog:rc","discard_changes":true}),
    );
    assert!(
        session
            .error("next_conflict", json!({}))
            .contains("top-level digital")
    );
}
