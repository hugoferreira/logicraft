//! A tool leaves the circuit and its history as the matching window action does.
use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Signal};
use crate::render::paint::View;
use crate::subcircuit::{Module, component};
use crate::workbench::canvas::region::Region;
use crate::workbench::{Selected, Tool};
use eframe::egui::{self, PointerButton, Pos2, Rect, pos2, vec2};
use rstest::rstest;
use serde_json::json;
use std::sync::Arc;

const VIEW: View = View {
    origin: pos2(140.0, 60.0),
    zoom: 1.0,
};

/// A session driven as a person would and one driven through the tools,
/// both holding the half adder.
pub(super) fn pair() -> (Session, Session) {
    (Session::new(), Session::new())
}

pub(super) fn assert_same(person: &Session, agent: &Session) {
    assert_eq!(person.editor.circuit(), agent.editor.circuit());
    assert_eq!(
        person.editor.session.document().undo_len(),
        agent.editor.session.document().undo_len()
    );
    assert_eq!(person.editor.dirty(), agent.editor.dirty());
}

#[test]
fn removing_an_unused_definition_matches_the_library_action() {
    let (mut person, mut agent) = pair();
    let leaf = embedded_definition("Leaf", Vec::new());
    let holder = embedded_definition("Holder", vec![component(leaf.clone(), Point(0, 100))]);
    let placed = embedded_definition("Placed", Vec::new());
    let document = Circuit {
        nodes: vec![component(placed.clone(), Point(0, 0))],
        subcircuits: vec![leaf, holder.clone()],
        ..Default::default()
    };
    for session in [&mut person, &mut agent] {
        session.editor.load(document.clone(), "Top".into(), None);
    }

    let remove = |name: &str| json!({"action":"remove_definition","definition":name});
    agent.call("set_view", json!({"open_subcircuit":0}));
    assert!(
        agent
            .error("subcircuit", remove("Holder"))
            .contains("read-only")
    );
    agent.call("set_view", json!({"tab":0}));
    assert_same(&person, &agent);

    for (name, error) in [
        ("Placed", "still in use"),
        ("Leaf", "Another definition"),
        ("Missing", "No embedded subcircuit"),
    ] {
        assert!(agent.error("subcircuit", remove(name)).contains(error));
        assert_same(&person, &agent);
    }

    let definitions = agent.call("subcircuit", json!({}));
    for (name, instances, removable) in [
        ("Placed", 1, false),
        ("Leaf", 0, false),
        ("Holder", 0, true),
    ] {
        let definition = definitions["definitions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|definition| definition["definition"] == name)
            .unwrap();
        assert_eq!(definition["instances"], instances);
        assert_eq!(definition["removable"], removable);
    }

    for session in [&mut person, &mut agent] {
        session.editor.change_tool(Tool::Place(Kind::Subcircuit));
        session.editor.placing_module = Some(holder.clone());
    }
    person.editor.remove_unused_definition(&holder).unwrap();
    assert_eq!(
        agent.call("subcircuit", remove("Holder")),
        json!({"removed":"Holder"})
    );
    assert_same(&person, &agent);
    assert_eq!(agent.editor.session.document().undo_len(), 1);
    assert!(matches!(agent.editor.tool, Tool::Select));
    assert!(agent.editor.placing_module.is_none());
    assert!(agent.editor.dirty());
    agent.call("undo", json!({}));
    assert_eq!(*agent.editor.circuit(), document);
    agent.call("redo", json!({}));
    assert_same(&person, &agent);

    let folder = tempfile::tempdir().unwrap();
    let saved = agent.call(
        "save_circuit",
        json!({"path":folder.path().join("test.logicraft")}),
    );
    let mut reopened = Session::new();
    reopened.call("open_circuit", json!({"path":saved["saved"]}));
    let definitions = reopened.call("subcircuit", json!({}));
    let names: Vec<_> = definitions["definitions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|definition| definition["definition"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Leaf", "Placed"]);
    assert_eq!(definitions["definitions"][0]["removable"], true);
}

fn embedded_definition(name: &str, mut nodes: Vec<Node>) -> Arc<Module> {
    nodes.push(Node::new(Kind::Output, Point(80, 0), "Q"));
    let mut module = Module::from_circuit(
        name.into(),
        Circuit {
            nodes,
            ..Default::default()
        },
    )
    .unwrap();
    module.embedded = true;
    Arc::new(module)
}

