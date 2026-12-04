use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use crate::render::paint::{self, View};
use crate::subcircuit::{self, Module, ModuleSetting};
use eframe::egui;
use serde_json::{Value, json};
use std::sync::Arc;

fn two_instances() -> Session {
    let mut bus = Node::new(Kind::Input, Point(0, 0), "Local bus");
    bus.bits = 4;
    bus.three_state = true;
    let mut public = Node::new(Kind::Input, Point(0, 160), "Public");
    public.bits = 4;
    public.module_setting = Some(Arc::new(ModuleSetting::Port(1)));
    let mut output = Node::new(Kind::Output, Point(320, 0), "Q");
    output.bits = 4;
    output.module_setting = Some(Arc::new(ModuleSetting::Port(2)));
    let bit = Node::new(Kind::Input, Point(0, 300), "Local bit");
    let mut dip = Node::new(Kind::DipSwitch, Point(0, 440), "Local switches");
    dip.bits = 4;
    dip.remember_dip = true;
    dip.initial = 1;
    let mut leaf = Circuit {
        wires: vec![Wire(bus.pos, output.pos)],
        nodes: vec![bus, public, output, bit, dip],
        ..Circuit::default()
    };
    leaf.symbol.explicit_ports = true;
    let leaf = Arc::new(Module::from_circuit("Inputs".into(), leaf).unwrap());
    let first = subcircuit::component(leaf.clone(), Point(0, 0));
    let second = subcircuit::component(leaf, Point(0, 160));
    let mut driver = Node::new(Kind::Constant, Point(-220, 0), "Public drive");
    driver.bits = 4;
    driver.initial = 5;
    let at = first
        .positioned_pins()
        .find(|(pin, _)| !pin.output)
        .unwrap()
        .1;
    let parent = Arc::new(
        Module::from_circuit(
            "Parent".into(),
            Circuit {
                wires: vec![Wire(driver.pos, at)],
                nodes: vec![
                    first,
                    second,
                    driver,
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
        "Nested inputs".into(),
        None,
    );
    session.call("set_simulation", json!({"running": false}));
    session
}

fn open_inputs(session: &mut Session, instance: usize) {
    session.call("set_view", json!({"tab": 0, "open_subcircuit": 0}));
    session.call("set_view", json!({"open_subcircuit": instance}));
}

fn readings(session: &mut Session) -> Vec<Value> {
    let result = session.call(
        "read_signals",
        json!({"points": (0..5).map(|index| json!({"component": index})).collect::<Vec<_>>()}),
    );
    result["points"]
        .as_array()
        .unwrap()
        .iter()
        .map(|point| {
            let value = &point["value"];
            value.get("value").unwrap_or(&value["state"]).clone()
        })
        .collect()
}

#[test]
fn scoped_batch_validates_before_writing_and_can_disconnect_a_local_input() {
    let mut session = two_instances();
    let document = session.editor.mcp_document();
    open_inputs(&mut session, 0);
    assert_eq!(json!(readings(&mut session)), json!([0, 5, 0, 0, 1]));
    let batch = session.call(
        "set_inputs",
        json!({"values": [
            {"component": 0, "value": 6},
            {"component": 4, "value": "0x3"},
            {"component": 0, "value": 7},
        ]}),
    );
    assert_eq!(batch["set"][0]["value"]["value"], 7);
    assert_eq!(batch["set"][1]["value"]["value"], 3);
    assert_eq!(batch["set"][2]["value"]["value"], 7);
    assert_eq!(
        session.call("press", json!({"component": 3}))["value"]["value"],
        1
    );
    let before = readings(&mut session);
    assert_eq!(json!(before), json!([7, 5, 7, 1, 3]));

    assert!(
        session
            .error(
                "set_inputs",
                json!({"values": [
                    {"component": 0, "value": 1},
                    {"component": 1, "value": 6},
                ]})
            )
            .contains("parent")
    );
    assert!(
        session
            .error("press", json!({"component": 1}))
            .contains("parent")
    );
    assert!(
        session
            .error("press", json!({"component": 0}))
            .contains("set_inputs")
    );
    assert_eq!(readings(&mut session), before);

    open_inputs(&mut session, 1);
    assert_eq!(json!(readings(&mut session)), json!([0, "Z", 0, 0, 1]));
    open_inputs(&mut session, 0);
    let disconnected = session.call(
        "set_inputs",
        json!({"values": [{"component": 0, "value": "Z"}]}),
    );
    assert_eq!(disconnected["set"][0]["value"]["state"], "Z");
    assert_eq!(json!(readings(&mut session)), json!(["Z", 5, "Z", 1, 3]));
    assert_eq!(session.editor.visible_circuit().nodes[4].initial, 1);
    assert_eq!(session.editor.mcp_document(), document);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.dirty());
}

#[test]
fn canvas_drives_one_bit_and_the_live_editor_never_moves_to_a_sibling() {
    let mut session = two_instances();
    open_inputs(&mut session, 0);
    readings(&mut session);
    let click = |session: &mut Session, index| {
        let node = &session.editor.visible_circuit().nodes[index];
        let at = paint::node_rect(&View::WORLD, node).center();
        session.editor.canvas_click(&View::WORLD, at, false);
    };
    click(&mut session, 3);
    assert_eq!(readings(&mut session)[3], 1);
    click(&mut session, 1);
    assert!(session.editor.live_input.is_none());
    click(&mut session, 0);
    session.editor.live_input.as_mut().unwrap().value = "0x9".into();

    let ctx = session.ctx.clone();
    let enter = egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [vec![], vec![], vec![enter]] {
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(960.0, 700.0),
                )),
                events,
                ..Default::default()
            },
            |_| session.editor.live_input_dialog(&ctx),
        );
        frame.textures_delta.clear();
    }
    assert!(session.editor.live_input.is_none());
    assert_eq!(readings(&mut session)[2], 9);

    click(&mut session, 0);
    assert!(session.editor.live_input.is_some());
    open_inputs(&mut session, 1);
    assert!(session.editor.live_input.is_none());
    assert_eq!(json!(readings(&mut session)), json!([0, "Z", 0, 0, 1]));
    assert!(!session.editor.dirty());
}
