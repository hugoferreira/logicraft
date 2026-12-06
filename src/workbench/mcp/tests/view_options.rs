use super::Session;
use super::equivalence::{assert_same, pair};
use crate::render::paint::CanvasBackground;
use crate::workbench::analog_ui;
use eframe::egui;
use serde_json::json;

#[test]
fn bus_display_options_are_independent_view_settings() {
    let (person, mut agent) = pair();
    for (patch, thick, widths) in [
        (json!({}), false, false),
        (json!({"thick_bus_wires": true}), true, false),
        (json!({"show_bus_widths": true}), true, true),
        (json!({"thick_bus_wires": false}), false, true),
    ] {
        let view = agent.call("set_view", patch);
        assert_eq!(view["thick_bus_wires"], thick);
        assert_eq!(view["show_bus_widths"], widths);
        assert_same(&person, &agent);
    }
}

#[test]
fn canvas_background_selects_the_same_options_as_the_window() {
    let (mut person, mut agent) = pair();
    let initial = agent.call("set_view", json!({}));
    assert_eq!(initial["canvas_background"], "dotted");
    assert!(initial["analog_display"].is_null());
    for ((background, _), key) in CanvasBackground::OPTIONS
        .into_iter()
        .zip(["dotted", "grid", "none"])
    {
        person.editor.panels.background = background;
        let view = agent.call("set_view", json!({"canvas_background": key}));
        assert_eq!(view["canvas_background"], key);
        assert!(agent.editor.panels.background == person.editor.panels.background);
        assert_same(&person, &agent);
    }
    let error = agent.error(
        "set_view",
        json!({
            "canvas_background": "grid",
            "analog_display": {"mode": "electrons"},
        }),
    );
    assert!(error.contains("analog circuits"), "{error}");
    assert_eq!(
        agent.call("set_view", json!({}))["canvas_background"],
        "none"
    );
}

