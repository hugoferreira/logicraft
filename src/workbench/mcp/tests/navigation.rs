use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use crate::render::paint::{self, View};
use crate::subcircuit::Module;
use crate::workbench::{Selected, Tool, tests::conflicting_circuit};
use eframe::egui::vec2;
use rstest::rstest;
use serde_json::{Value, json};
use std::sync::Arc;

#[test]
fn select_all_uses_the_resulting_view_and_preserves_its_tool_and_document() {
    let mut session = Session::new();
    let leaf = Circuit {
        nodes: vec![
            Node::new(Kind::Input, Point(20, 40), "Drive"),
            Node::new(Kind::Output, Point(120, 40), "Signal"),
        ],
        wires: vec![Wire(Point(20, 40), Point(120, 40))],
        ..Circuit::default()
    };
    let leaf = Arc::new(Module::from_circuit("Leaf".into(), leaf).unwrap());
    let root = Circuit {
        nodes: vec![crate::subcircuit::component(leaf, Point(0, 0))],
        ..Circuit::default()
    };
    session.editor.load(root, "Select all".into(), None);

    let root_selection = session.call("set_view", json!({"select":{"all":true}}));
    assert_eq!(
        root_selection["selection"],
        json!({"components":[0],"wires":[]})
    );
    let opened = session.call(
        "set_view",
        json!({"open_subcircuit":0,"tool":"pan","select":{"all":true}}),
    );
    assert_eq!(opened["active_tab"], 1);
    assert_eq!(opened["read_only"], true);
    assert_eq!(opened["selection"], json!({"components":[0,1],"wires":[0]}));
    assert!(matches!(session.editor.tool, Tool::Pan));

    for (select, message) in [
        (json!({"all":1}), "must be a boolean"),
        (json!({"all":true,"components":[0]}), "cannot be combined"),
        (json!({"all":true,"wires":[]}), "cannot be combined"),
    ] {
        let error = session.error("set_view", json!({"tab":0,"select":select}));
        assert!(error.contains(message), "{error}");
        assert_eq!(session.editor.active_tab(), 1);
        assert_eq!(
            session.call("set_view", json!({}))["selection"],
            opened["selection"]
        );
    }
    let cleared = session.call("set_view", json!({"select":{}}));
    assert_eq!(cleared["selection"], json!({"components":[],"wires":[]}));
    assert_eq!(
        session.call("set_view", json!({"tab":0}))["selection"],
        root_selection["selection"]
    );
    assert!(!session.editor.dirty());
    assert_eq!(session.editor.session.document().undo_len(), 0);
}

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

    let history = agent.editor.session.document().undo_len();
    person.editor.center_node(4);
    agent.editor.open_finder();
    let focused = agent.call("set_view", json!({"focus_component":4}));
    assert_eq!(focused["selection"]["components"], json!([4]));
    assert_eq!(agent.editor.zoom, 0.8);
    assert_eq!(agent.editor.pan, person.editor.pan);
    assert_eq!(agent.editor.fit, person.editor.fit);
    assert_eq!(agent.editor.signals_tab, person.editor.signals_tab);
    assert!(agent.editor.finder.is_none());
    assert_eq!(agent.editor.session.document().undo_len(), history);

    let before = agent.editor.pan;
    let error = agent.error("set_view", json!({"focus_component":80}));
    assert!(error.contains("no component"), "{error}");
    assert!(matches!(agent.editor.selected, Some(Selected::Node(4))));
    assert_eq!(agent.editor.pan, before);
}

fn nested_view_session() -> Session {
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
    session
}

#[test]
fn finder_uses_indices_from_the_nested_read_only_view() {
    let mut session = nested_view_session();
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
    let conflict = session.call("next_conflict", json!({}));
    assert!(conflict["at"].is_null());
    assert_eq!(conflict["subcircuit_path"], json!([0, 1]));
    assert_eq!(conflict["selection"]["components"], json!([1]));
    assert!(!session.editor.dirty());
}

