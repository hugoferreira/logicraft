use super::Session;
use crate::analog::{
    Part,
    wiring::{CABLES, Conductor, awg_resistance},
};
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use crate::workbench::Selected;
use logicraft_test_support::TestFiles;
use serde_json::json;

#[test]
fn converts_an_ideal_segment_like_the_inspector_and_saves_the_model() {
    let mut window = Session::new();
    let mut agent = Session::new();
    for session in [&mut window, &mut agent] {
        session.call("open_example", json!({"id": "analog:rc"}));
    }
    let original = agent.editor.circuit.clone();
    let original_wire = original.wires[0];
    let index = window.editor.convert_physical_wire(0).unwrap();
    let converted = agent.call("wiring", json!({"action": "convert", "wire": 0}));
    assert_eq!(converted["index"], index);
    assert_eq!(
        converted["kind"],
        crate::format::kind_id(Kind::Analog(Part::PhysicalWire))
    );
    assert_eq!(agent.editor.circuit, window.editor.circuit);
    assert!(matches!(agent.editor.selected, Some(Selected::Node(selected)) if selected == index));
    assert_eq!(agent.editor.history.undo_len(), 1);

    let pins = &converted["pins"];
    for (pin, point) in [(0, original_wire.0), (1, original_wire.1)] {
        assert_eq!(pins[pin]["at"], json!([point.0, point.1]));
    }
    let before_preset = agent.editor.circuit.clone();
    let preset =
        json!({"action": "wire_preset", "component": index, "material": "aluminium", "awg": 20});
    let changed = agent.call("wiring", preset.clone());
    let model = &agent.editor.circuit.nodes[index].analog;
    assert_eq!(model.extra(0), awg_resistance(20, Conductor::Aluminium));
    assert_eq!(model.value(), before_preset.nodes[index].analog.value());
    assert_eq!(changed["pins"], *pins);
    agent.call("wiring", preset);
    assert_eq!(agent.editor.history.undo_len(), 2);
    let edited = agent.editor.circuit.clone();

    agent.call("undo", json!({}));
    assert_eq!(agent.editor.circuit, before_preset);
    agent.call("undo", json!({}));
    assert_eq!(agent.editor.circuit, original);
    agent.call("redo", json!({"steps": 2}));
    assert_eq!(agent.editor.circuit, edited);

    let files = TestFiles::default();
    let path = files.write("wiring.logicraft", "");
    agent.call("save_circuit", json!({"path": path}));
    let mut reopened = Session::new();
    reopened.call("open_circuit", json!({"path": path}));
    assert_eq!(reopened.editor.circuit, edited);
}

#[test]
fn cable_presets_reuse_inspector_settings_and_keep_custom_geometry_and_length() {
    let mut circuit = Circuit::analog_circuit();
    for (row, part) in [Part::Cable, Part::DistributedCable]
        .into_iter()
        .enumerate()
    {
        let mut node = Node::new(Kind::Analog(part), Point(0, row as i32 * 400), part.name());
        node.analog.set_value(part, 2.75);
        let pins = node
            .positioned_pins()
            .map(|(_, at)| at - node.pos + Point(20, 0))
            .collect::<Vec<_>>();
        node.analog.set_geometry(part, &pins);
        assert!(node.analog.geometry().is_some());
        circuit.nodes.push(node);
    }
    let mut session = Session::new();
    session.editor.load(circuit.clone(), "Cables".into(), None);
    for index in 0..circuit.nodes.len() {
        let mut expected = circuit.nodes[index].clone();
        let Kind::Analog(part) = expected.kind else {
            unreachable!()
        };
        for preset in &CABLES {
            preset.apply(part, &mut expected.analog);
            let reply = session.call(
                "wiring",
                json!({
                    "action": "cable_preset", "component": index, "cable": preset.number,
                }),
            );
            assert_eq!(reply["index"], index);
            assert_eq!(session.editor.circuit.nodes[index], expected);
            assert_eq!(
                expected.analog.geometry(),
                circuit.nodes[index].analog.geometry()
            );
            assert_eq!(expected.analog.value(), 2.75);
        }
    }
}

#[test]
fn rejects_invalid_wiring_requests_without_editing_or_changing_selection() {
    let mut session = Session::new();
    session.half_adder();
    let digital = session.editor.circuit.clone();
    assert!(
        session
            .error("wiring", json!({"action": "convert", "wire": 0}))
            .contains("only in analog")
    );
    assert_eq!(session.editor.circuit, digital);

    let mut circuit = Circuit::analog_circuit();
    circuit
        .wires
        .push(Wire(Point(-12_000, 0), Point(12_000, 0)));
    circuit.nodes.push(Node::new(
        Kind::Analog(Part::PhysicalWire),
        Point(0, 400),
        "Wire",
    ));
    session
        .editor
        .load(circuit.clone(), "Long wire".into(), None);
    session.editor.select(Some(Selected::Wire(0)));
    for (arguments, message) in [
        (
            json!({"action": "convert", "wire": 0}),
            "Split this segment",
        ),
        (json!({"action": "convert", "wire": 99}), "No wire"),
        (
            json!({"action": "convert", "wire": 0, "component": 0}),
            "does not apply",
        ),
        (
            json!({"action": "wire_preset", "component": 0, "material": "copper", "awg": 11}),
            "even gauge",
        ),
        (
            json!({"action": "cable_preset", "component": 0, "cable": "9201"}),
            "not a cable",
        ),
    ] {
        let error = session.error("wiring", arguments);
        assert!(error.contains(message), "{error}");
        assert!(matches!(session.editor.selected, Some(Selected::Wire(0))));
        assert_eq!(session.editor.history.undo_len(), 0);
        assert_eq!(session.editor.circuit, circuit);
    }
}
