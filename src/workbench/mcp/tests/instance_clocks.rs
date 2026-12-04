use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Wire};
use crate::render::paint::{self, View};
use crate::subcircuit::{self, Module, ModuleSetting};
use eframe::egui;
use serde_json::json;
use std::sync::Arc;

fn nested_clocks() -> Session {
    let mut local = Node::new(Kind::Clock, Point(0, 0), "Local");
    local.realtime = false;
    let mut external = Node::new(Kind::Clock, Point(0, 120), "External");
    external.realtime = false;
    external.module_setting = Some(Arc::new(ModuleSetting::Port(1)));
    let mut output = Node::new(Kind::Output, Point(200, 0), "Q");
    output.module_setting = Some(Arc::new(ModuleSetting::Port(2)));
    let mut leaf = Circuit {
        wires: vec![Wire(local.pos, output.pos)],
        nodes: vec![local, external, output],
        ..Circuit::default()
    };
    leaf.symbol.explicit_ports = true;
    let leaf = Arc::new(Module::from_circuit("Clocks".into(), leaf).unwrap());

    let first = subcircuit::component(leaf.clone(), Point(0, 0));
    let second = subcircuit::component(leaf, Point(0, 140));
    let high = Node::new(Kind::Constant, Point(-160, 0), "External drive");
    let first_input = first
        .positioned_pins()
        .find(|(pin, _)| !pin.output)
        .unwrap()
        .1;
    let outer = Arc::new(
        Module::from_circuit(
            "Outer".into(),
            Circuit {
                wires: vec![Wire(high.pos, first_input)],
                nodes: vec![
                    first,
                    second,
                    high,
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
            nodes: vec![subcircuit::component(outer, Point(0, 0))],
            ..Circuit::default()
        },
        "Scoped clocks".into(),
        None,
    );
    session.call("set_simulation", json!({"running": false}));
    session
}

fn open_clocks(session: &mut Session, instance: usize) {
    session.call("set_view", json!({"tab": 0, "open_subcircuit": 0}));
    session.call("set_view", json!({"open_subcircuit": instance}));
}

fn assert_level(session: &mut Session, component: usize, value: u8) {
    let sample = session.call(
        "read_signals",
        json!({"points": [{"component": component}]}),
    );
    assert_eq!(sample["points"][0]["value"]["value"], value, "{sample}");
}

#[test]
fn mcp_pulses_internal_clocks_without_taking_over_public_inputs() {
    let mut session = nested_clocks();
    let document = session.editor.mcp_document();
    open_clocks(&mut session, 0);
    assert_level(&mut session, 0, 0);
    assert_level(&mut session, 1, 1);
    let stepped = session.call("press", json!({"component": 0}));
    assert_eq!(stepped["value"]["value"], 1);
    assert_level(&mut session, 2, 1);
    assert!(
        session
            .error("press", json!({"component": 1}))
            .contains("parent")
    );
    assert!(
        session
            .error("press", json!({"component": 0, "action": "release"}))
            .contains("click")
    );
    assert_level(&mut session, 0, 1);
    assert_level(&mut session, 1, 1);

    open_clocks(&mut session, 1);
    assert_level(&mut session, 0, 0);
    assert_level(&mut session, 2, 0);
    open_clocks(&mut session, 0);
    let stepped_back = session.call("press", json!({"component": 0}));
    assert_eq!(stepped_back["value"]["value"], 0);
    assert_eq!(session.editor.mcp_document(), document);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.dirty());
}

#[test]
fn canvas_shortcut_and_inspector_step_the_visible_clock() {
    let mut session = nested_clocks();
    open_clocks(&mut session, 0);
    assert_level(&mut session, 0, 0);
    let clock = &session.editor.visible_circuit().nodes[0];
    let at = paint::node_rect(&View::WORLD, clock).center();
    session.editor.canvas_click(&View::WORLD, at, false);
    assert_level(&mut session, 0, 1);

    let key = egui::Event::Key {
        key: egui::Key::C,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let ctx = session.ctx.clone();
    ctx.run_ui(
        egui::RawInput {
            events: vec![key],
            ..Default::default()
        },
        |_| session.editor.shortcuts(&ctx),
    )
    .textures_delta
    .clear();
    assert_level(&mut session, 0, 0);

    let draw_inspector = |session: &mut Session, events| {
        let mut frame = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| session.editor.module_inspector(ui),
        );
        frame.textures_delta.clear();
        frame.shapes.into_iter().find_map(|item| match item.shape {
            egui::Shape::Text(text) if text.galley.text() == "Step edge" => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
    };
    draw_inspector(&mut session, vec![]);
    let step = draw_inspector(&mut session, vec![]).expect("internal clock has a Step edge button");
    let click = |pressed| egui::Event::PointerButton {
        pos: step,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    draw_inspector(
        &mut session,
        vec![egui::Event::PointerMoved(step), click(true)],
    );
    draw_inspector(&mut session, vec![click(false)]);
    assert_level(&mut session, 0, 1);

    session.call("set_view", json!({"select": {"components": [1]}}));
    assert!(draw_inspector(&mut session, vec![]).is_none());
    assert_level(&mut session, 1, 1);
    assert!(!session.editor.dirty());
}

#[test]
fn selected_step_observes_the_matching_edge_in_its_instance() {
    let mut session = nested_clocks();
    open_clocks(&mut session, 0);
    let selectors = json!({"points": [{"component": 0}, {"component": 2}]});
    session.error("step", json!({"clock": 0, "observe": {"points": 0}}));
    assert_level(&mut session, 0, 0);
    session.error("step", json!({"clock": 1, "edge": "rising"}));
    let rose = session.call("step", json!({
        "clock": 0, "edge": "rising", "count": 2, "observe": selectors,
    }));
    assert_eq!(rose["steps"], 2);
    assert_eq!(rose["observation"]["updates"], rose["updates"]);
    assert_eq!(rose["observation"], session.call("read_signals", selectors.clone()));
    assert_eq!(rose["observation"]["points"][1]["value"]["value"], 1);

    let fell = session.call("step", json!({
        "clock": 0, "edge": "falling", "observe": selectors,
    }));
    assert_eq!(fell["observation"]["points"][1]["value"]["value"], 0);
    assert_level(&mut session, 1, 1);

    open_clocks(&mut session, 1);
    assert_level(&mut session, 0, 0);
}

#[test]
fn root_clock_selection_advances_only_that_clock() {
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call("add_components", json!({"components": [
        {"kind": "clock", "at": [0, 0], "realtime": false},
        {"kind": "clock", "at": [120, 0], "realtime": false},
    ]}));
    let stepped = session.call("step", json!({
        "clock": 1, "edge": "rising", "observe": {"components": [0, 1]},
    }));
    let values = stepped["observation"]["components"].as_array().unwrap();
    assert_eq!(values[0]["value"]["value"], 0);
    assert_eq!(values[1]["value"]["value"], 1);
}

#[test]
fn selected_clock_edges_get_separate_scope_timestamps() {
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call("add_components", json!({"components": [
        {"kind": "clock", "at": [0, 0], "realtime": false},
    ]}));
    *session.editor.session.runtime_mut() = crate::runtime::Runtime::spawn(
        session.editor.circuit().clone(), false, || {},
    );
    session.call("scope_configure", json!({"open": true}));
    session.call("step", json!({"clock": 0, "edge": "rising", "count": 2}));
    let capture = session.call("scope_read", json!({"last": 3}));
    let rows = capture["rows"].as_array().unwrap();
    let levels: Vec<_> = rows.iter().map(|row| row["values"][0].as_str().unwrap()).collect();
    assert_eq!(levels, ["1", "0", "1"]);
    assert!(rows.windows(2).all(|pair| {
        pair[0]["time_s"].as_f64().unwrap() < pair[1]["time_s"].as_f64().unwrap()
    }), "{rows:?}");
}