#[rstest]
#[case::input(Kind::Input)]
#[case::output(Kind::Output)]
#[case::clock(Kind::Clock)]
#[case::gate(Kind::And)]
#[case::dip_switch(Kind::DipSwitch)]
#[case::led_array(Kind::LedArray)]
#[case::note(Kind::Note)]
#[case::flip_flop(Kind::JkFlipFlop)]
fn placing_a_library_part_matches_a_canvas_click(#[case] kind: Kind) {
    let (mut person, mut agent) = pair();
    let at = Point(120, 320);
    person.editor.change_tool(Tool::Place(kind));
    person.editor.canvas_click(&VIEW, VIEW.at(at), false);

    let added = agent.call(
        "add_components",
        json!({"components": [{"kind": crate::format::kind_id(kind), "at": [at.0, at.1]}]}),
    );
    assert_same(&person, &agent);
    assert_eq!(
        added["added"][0]["label"],
        person.editor.circuit().nodes[6].label
    );
    assert!(matches!(agent.editor.selected, Some(Selected::Node(6))));
}

#[test]
fn rejected_simulation_settings_leave_the_digital_kernel_unchanged() {
    let mut session = Session::new();
    let original = session.call(
        "set_simulation",
        json!({"kernel": "changedSignals", "running": false}),
    );
    let message = session.error(
        "set_simulation",
        json!({"kernel": "fullScan", "step_ns": 250, "running": true, "restart": true}),
    );
    assert!(message.contains("apply to analog circuits"), "{message}");
    assert_eq!(session.call("set_simulation", json!({})), original);
}

#[rstest]
#[case::digital("digital")]
#[case::analog("analog")]
fn display_refresh_uses_the_window_rates_without_editing_the_circuit(#[case] domain: &str) {
    let (mut person, mut agent) = pair();
    person.call("new_circuit", json!({"domain": domain}));
    agent.call("new_circuit", json!({"domain": domain}));
    for hz in crate::runtime::SAMPLE_RATES_HZ {
        person.editor.set_display_refresh_rate(hz);
        let reply = agent.call("set_simulation", json!({"display_refresh_hz": hz}));
        assert_eq!(reply["display_refresh_hz"], person.editor.sample_rate);
        assert_eq!(agent.editor.sample_rate, hz);
        assert_same(&person, &agent);
    }
}

#[test]
fn invalid_display_refresh_leaves_analog_settings_and_run_state_unchanged() {
    let mut session = Session::new();
    session.call("new_circuit", json!({"domain": "analog"}));
    let original = session.call(
        "set_simulation",
        json!({"running": false, "display_refresh_hz": 30}),
    );
    let circuit = session.editor.circuit().clone();
    for hz in [-1, 0, 59, 121] {
        let message = session.error(
            "set_simulation",
            json!({"integration": "backwardEuler", "step_ns": 250, "display_refresh_hz": hz, "running": true, "restart": true}),
        );
        assert!(message.contains("display_refresh_hz"), "{message}");
        let current = session.call("set_simulation", json!({}));
        assert_eq!(current, original);
        assert_eq!(*session.editor.circuit(), circuit);
        assert_eq!(session.editor.session.document().undo_len(), 0);
    }

    let updated = session.call(
        "set_simulation",
        json!({"integration": "backwardEuler", "step_ns": 250, "display_refresh_hz": 60}),
    );
    assert_eq!(updated["integration"], "backwardEuler");
    assert_eq!(updated["step_ns"], 250);
    assert_eq!(updated["display_refresh_hz"], 60);
    assert_eq!(session.editor.session.document().undo_len(), 1);
    session.call("undo", json!({}));
    assert_eq!(*session.editor.circuit(), circuit);
    assert_eq!(session.editor.sample_rate, 60);
}

