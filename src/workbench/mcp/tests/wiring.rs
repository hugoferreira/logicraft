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
    let original = agent.editor.circuit().clone();
    let original_wire = original.wires[0];
    let index = window.editor.convert_physical_wire(0).unwrap();
    let converted = agent.call("wiring", json!({"action": "convert", "wire": 0}));
    assert_eq!(converted["index"], index);
    assert_eq!(
        converted["kind"],
        crate::format::kind_id(Kind::Analog(Part::PhysicalWire))
    );
    assert_eq!(agent.editor.circuit(), window.editor.circuit());
    assert!(matches!(agent.editor.selected, Some(Selected::Node(selected)) if selected == index));
    assert_eq!(agent.editor.session.document().undo_len(), 1);

    let pins = &converted["pins"];
    for (pin, point) in [(0, original_wire.0), (1, original_wire.1)] {
        assert_eq!(pins[pin]["at"], json!([point.0, point.1]));
    }
    let before_preset = agent.editor.circuit().clone();
    let preset =
        json!({"action": "wire_preset", "component": index, "material": "aluminium", "awg": 20});
    let changed = agent.call("wiring", preset.clone());
    let model = &agent.editor.circuit().nodes[index].analog;
    assert_eq!(model.extra(0), awg_resistance(20, Conductor::Aluminium));
    assert_eq!(model.value(), before_preset.nodes[index].analog.value());
    assert_eq!(changed["pins"], *pins);
    agent.call("wiring", preset);
    assert_eq!(agent.editor.session.document().undo_len(), 2);
    let edited = agent.editor.circuit().clone();

    agent.call("undo", json!({}));
    assert_eq!(*agent.editor.circuit(), before_preset);
    agent.call("undo", json!({}));
    assert_eq!(*agent.editor.circuit(), original);
    agent.call("redo", json!({"steps": 2}));
    assert_eq!(*agent.editor.circuit(), edited);

    let files = TestFiles::default();
    let path = files.write("wiring.logicraft", "");
    agent.call("save_circuit", json!({"path": path}));
    let mut reopened = Session::new();
    reopened.call("open_circuit", json!({"path": path}));
    assert_eq!(*reopened.editor.circuit(), edited);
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
    for (index, node) in circuit.nodes.iter().enumerate() {
        let mut expected = node.clone();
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
            assert_eq!(session.editor.circuit().nodes[index], expected);
            assert_eq!(expected.analog.geometry(), node.analog.geometry());
            assert_eq!(expected.analog.value(), 2.75);
        }
    }
}

#[test]
fn rejects_invalid_wiring_requests_without_editing_or_changing_selection() {
    let mut session = Session::new();
    session.half_adder();
    let digital = session.editor.circuit().clone();
    assert!(
        session
            .error("wiring", json!({"action": "convert", "wire": 0}))
            .contains("only in analog")
    );
    assert_eq!(*session.editor.circuit(), digital);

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
        assert_eq!(session.editor.session.document().undo_len(), 0);
        assert_eq!(*session.editor.circuit(), circuit);
    }
}

#[test]
fn reroute_previews_preserves_branch_connectivity_and_applies_once() {
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call("add_components", json!({"components": [
        {"kind": "input", "at": [0, 0], "bits": 4},
        {"kind": "output", "at": [160, 0], "bits": 4},
        {"kind": "output", "at": [160, 80], "bits": 4},
        {"kind": "output", "at": [160, 160], "bits": 1},
    ]}));
    session.call("connect", json!({"links": [
        {"from": {"component": 0}, "to": {"component": 1}},
        {"from": {"component": 0}, "to": {"component": 2}, "bend": "verticalFirst"},
        {"from": {"component": 0}, "to": {"component": 3}, "via": [[0, 160]]},
    ]}));
    let before = session.editor.circuit().clone();
    let edits = session.editor.session.document().undo_len();
    let request = json!({
        "nets": [{"component": 0}],
        "links": [
            {"from": {"component": 0}, "to": {"component": 1}},
            {"from": {"component": 0}, "to": {"component": 2}, "via": [[80, 0], [80, 80]]},
            {"from": {"component": 0}, "to": {"component": 3}, "via": [[0, 160]]},
        ],
    });
    let preview = session.call("reroute", request.clone());
    assert_eq!(preview["safe_to_apply"], true, "{preview}");
    assert_eq!(preview["applied"], false);
    assert!(preview["diagnostics"].as_array().unwrap().iter().any(|diagnostic| {
        diagnostic["code"] == "widthMismatch"
            && diagnostic["pins"].as_array().unwrap().len() == 4
    }));
    assert_eq!(*session.editor.circuit(), before);
    assert_eq!(session.editor.session.document().undo_len(), edits);

    let mut guarded = request.clone();
    guarded["expected_revision"] = preview["revision"].clone();
    guarded["require_clean"] = json!(true);
    let blocked = session.call("reroute", guarded);
    assert_eq!(blocked["safe_to_apply"], false);
    assert_eq!(blocked["applied"], false);
    assert_eq!(*session.editor.circuit(), before);

    let mut omitted = request.clone();
    omitted["links"].as_array_mut().unwrap().remove(1);
    omitted["expected_revision"] = preview["revision"].clone();
    let unsafe_route = session.call("reroute", omitted);
    assert_eq!(unsafe_route["safe_to_apply"], false, "{unsafe_route}");
    assert_eq!(unsafe_route["applied"], false);
    assert_eq!(*session.editor.circuit(), before);

    let mut apply = request;
    apply["expected_revision"] = preview["revision"].clone();
    assert_eq!(session.call("reroute", apply.clone())["applied"], true);
    assert_eq!(session.editor.session.document().undo_len(), edits + 1);
    assert_ne!(session.editor.circuit(), &before);
    assert!(session.error("reroute", apply).contains("revision"));
    session.call("undo", json!({}));
    assert_eq!(*session.editor.circuit(), before);
}

#[test]
fn checked_connect_rejects_a_draft_and_applies_the_fixed_batch_once() {
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "input", "at": [0, 0], "bits": 4},
            {"kind": "output", "at": [160, 0], "bits": 3},
        ]}),
    );
    let request = json!({"require_clean": true, "links": [
        {"from": {"component": 0}, "to": {"component": 1}},
    ]});
    let before = session.editor.circuit().clone();
    let edits = session.editor.session.document().undo_len();
    let mut malformed = request.clone();
    malformed["links"][0]["via"] = json!(42);
    assert!(
        session
            .error("connect", malformed)
            .contains("must be an array")
    );
    let rejected = session.call("connect", request.clone());
    assert_eq!(rejected["applied"], false);
    assert_eq!(
        rejected["diagnostics"][0]["code"], "widthMismatch",
        "{rejected}"
    );
    assert_eq!(*session.editor.circuit(), before);
    assert_eq!(session.editor.session.document().undo_len(), edits);

    session.call(
        "update_component",
        json!({"component": 1, "set": {"bits": 4}}),
    );
    let fixed = session.editor.circuit().clone();
    let applied = session.call("connect", request);
    assert_eq!(applied["applied"], true, "{applied}");
    assert_eq!(applied["diagnostics"], json!([]));
    assert_eq!(session.editor.session.document().undo_len(), edits + 2);
    session.call("undo", json!({}));
    assert_eq!(*session.editor.circuit(), fixed);
}