#[rstest]
#[case::panel(json!({"analysis": "scope", "inspector": "signals", "tool": "wire", "panels": {"library": false, "status": "bad"}}), "panels.status")]
#[case::selection(json!({"analysis": "scope", "panels": {"library": false}, "select": {"wires": [99]}}), "no item")]
#[case::zoom(json!({"select": {"components": [0]}, "zoom": 0}), "zoom must be positive")]
#[case::center(json!({"zoom": 0.5, "center": [0]}), "expected a point")]
#[case::signed_minimum(json!({"zoom": 0.5, "center": [i32::MIN, 0]}), "coordinates must be within")]
fn invalid_view_changes_leave_the_window_state_intact(#[case] args: Value, #[case] error: &str) {
    let mut session = Session::new();
    session.half_adder();
    let before = session.call(
        "set_view",
        json!({"select": {"components": [4]}, "zoom": 1, "center": [120, 80], "tool": "pan", "inspector": "properties"}),
    );
    // Selection switches to Select, so set Pan after setting the selection.
    session.call("set_view", json!({"tool": "pan"}));
    let pan = session.editor.pan;
    let message = session.error("set_view", args);
    assert!(message.contains(error), "{message}");
    assert_eq!(session.call("set_view", json!({})), before);
    assert_eq!(session.editor.pan, pan);
    assert!(session.editor.tool == Tool::Pan);
    assert!(!session.editor.signals_tab);
}

#[test]
fn view_navigation_validates_the_destination_before_changing_tabs() {
    let mut session = nested_view_session();
    let original = session.call("set_view", json!({}));
    assert!(
        session
            .error(
                "set_view",
                json!({"open_subcircuit": 0, "focus_component": 2})
            )
            .contains("no component")
    );
    assert_eq!(session.call("set_view", json!({})), original);

    let outer = session.call(
        "set_view",
        json!({"open_subcircuit": 0, "focus_component": 1}),
    );
    assert_eq!(outer["active_tab"], 1);
    assert_eq!(outer["selection"]["components"], json!([1]));
    assert!(
        session
            .error("set_view", json!({"tab": 0, "close_tab": true}))
            .contains("main tab")
    );
    assert_eq!(session.call("set_view", json!({})), outer);

    let outer_again = session.call(
        "set_view",
        json!({"open_subcircuit": 1, "close_tab": true, "select": {"components": [0]}}),
    );
    assert_eq!(outer_again["tabs"], outer["tabs"]);
    assert_eq!(outer_again["active_tab"], 1);
    assert_eq!(outer_again["selection"]["components"], json!([0]));

    session.call("set_view", json!({"open_subcircuit": 1}));
    let root = session.call("set_view", json!({"tab": 0}));
    assert!(
        session
            .error(
                "set_view",
                json!({"open_subcircuit": 0, "close_tab": true, "focus_component": 1})
            )
            .contains("no component")
    );
    assert_eq!(session.call("set_view", json!({})), root);
    let closed = session.call(
        "set_view",
        json!({"open_subcircuit": 0, "close_tab": true, "focus_component": 0}),
    );
    assert_eq!(closed["active_tab"], 0);
    assert_eq!(closed["tabs"], json!(["Circuit", "Leaf"]));
    assert_eq!(closed["selection"]["components"], json!([0]));
}