#[rstest]
#[case::between_pins(Point(260, 20), Point(380, 140))]
#[case::onto_a_wire(Point(0, 240), Point(60, 60))]
#[case::free_points(Point(-40, 300), Point(100, 380))]
fn connecting_two_points_matches_the_wire_tool(#[case] from: Point, #[case] to: Point) {
    let (mut person, mut agent) = pair();
    person.editor.change_tool(Tool::Wire);
    person.editor.canvas_click(&VIEW, VIEW.at(from), false);
    person.editor.canvas_click(&VIEW, VIEW.at(to), false);

    agent.call(
        "connect",
        json!({"links": [{"from": [from.0, from.1], "to": [to.0, to.1]}]}),
    );
    assert_same(&person, &agent);
}

#[test]
fn the_vertical_first_bend_matches_a_flipped_wire() {
    let (mut person, mut agent) = pair();
    let (from, to) = (Point(-40, 300), Point(100, 380));
    person.editor.change_tool(Tool::Wire);
    person.editor.wire_flip = true;
    person.editor.canvas_click(&VIEW, VIEW.at(from), false);
    person.editor.canvas_click(&VIEW, VIEW.at(to), false);

    agent.call(
        "connect",
        json!({"links": [{"from": [-40, 300], "to": [100, 380], "bend": "verticalFirst"}]}),
    );
    assert_same(&person, &agent);
}

#[rstest]
#[case::a_component(vec![2], vec![])]
#[case::a_wire(vec![], vec![3])]
#[case::a_region(vec![2, 3], vec![0, 8])]
fn removing_items_matches_delete(#[case] nodes: Vec<usize>, #[case] wires: Vec<usize>) {
    let (mut person, mut agent) = pair();
    person.editor.select_region(Region {
        nodes: nodes.clone(),
        wires: wires.clone(),
    });
    person.editor.delete();

    agent.call("remove_items", json!({"components": nodes, "wires": wires}));
    assert_same(&person, &agent);
}

#[rstest]
#[case::one_part_clockwise(vec![2], false)]
#[case::one_part_counterclockwise(vec![3], true)]
#[case::a_group(vec![2, 3], false)]
#[case::a_group_counterclockwise(vec![0, 2, 4], true)]
fn rotating_matches_the_rotate_shortcut(#[case] nodes: Vec<usize>, #[case] reverse: bool) {
    let (mut person, mut agent) = pair();
    person.editor.select_region(Region {
        nodes: nodes.clone(),
        wires: Vec::new(),
    });
    person.editor.rotate(reverse);

    agent.call(
        "move_items",
        json!({
            "components": nodes,
            "rotate": if reverse { "counterclockwise" } else { "clockwise" },
        }),
    );
    assert_same(&person, &agent);
}

#[rstest]
#[case::one_part(vec![2], vec![])]
#[case::parts_and_wires(vec![2, 3], vec![1, 3])]
fn duplicating_matches_the_duplicate_shortcut(
    #[case] nodes: Vec<usize>,
    #[case] wires: Vec<usize>,
) {
    let (mut person, mut agent) = pair();
    person.editor.select_region(Region {
        nodes: nodes.clone(),
        wires: wires.clone(),
    });
    person.editor.duplicate_selection();

    agent.call(
        "duplicate_items",
        json!({"components": nodes, "wires": wires}),
    );
    assert_same(&person, &agent);
}

#[test]
fn pressing_an_input_matches_clicking_it() {
    let (mut person, mut agent) = pair();
    // Input B sits at (0, 160); its body extends to the left of the pin.
    person
        .editor
        .canvas_click(&VIEW, VIEW.at(Point(-40, 160)), false);
    agent.call("press", json!({"component": 1}));

    assert_eq!(person.editor.signal(1), Signal::Bits(1, 1));
    for index in [1, 4, 5] {
        assert_eq!(person.editor.signal(index), agent.editor.signal(index));
    }
    assert_same(&person, &agent);
}

fn telephone_keypad() -> Session {
    let mut session = Session::new();
    session.call(
        "open_example",
        json!({"id": "digital:Telephone keypad tones"}),
    );
    session
}

fn keypad_source(session: &Session) -> Signal {
    session.editor.sample.signals.source_value(0)
}

fn speaker_input(session: &Session) -> Signal {
    session.editor.sample.signals.at(Point(240, 0))
}

