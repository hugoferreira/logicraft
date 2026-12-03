use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Signal};
use crate::render::paint::{self, View};
use crate::subcircuit::{self, Module};
use crate::terminal::KeyboardMode;
use eframe::egui;
use serde_json::json;
use std::sync::Arc;

fn nested_devices() -> Session {
    let mut terminal = Node::new(Kind::Terminal, Point(400, 0), "Terminal");
    terminal.terminal.tx = true;
    terminal.terminal.local_echo = true;
    let mut keyboard = Node::new(Kind::Keyboard, Point(100, 220), "Keyboard");
    keyboard.terminal.keyboard_mode = KeyboardMode::Matrix;
    let leaf = Circuit {
        nodes: vec![
            terminal,
            Node::new(Kind::Output, Point(500, 400), "Leaf out"),
            keyboard,
        ],
        ..Circuit::default()
    };
    let leaf = Arc::new(Module::from_circuit("Leaf".into(), leaf).unwrap());
    let outer = Circuit {
        nodes: vec![
            subcircuit::component(leaf, Point(0, 0)),
            Node::new(Kind::Output, Point(200, 240), "Outer out"),
        ],
        ..Circuit::default()
    };
    let outer = Arc::new(Module::from_circuit("Outer".into(), outer).unwrap());
    let root = Circuit {
        nodes: vec![
            subcircuit::component(outer.clone(), Point(0, 0)),
            subcircuit::component(outer, Point(0, 160)),
        ],
        ..Circuit::default()
    };
    let mut session = Session::new();
    session.editor.load(root, "Scoped keyboards".into(), None);
    session.call("set_simulation", json!({"running": false}));
    session
}

fn open_terminal_view(session: &mut Session, instance: usize) {
    session.call("set_view", json!({"tab": 0, "open_subcircuit": instance}));
    session.call("set_view", json!({"open_subcircuit": 0}));
}

#[test]
fn mcp_typing_echoes_in_only_the_active_nested_terminal() {
    let mut session = nested_devices();
    let document = session.editor.mcp_document();
    for (instance, text) in [(0, "Left"), (1, "Right")] {
        open_terminal_view(&mut session, instance);
        let blank = session.call("read_display", json!({"component": 0}));
        assert_eq!(blank["lines"], json!([]));
        let typed = session.call("type_text", json!({"component": 0, "text": text}));
        assert_eq!(typed["bytes_sent"], text.len());
        let screen = session.call("read_display", json!({"component": 0}));
        assert_eq!(screen["lines"], json!([text]));
    }
    let key = session.call("press_key", json!({"component": 0, "key": "Backspace"}));
    assert_eq!(key["bytes_sent"], 1);
    session.call("type_text", json!({"component": 0, "text": "!"}));
    assert_eq!(
        session.call("read_display", json!({"component": 0}))["lines"],
        json!(["Righ!"])
    );

    open_terminal_view(&mut session, 0);
    assert_eq!(
        session.call("read_display", json!({"component": 0}))["lines"],
        json!(["Left"])
    );
    assert_eq!(session.editor.mcp_document(), document);
    assert_eq!(session.editor.session.document().undo_len(), 0);
    assert!(!session.editor.dirty());
}

#[test]
fn window_tab_switch_releases_the_key_in_its_original_instance() {
    let mut session = nested_devices();
    open_terminal_view(&mut session, 0);
    session.call("get_status", json!({}));
    let keyboard = &session.editor.visible_circuit().nodes[2];
    let pins: Vec<_> = keyboard.positioned_pins().map(|(_, point)| point).collect();
    let center = paint::node_rect(&View::WORLD, keyboard).center();
    session.editor.canvas_click(&View::WORLD, center, false);
    assert_eq!(
        session.editor.keyboard_capture.as_ref().unwrap().instance,
        [0, 0]
    );
    session.draw();
    let mut frame = session.ctx.run_ui(
        egui::RawInput {
            events: vec![
                egui::Event::WindowFocused(true),
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: Some(egui::Key::A),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            ..Default::default()
        },
        |ui| assert!(session.editor.keyboard_input(ui.ctx())),
    );
    frame.textures_delta.clear();
    let sample = |session: &mut Session, value| {
        session.call("get_status", json!({}));
        let scope = session.editor.view_scope().unwrap();
        let signals = &session.editor.sample.signals;
        for &pin in &pins {
            assert_eq!(signals.scoped_at(scope, pin), Signal::Bits(value, 8));
        }
    };
    sample(&mut session, 0xF7);
    open_terminal_view(&mut session, 1);
    assert!(session.editor.keyboard_capture.is_none());
    sample(&mut session, 0xFF);
    open_terminal_view(&mut session, 0);
    sample(&mut session, 0xFF);
    assert!(!session.editor.dirty());
}