#[test]
fn list_issues_reports_the_active_nested_instances_components_and_nets() {
    let mut low = Node::new(Kind::Constant, Point(0, 0), "Low");
    low.initial = 0;
    let high = Node::new(Kind::Constant, Point(0, 60), "High");
    let low_pin = low.positioned_pins().next().unwrap().1;
    let high_pin = high.positioned_pins().next().unwrap().1;
    let leaf = Circuit {
        nodes: vec![
            low,
            high,
            Node::new(Kind::Output, Point(200, 120), "Y"),
            Node::new(Kind::Other, Point(200, 200), "Leaf warning"),
        ],
        wires: vec![Wire(low_pin, high_pin)],
        ..Circuit::default()
    };
    let leaf = Arc::new(Module::from_circuit("Leaf".into(), leaf).unwrap());
    let outer = Circuit {
        nodes: vec![
            crate::subcircuit::component(leaf, Point(0, 0)),
            Node::new(Kind::Output, Point(200, 140), "Outer output"),
        ],
        ..Circuit::default()
    };
    let outer = Arc::new(Module::from_circuit("Outer".into(), outer).unwrap());
    let root = Circuit {
        nodes: vec![
            crate::subcircuit::component(outer, Point(0, 0)),
            Node::new(Kind::Other, Point(200, 140), "Parent warning"),
        ],
        ..Circuit::default()
    };
    let mut session = Session::new();
    session.editor.load(root, "Scoped diagnostics".into(), None);
    let before = session.editor.mcp_document();
    let parent = session.call("list_issues", json!({}));
    assert_eq!(parent["count"], 1);
    assert_eq!(parent["layout_metrics"]["wire_length"], 0);
    assert_eq!(parent["issues"][0]["label"], "Parent warning");
    assert!(parent.get("subcircuit_path").is_none());

    session.call("set_view", json!({"open_subcircuit": 0}));
    let outer = session.call("list_issues", json!({}));
    assert_eq!(outer["count"], 0);
    assert_eq!(outer["subcircuit_path"], json!([0]));

    session.call("set_view", json!({"open_subcircuit": 0}));
    let leaf = session.call("list_issues", json!({}));
    assert_eq!(leaf["subcircuit_path"], json!([0, 0]));
    assert_eq!(leaf["count"], 2);
    let wire_length = (low_pin.0 - high_pin.0).abs() + (low_pin.1 - high_pin.1).abs();
    assert_eq!(leaf["layout_metrics"]["wire_length"], wire_length);
    assert_eq!(leaf["issues"][0]["component"], 3);
    assert_eq!(leaf["issues"][0]["label"], "Leaf warning");
    assert_eq!(leaf["issues"][1]["at"], json!([low_pin.0, low_pin.1]));
    assert!(
        leaf["issues"][1]["issue"]
            .as_str()
            .unwrap()
            .contains("drive different values")
    );

    session.call("set_view", json!({"tab": 0}));
    assert_eq!(session.call("list_issues", json!({})), parent);
    assert_eq!(session.editor.mcp_document(), before);
    assert_eq!(session.editor.session.document().undo_len(), 0);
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
fn conflict_navigation_uses_the_active_nested_instance_in_sparse_frames() {
    let mut leaf = Circuit::default();
    let mut expected = Vec::new();
    for y in [0, 160] {
        let mut low = Node::new(Kind::Constant, Point(0, y), "Low");
        low.initial = 0;
        let high = Node::new(Kind::Constant, Point(0, y + 60), "High");
        let first = low.positioned_pins().next().unwrap().1;
        let second = high.positioned_pins().next().unwrap().1;
        leaf.nodes.extend([low, high]);
        leaf.wires.push(Wire(first, second));
        expected.push(first);
    }
    leaf.nodes.push(Node::new(Kind::Output, Point(200, 320), "Leaf out"));
    let leaf = Arc::new(Module::from_circuit("Leaf".into(), leaf).unwrap());
    let outer = Circuit {
        nodes: vec![
            crate::subcircuit::component(leaf, Point(0, 0)),
            Node::new(Kind::Output, Point(200, 300), "Outer out"),
        ],
        ..Circuit::default()
    };
    let outer = Arc::new(Module::from_circuit("Outer".into(), outer).unwrap());
    let root = Circuit {
        nodes: (0..8)
            .map(|index| crate::subcircuit::component(outer.clone(), Point(0, index * 80)))
            .collect(),
        ..Circuit::default()
    };
    assert!(crate::sim::Simulator::new(&root).observed_nets(&[0, 0]).is_some());
    let mut agent = Session::new();
    let mut person = Session::new();
    let open = |session: &mut Session, instance| {
        session.call("set_view", json!({"tab": 0, "open_subcircuit": instance}));
        session.call("set_view", json!({"open_subcircuit": 0}));
        session.call("get_status", json!({}));
    };
    for session in [&mut agent, &mut person] {
        session.editor.load(root.clone(), "Conflict views".into(), None);
        open(session, 0);
        let scope = session.editor.prepare_conflict_scope().unwrap();
        assert_eq!(session.editor.conflict_points(scope).count(), 2);
    }

    for wire in [0, 1, 0, 1] {
        let point = expected[wire];
        let reply = agent.call("next_conflict", json!({}));
        assert_eq!(person.editor.next_conflict(), Some(point));
        assert_eq!(reply["at"], json!([point.0, point.1]));
        assert_eq!(reply["subcircuit_path"], json!([0, 0]));
        assert_eq!(reply["selection"]["wires"], json!([wire]));
        assert_eq!(agent.editor.highlighted_point(), Some(point));
        assert_eq!(agent.editor.pan, person.editor.pan);
    }
    let first_instance_net = agent.editor.highlighted_net().unwrap();
    open(&mut agent, 1);
    let other = agent.call("next_conflict", json!({}));
    assert_eq!(other["subcircuit_path"], json!([1, 0]));
    assert_eq!(other["selection"]["wires"], json!([0]));
    assert_ne!(agent.editor.highlighted_net().unwrap(), first_instance_net);

    agent.call("set_view", json!({"tab": 0}));
    assert!(agent.call("next_conflict", json!({}))["at"].is_null());
    let scope = agent.editor.prepare_conflict_scope().unwrap();
    assert_eq!(agent.editor.conflict_points(scope).count(), 0);
    assert_eq!(agent.editor.highlighted_point(), None);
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
            .contains("digital circuit tabs")
    );
}