#[test]
fn holding_and_releasing_a_tone_key_matches_the_canvas() {
    let mut person = telephone_keypad();
    let mut agent = telephone_keypad();
    let frame = |session: &mut Session, time, events| {
        let mut output = session.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(960.0, 700.0))),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| session.editor.canvas(ui),
        );
        output.textures_delta.clear();
        output
    };
    let layout = frame(&mut person, 0.0, vec![]);
    let pos = layout
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == "*" => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("visible * key");
    let pointer = |pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut person, 0.001, vec![egui::Event::PointerMoved(pos)]);
    person.editor.session.runtime_mut().set_time(0.002);
    agent.editor.session.runtime_mut().set_time(0.002);
    frame(&mut person, 0.002, vec![pointer(true)]);
    agent.call(
        "press",
        json!({"component": 0, "bit": 10, "action": "press"}),
    );
    for session in [&mut person, &mut agent] {
        assert_eq!(keypad_source(session), Signal::Bits(1 << 10, 12));
        session.editor.advance_clocks(0.002);
        assert_eq!(speaker_input(session), Signal::Bits(1, 1));
        session.editor.advance_clocks(0.00203);
        assert_eq!(speaker_input(session), Signal::Bits(0, 1));
    }
    assert!(
        agent
            .error(
                "press",
                json!({"component": 0, "bit": 12, "action": "press"})
            )
            .contains("below 12")
    );
    assert_eq!(keypad_source(&agent), Signal::Bits(1 << 10, 12));
    for millisecond in 3..=62 {
        let now = f64::from(millisecond) / 1000.0;
        assert!(person.editor.advance_clocks(now).is_some());
        assert!(agent.editor.advance_clocks(now).is_some());
        assert_eq!(speaker_input(&person), speaker_input(&agent));
    }
    frame(&mut person, 0.062, vec![pointer(false)]);
    agent.call("press", json!({"component": 0, "action": "release"}));
    for session in [&mut person, &mut agent] {
        assert_eq!(keypad_source(session), Signal::Bits(0, 12));
        assert_eq!(session.editor.advance_clocks(0.063), None);
        assert_eq!(speaker_input(session), Signal::Bits(0, 1));
        assert!(!session.editor.dirty());
    }
    assert_same(&person, &agent);
}

#[test]
fn tapping_a_tone_key_keeps_the_short_tone_without_holding_the_key() {
    let mut session = telephone_keypad();
    let initial = session.editor.circuit().clone();
    assert!(
        session
            .error("press", json!({"component": 0}))
            .contains("name the key")
    );
    session.call("press", json!({"component": 0, "bit": 11}));
    assert_eq!(keypad_source(&session), Signal::Bits(0, 12));
    session.editor.advance_clocks(0.0);
    assert_eq!(speaker_input(&session), Signal::Bits(1, 1));
    for millisecond in 1..50 {
        assert!(
            session
                .editor
                .advance_clocks(f64::from(millisecond) / 1000.0)
                .is_some()
        );
    }
    assert_eq!(session.editor.advance_clocks(0.051), None);
    assert_eq!(speaker_input(&session), Signal::Bits(0, 1));
    session.call("set_simulation", json!({"running": false}));
    session.call("press", json!({"component": 0, "bit": 0}));
    session.call("set_simulation", json!({"running": true}));
    assert_eq!(keypad_source(&session), Signal::Bits(0, 12));
    assert_eq!(session.editor.advance_clocks(0.052), None);
    assert_eq!(*session.editor.circuit(), initial);
    assert_eq!(session.editor.session.document().undo_len(), 0);
}

#[test]
fn the_bus_keypad_keeps_its_two_symbol_toggles_and_rejects_missing_keys() {
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call(
        "add_components",
        json!({"components": [{"kind": "digitKeypad", "at": [0, 0]}]}),
    );
    for (bit, expected) in [(10, 0x400), (11, 0xc00), (10, 0x800)] {
        session.call("press", json!({"component": 0, "bit": bit}));
        assert_eq!(keypad_source(&session), Signal::Bits(expected, 12));
    }
    assert!(
        session
            .error("press", json!({"component": 0, "bit": 12}))
            .contains("below 12")
    );
    assert_eq!(keypad_source(&session), Signal::Bits(0x800, 12));
    assert_eq!(session.editor.session.document().undo_len(), 1);
}
