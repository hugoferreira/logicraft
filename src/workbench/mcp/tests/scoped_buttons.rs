use super::Session;
use crate::circuit::{ButtonMode, Circuit, Kind, Node, Point};
use crate::render::paint::{self, View};
use crate::subcircuit::{self, Module};
use eframe::egui;
use serde_json::json;
use std::sync::Arc;

fn nested_buttons() -> Session {
    let mut toggle = Node::new(Kind::ResetButton, Point(100, 160), "Latch");
    toggle.button.mode = ButtonMode::Toggle;
    let leaf = Arc::new(
        Module::from_circuit(
            "Buttons".into(),
            Circuit {
                nodes: vec![
                    Node::new(Kind::Button, Point(0, 0), "Hold"),
                    Node::new(Kind::Output, Point(280, 0), "Y"),
                    toggle,
                ],
                ..Circuit::default()
            },
        )
        .unwrap(),
    );
    let outer = Arc::new(
        Module::from_circuit(
            "Outer".into(),
            Circuit {
                nodes: vec![
                    subcircuit::component(leaf, Point(0, 0)),
                    Node::new(Kind::Output, Point(200, 200), "Z"),
                ],
                ..Circuit::default()
            },
        )
        .unwrap(),
    );
    let mut session = Session::new();
    session.editor.load(
        Circuit {
            nodes: vec![
                subcircuit::component(outer.clone(), Point(0, 0)),
                subcircuit::component(outer, Point(0, 160)),
            ],
            ..Circuit::default()
        },
        "Scoped buttons".into(),
        None,
    );
    session.call("set_simulation", json!({"running": false}));
    session
}

fn open_buttons(session: &mut Session, instance: usize) {
    session.call("set_view", json!({"tab": 0, "open_subcircuit": instance}));
    session.call("set_view", json!({"open_subcircuit": 0}));
}

fn assert_button(session: &mut Session, component: usize, value: u8) {
    let sample = session.call(
        "read_signals",
        json!({"points": [{"component": component}]}),
    );
    assert_eq!(sample["points"][0]["value"]["value"], value);
}

#[test]
fn mcp_press_preserves_live_button_state_per_instance() {
    let mut session = nested_buttons();
    let document = session.editor.mcp_document();
    open_buttons(&mut session, 0);
    assert_button(&mut session, 0, 0);
    let pressed = session.call("press", json!({"component": 0, "action": "press"}));
    assert_eq!(pressed["value"]["value"], 1);
    assert_button(&mut session, 0, 1);

    open_buttons(&mut session, 1);
    assert_button(&mut session, 0, 0);
    let clicked = session.call("press", json!({"component": 0}));
    assert_eq!(clicked["value"]["value"], 0);
    assert_button(&mut session, 2, 1);
    let toggled = session.call("press", json!({"component": 2}));
    assert_eq!(toggled["value"]["value"], 0);
    assert!(
        session
            .error("press", json!({"component": 1}))
            .contains("read-only")
    );

    open_buttons(&mut session, 0);
    assert_button(&mut session, 2, 1);
    assert_button(&mut session, 0, 1);
    let released = session.call("press", json!({"component": 0, "action": "release"}));
    assert_eq!(released["value"]["value"], 0);
    assert_eq!(session.editor.mcp_document(), document);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.dirty());
}

#[test]
fn canvas_releases_a_held_button_in_its_original_instance_when_switching_tabs() {
    let mut session = nested_buttons();
    open_buttons(&mut session, 0);
    assert_button(&mut session, 0, 0);
    session.editor.fit = false;
    session.editor.zoom = 1.0;
    session.editor.pan = egui::Vec2::ZERO;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let canvas = View {
        origin: screen.center(),
        zoom: 1.0,
    };
    let pos = paint::button_face(&canvas, &session.editor.visible_circuit().nodes[0]).center();
    let ctx = session.ctx.clone();
    let frame = |session: &mut Session, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| session.editor.canvas(ui));
            },
        );
        output.textures_delta.clear();
    };
    frame(&mut session, vec![]);
    frame(
        &mut session,
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    );
    assert!(session.editor.held_control.is_some());
    assert_button(&mut session, 0, 1);

    open_buttons(&mut session, 1);
    assert!(session.editor.held_control.is_none());
    assert_button(&mut session, 0, 0);
    open_buttons(&mut session, 0);
    assert_button(&mut session, 0, 0);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.dirty());
}