#[test]
fn tabs_can_duplicate_and_close_background_views_like_the_window() {
    let mut person = Session::new();
    let mut agent = Session::new();
    for session in [&mut person, &mut agent] {
        session.half_adder();
        session.call(
            "set_view",
            json!({"select": {"components": [4]}, "zoom": 0.8, "center": [120, 80]}),
        );
    }
    let circuit = agent.editor.circuit().clone();
    let history = agent.editor.session.document().undo_len();
    let source_pan = agent.editor.pan;
    let initial = agent.call("view_tabs", json!({}));
    assert_eq!(initial, json!({"active": 0, "titles": ["Circuit"]}));

    person.editor.duplicate_active_view();
    let first = agent.call("view_tabs", json!({"action": "duplicate"}));
    assert_eq!(first, json!({"active": 1, "titles": ["Circuit", "View 2"]}));
    for session in [&mut person, &mut agent] {
        session.call(
            "set_view",
            json!({"select": {"components": [5]}, "zoom": 1.5, "center": [300, 80]}),
        );
    }

    person.editor.duplicate_tab(0);
    let second = agent.call("view_tabs", json!({"action": "duplicate", "tab": 0}));
    assert_eq!(
        second,
        json!({"active": 2, "titles": ["Circuit", "View 2", "View 3"]})
    );
    let current = agent.call("set_view", json!({}));
    assert_eq!(current, person.call("set_view", json!({})));
    assert_eq!(current["selection"]["components"], json!([4]));
    assert!((agent.editor.zoom - 0.8).abs() < 1e-6);
    assert_eq!(agent.editor.pan, source_pan);

    let titled = agent.call(
        "view_tabs",
        json!({"action": "rename", "tab": 1, "title": "Output detail β"}),
    );
    assert_eq!(
        titled["titles"],
        json!(["Circuit", "Output detail β", "View 3"])
    );
    assert_eq!(titled["active"], 2);
    let active_id = agent.editor.active_view_id();
    assert!(person.editor.close_tab(1));
    let remaining = agent.call("view_tabs", json!({"action": "close", "tab": 1}));
    assert_eq!(
        remaining,
        json!({"active": 1, "titles": ["Circuit", "View 3"]})
    );
    assert_eq!(agent.editor.active_view_id(), active_id);
    assert_eq!(agent.editor.pan, source_pan);
    assert!(matches!(agent.editor.selected, Some(Selected::Node(4))));
    assert_eq!(
        agent.call("set_view", json!({})),
        person.call("set_view", json!({}))
    );

    assert!(person.editor.close_active_view());
    assert_eq!(agent.call("view_tabs", json!({"action": "close"})), initial);
    assert_eq!(
        agent.call("set_view", json!({})),
        person.call("set_view", json!({}))
    );
    assert_eq!(*agent.editor.circuit(), circuit);
    assert_eq!(agent.editor.session.document().undo_len(), history);
}

#[test]
fn view_tabs_preserve_the_subcircuit_and_reject_invalid_changes() {
    let mut session = Session::new();
    let added = session.call(
        "add_components",
        json!({"components": [
            {"kind": "subcircuit", "at": [800, 0], "builtin": "7400"},
        ]}),
    );
    let index = added["added"][0]["index"].as_u64().unwrap();
    session.call(
        "set_view",
        json!({"open_subcircuit": index, "focus_component": 0}),
    );
    let subcircuit = session.editor.module_view().unwrap().path.clone();
    let duplicated = session.call("view_tabs", json!({"action": "duplicate"}));
    assert_eq!(duplicated["active"], 2);
    assert_eq!(session.editor.module_view().unwrap().path, subcircuit);
    assert!(matches!(session.editor.selected, Some(Selected::Node(0))));
    let renamed = session.call("view_tabs", json!({"action": "rename", "title": "   "}));
    assert_eq!(renamed["titles"][2], "Untitled view");
    assert_eq!(
        session.call("get_status", json!({}))["view"]["tab"],
        renamed
    );
    for (arguments, expected) in [
        (json!({"action": "close", "tab": 0}), "main tab"),
        (json!({"action": "duplicate", "tab": 37}), "No view tab"),
        (
            json!({"action": "rename", "tab": -1, "title": "Bad"}),
            "No view tab",
        ),
        (json!({"action": "rename"}), "requires `title`"),
        (
            json!({"action": "rename", "title": "two\nlines"}),
            "single line",
        ),
        (
            json!({"action": "duplicate", "title": "Wrong option"}),
            "only when renaming",
        ),
        (json!({"tab": 0}), "only when changing"),
    ] {
        let error = session.error("view_tabs", arguments);
        assert!(error.contains(expected), "{error}");
        assert_eq!(session.call("view_tabs", json!({})), renamed);
        assert_eq!(session.editor.module_view().unwrap().path, subcircuit);
    }
}