#[test]
fn analog_display_matches_the_window_and_updates_worker_sampling() {
    let (mut person, mut agent) = pair();
    let (circuit, _, _) = analog_ui::rc_example();
    person
        .editor
        .load(circuit.clone(), "RC filter".into(), None);
    agent.editor.load(circuit, "RC filter".into(), None);
    assert_eq!(
        agent.call("set_view", json!({}))["analog_display"],
        json!({"mode": "voltage", "show_voltage": false, "speed": 1.0})
    );

    let render = |person: &mut Session, events| {
        let mut frame = person.ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                person.editor.analog_signal_display(ui);
            },
        );
        frame.textures_delta.clear();
        frame
    };
    let click_option = |person: &mut Session, caption: &str| {
        let frame = render(person, Vec::new());
        let pos = frame
            .shapes
            .into_iter()
            .find_map(|shape| match shape.shape {
                egui::Shape::Text(text) if text.galley.text() == caption => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("analog radio option is visible");
        let click = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        render(person, vec![egui::Event::PointerMoved(pos), click(true)]);
        render(person, vec![click(false)]);
    };
    for (caption, mode, enabled) in [
        ("Moving electrons", "electrons", true),
        ("Voltage colour", "voltage", false),
    ] {
        click_option(&mut person, caption);
        let view = agent.call("set_view", json!({"analog_display": {"mode": mode}}));
        assert_eq!(view["analog_display"]["mode"], mode);
        for session in [&person, &agent] {
            assert_eq!(session.editor.electron_display.enabled, enabled);
            assert_eq!(session.editor.analog_flow_sampling, enabled);
            let sample = session.editor.sample.analog.as_ref().unwrap();
            assert_eq!(!sample.wire_flow.is_empty(), enabled);
        }
        assert_same(&person, &agent);
    }
}

#[test]
fn analog_display_options_are_partial_and_invalid_patches_preserve_state() {
    let mut session = Session::new();
    session.call("new_circuit", json!({"domain": "analog"}));
    session.call(
        "set_view",
        json!({"analog_display": {"show_voltage": true, "speed": 0.25}}),
    );
    let expected = session.call("set_view", json!({"analog_display": {"mode": "electrons"}}));
    assert_eq!(
        expected["analog_display"],
        json!({"mode": "electrons", "show_voltage": true, "speed": 0.25})
    );
    for (patch, message) in [
        (
            json!({"mode": "voltage", "speed": 0.249}),
            "between 0.25 and 4",
        ),
        (json!({"speed": 4.001}), "between 0.25 and 4"),
        (json!({"show_voltage": "yes"}), "boolean"),
        (json!({"mode": "amps"}), "must be voltage or electrons"),
        (json!({"typo": true}), "only accepts"),
    ] {
        let error = session.error(
            "set_view",
            json!({
                "canvas_background": "grid", "analog_display": patch,
            }),
        );
        assert!(error.contains(message), "{error}");
        assert_eq!(session.call("set_view", json!({})), expected);
    }
    let updated = session.call("set_view", json!({"analog_display": {"speed": 4.0}}));
    assert_eq!(
        updated["analog_display"],
        json!({"mode": "electrons", "show_voltage": true, "speed": 4.0})
    );
    session.call("new_circuit", json!({"domain": "digital"}));
    assert!(!session.editor.analog_flow_sampling);
    assert!(session.call("set_view", json!({}))["analog_display"].is_null());
    session.call("new_circuit", json!({"domain": "analog"}));
    assert!(session.editor.analog_flow_sampling);
    assert_eq!(
        session.call("set_view", json!({}))["analog_display"],
        updated["analog_display"]
    );
}

#[test]
fn view_options_opens_a_floating_shortcut_reference_with_platform_keys() {
    let mut session = Session::new();
    let ctx = session.ctx.clone();
    let frame = |session: &mut Session, events| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::from(crate::render::snapshot::MIN_WINDOW_SIZE),
                )),
                events,
                ..Default::default()
            },
            |ui| session.editor.draw(ui),
        );
        output.textures_delta.clear();
        output
    };
    let locate = |output: &egui::FullOutput, caption| {
        output.shapes.iter().find_map(|entry| match &entry.shape {
            egui::Shape::Text(text) if text.galley.text() == caption => {
                let bounds = text.visual_bounding_rect();
                entry
                    .clip_rect
                    .expand(0.5)
                    .contains_rect(bounds)
                    .then_some(bounds.center())
            }
            _ => None,
        })
    };
    let click = |session: &mut Session, position| {
        for pressed in [true, false] {
            frame(
                session,
                vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        frame(session, Vec::new())
    };
    frame(&mut session, Vec::new());
    let editor = frame(&mut session, Vec::new());
    assert!(locate(&editor, "Keyboard shortcuts").is_none());
    let menu = click(&mut session, locate(&editor, "View options").unwrap());
    assert!(locate(&menu, "Component library").is_some());
    let reference = click(&mut session, locate(&menu, "Keyboard shortcuts…").unwrap());
    assert!(locate(&reference, "Keyboard shortcuts").is_some());
    assert!(locate(&reference, "Component library").is_none());
    for name in ["Canvas", "Editing", "Simulation & analysis", "Views & files"] {
        assert!(locate(&reference, name).is_some(), "Missing group {name}");
    }
    for (left, right) in [("Canvas", "Views & files"), ("Editing", "Simulation & analysis")] {
        let left = locate(&reference, left).unwrap();
        let right = locate(&reference, right).unwrap();
        assert!(left.x < right.x && (left.y - right.y).abs() < 2.0);
    }
    let select_key = locate(&reference, "V").unwrap();
    let rotate_key = locate(&reference, "R").unwrap();
    assert!((select_key.x - rotate_key.x).abs() < 1.0);

    let reply = session.call("keyboard_shortcuts", json!({}));
    let rows = reply["shortcuts"].as_array().unwrap();
    for row in rows {
        let action = row["action"].as_str().unwrap();
        assert!(locate(&reference, action).is_some(), "Missing {action}");
        for key in row["keys"].as_str().unwrap().split(" / ") {
            assert!(locate(&reference, key).is_some(), "Missing key {key} for {action}");
        }
    }
    assert!(rows.contains(&json!({"action": "Scope", "keys": "F6"})));
    let find = if cfg!(target_os = "macos") {
        "⌘F"
    } else {
        "Ctrl+F"
    };
    assert!(rows.contains(&json!({"action": "Find component", "keys": find})));

    let last_shortcut = locate(&reference, "Save as").unwrap();
    frame(
        &mut session,
        vec![
            egui::Event::PointerMoved(locate(&reference, "Select all").unwrap()),
            egui::Event::MouseWheel {
                source: egui::MouseWheelSource::Unknown,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -96.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
            },
        ],
    );
    for _ in 0..4 {
        let after_wheel = frame(&mut session, Vec::new());
        assert_eq!(locate(&after_wheel, "Save as"), Some(last_shortcut));
    }
    session.editor.duplicate_active_view();
    let switched = frame(&mut session, Vec::new());
    assert!(locate(&switched, "Keyboard shortcuts").is_some());
}
