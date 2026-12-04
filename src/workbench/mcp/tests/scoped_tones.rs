use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use crate::keypad::{KEY_BITS, KeypadMode};
use crate::render::paint::{self, View};
use crate::subcircuit::{self, Module};
use eframe::egui;
use serde_json::json;
use std::sync::Arc;

fn nested_keypads() -> Session {
    let mut keypad = Node::new(Kind::DigitKeypad, Point(0, 0), "Telephone");
    keypad.keypad_mode = KeypadMode::Tone;
    let pwm = keypad.positioned_pins().next().unwrap().1;
    let output = Node::new(Kind::Output, Point(280, 0), "PWM");
    let leaf = Arc::new(
        Module::from_circuit(
            "Keypad".into(),
            Circuit {
                wires: vec![Wire(pwm, output.pos)],
                nodes: vec![keypad, output],
                ..Circuit::default()
            },
        )
        .unwrap(),
    );
    let block = Arc::new(
        Module::from_circuit(
            "Parent".into(),
            Circuit {
                nodes: vec![
                    subcircuit::component(leaf.clone(), Point(0, 0)),
                    subcircuit::component(leaf, Point(0, 180)),
                    Node::new(Kind::Output, Point(280, 0), "Q"),
                ],
                ..Circuit::default()
            },
        )
        .unwrap(),
    );
    let mut session = Session::new();
    session.editor.load(
        Circuit {
            nodes: vec![subcircuit::component(block, Point(0, 0))],
            ..Circuit::default()
        },
        "Nested keypads".into(),
        None,
    );
    session.call("set_simulation", json!({"running": true}));
    session
}

fn open_keypad(session: &mut Session, instance: usize) {
    session.call("set_view", json!({"tab": 0, "open_subcircuit": 0}));
    session.call("set_view", json!({"open_subcircuit": instance}));
}

fn output(session: &mut Session) -> u64 {
    let sample = session.call("read_signals", json!({"points": [{"component": 1}]}));
    sample["points"][0]["value"]["value"].as_u64().unwrap()
}

fn held_key(session: &mut Session) -> Signal {
    session.call("get_status", json!({}));
    let scope = session.editor.view_scope().unwrap();
    session.editor.sample.signals.tone_key_value(scope, 0)
}

#[test]
fn mcp_hold_release_and_tap_play_pwm_only_in_the_active_instance() {
    let mut session = nested_keypads();
    let document = session.editor.mcp_document();
    open_keypad(&mut session, 0);
    assert_eq!(output(&mut session), 0);
    assert!(
        session
            .error("press", json!({"component": 0, "bit": 12}))
            .contains("below 12")
    );
    assert!(
        session
            .error("press", json!({"component": 0}))
            .contains("with `bit`")
    );

    session.call(
        "press",
        json!({"component": 0, "action": "press", "bit": 10}),
    );
    assert_eq!(held_key(&mut session), Signal::Bits(1 << 10, KEY_BITS));
    session.editor.advance_clocks(0.0);
    assert_eq!(output(&mut session), 1);

    open_keypad(&mut session, 1);
    assert_eq!(held_key(&mut session), Signal::Bits(0, KEY_BITS));
    assert_eq!(output(&mut session), 0);
    open_keypad(&mut session, 0);
    assert_eq!(held_key(&mut session), Signal::Bits(1 << 10, KEY_BITS));
    session.call("press", json!({"component": 0, "action": "release"}));
    assert_eq!(held_key(&mut session), Signal::Bits(0, KEY_BITS));
    for ms in 1..60 {
        session.editor.advance_clocks(f64::from(ms) / 1000.0);
    }
    assert_eq!(session.editor.advance_clocks(0.060), None);
    assert_eq!(output(&mut session), 0);

    session.call("press", json!({"component": 0, "bit": 11}));
    assert_eq!(held_key(&mut session), Signal::Bits(0, KEY_BITS));
    session.editor.advance_clocks(0.060);
    assert_eq!(output(&mut session), 1);
    assert_eq!(session.editor.mcp_document(), document);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.dirty());
}

#[test]
fn switching_tabs_releases_the_canvas_key_in_its_original_instance() {
    let mut session = nested_keypads();
    open_keypad(&mut session, 0);
    assert_eq!(output(&mut session), 0);
    session.editor.fit = false;
    session.editor.zoom = 1.0;
    session.editor.pan = egui::Vec2::ZERO;
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
    let canvas = View {
        origin: screen.center(),
        zoom: 1.0,
    };
    let node = &session.editor.visible_circuit().nodes[0];
    let pos = canvas.at(node.transform(Point(26, -42)));
    assert_eq!(paint::keypad_digit_at(&canvas, node, pos), Some(1));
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
    assert_eq!(held_key(&mut session), Signal::Bits(2, KEY_BITS));

    open_keypad(&mut session, 1);
    assert!(session.editor.held_control.is_none());
    assert_eq!(held_key(&mut session), Signal::Bits(0, KEY_BITS));
    open_keypad(&mut session, 0);
    assert_eq!(held_key(&mut session), Signal::Bits(0, KEY_BITS));
    for ms in 0..60 {
        session.editor.advance_clocks(f64::from(ms) / 1000.0);
    }
    assert_eq!(session.editor.advance_clocks(0.060), None);
    assert_eq!(output(&mut session), 0);
    assert!(!session.editor.dirty());
}
