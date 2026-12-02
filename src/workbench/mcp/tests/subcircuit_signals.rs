use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use crate::subcircuit::{self, Module};
use serde_json::json;
use std::sync::Arc;

fn pin(node: &Node, output: bool) -> Point {
    node.positioned_pins()
        .find(|(pin, _)| pin.output == output)
        .unwrap()
        .1
}

fn wrap(path: &str, device: Node) -> Arc<Module> {
    let input = Node::new(Kind::Input, Point(0, 0), "A");
    let output = Node::new(Kind::Output, Point(600, 0), "Y");
    let circuit = Circuit {
        wires: vec![
            Wire(pin(&input, true), pin(&device, false)),
            Wire(pin(&device, true), pin(&output, false)),
        ],
        nodes: vec![input, device, output],
        ..Circuit::default()
    };
    Arc::new(Module::from_circuit(path.into(), circuit).unwrap())
}

fn nested_instances() -> Session {
    let leaf = wrap("Leaf", Node::new(Kind::Not, Point(200, 0), "Leaf inverter"));
    let outer = wrap("Outer", subcircuit::component(leaf, Point(200, 0)));
    let first = subcircuit::component(outer.clone(), Point(200, 0));
    let second = subcircuit::component(outer, Point(200, 400));
    let low = Node::new(Kind::Input, Point(0, 0), "Parent low");
    let mut high = Node::new(Kind::Input, Point(0, 400), "Parent high");
    high.initial = 1;
    let circuit = Circuit {
        wires: vec![
            Wire(pin(&low, true), pin(&first, false)),
            Wire(pin(&high, true), pin(&second, false)),
        ],
        nodes: vec![low, first, high, second],
        ..Circuit::default()
    };
    let mut session = Session::new();
    session
        .editor
        .load(circuit, "Two nested instances".into(), None);
    session
}

#[test]
fn component_and_pin_probes_share_the_active_nested_instance() {
    let mut session = nested_instances();
    for (instance, input, output) in [(1, 0, 1), (3, 1, 0)] {
        session.call("set_view", json!({"tab": 0, "open_subcircuit": instance}));
        session.call("set_view", json!({"open_subcircuit": 1}));
        let circuit = session.call("get_circuit", json!({"components": [1]}));
        let component = &circuit["components"][0];
        let reply = session.call(
            "read_signals",
            json!({
                "components": [1],
                "points": [{"component": 1, "pin": 0}, {"component": 1, "pin": 1}],
            }),
        );
        let reading = &reply["components"][0];
        assert_eq!(reading["label"], component["label"]);
        assert_eq!(reading["kind"], component["kind"]);
        assert_eq!(reply["subcircuit_path"], json!([instance, 1]));
        assert_eq!(reading["value"]["value"], output);
        assert_eq!(reading["shown"], output.to_string());
        for (slot, value) in [(0, input), (1, output)] {
            let pin = &reading["pins"][slot];
            let point = &reply["points"][slot];
            assert_eq!(pin["pin"], slot);
            assert_eq!(pin["name"], component["pins"][slot]["name"]);
            assert_eq!(pin["at"], point["at"]);
            assert_eq!(pin["value"], point["value"]);
            assert_eq!(pin["value"]["value"], value);
        }
    }
}

#[test]
fn defaults_and_component_validation_follow_the_active_tab() {
    let mut session = nested_instances();
    session.call("set_view", json!({"open_subcircuit": 1}));
    session.call("set_view", json!({"open_subcircuit": 1}));
    let live = session.call("read_signals", json!({}));
    let components = live["components"].as_array().unwrap();
    assert_eq!(components.len(), 2);
    for (reading, index, label, value) in [(&components[0], 0, "A", 0), (&components[1], 2, "Y", 1)]
    {
        assert_eq!(reading["component"], index);
        assert_eq!(reading["label"], label);
        assert_eq!(reading["value"]["value"], value);
    }
    assert!(
        session
            .error("read_signals", json!({"components": [3]}))
            .contains("no item 3; there are 3")
    );
    let points_only = session.call("read_signals", json!({"points": [{"component": 2}]}));
    assert_eq!(points_only["components"], json!([]));
    assert_eq!(points_only["points"][0]["value"]["value"], 1);

    session.call("set_view", json!({"tab": 0}));
    let root = session.call("read_signals", json!({}));
    assert!(root.get("subcircuit_path").is_none());
    assert_eq!(root["components"][0]["label"], "Parent low");
    assert_eq!(root["components"][1]["label"], "Parent high");
    assert_eq!(root["components"][1]["value"]["value"], 1);
    assert!(!session.editor.dirty());
}
