use super::Session;
use super::equivalence::{assert_same, pair};
use crate::render::paint::CanvasBackground;
use crate::workbench::{analog_ui, shortcut_menu};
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
fn shortcut_reference_matches_the_rendered_platform_menu() {
    let mut session = Session::new();
    let mut frame = session.ctx.run_ui(egui::RawInput::default(), shortcut_menu);
    frame.textures_delta.clear();
    let menu: Vec<_> = frame
        .shapes
        .into_iter()
        .filter_map(|shape| match shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
            _ => None,
        })
        .collect();
    let reply = session.call("keyboard_shortcuts", json!({}));
    let rows = reply["shortcuts"].as_array().unwrap();
    let result: Vec<_> = rows
        .iter()
        .flat_map(|row| {
            [
                row["action"].as_str().unwrap(),
                row["keys"].as_str().unwrap(),
            ]
        })
        .collect();
    assert_eq!(result, menu);
    assert!(rows.contains(&json!({"action": "Scope", "keys": "F6"})));
    let find = if cfg!(target_os = "macos") {
        "⌘F"
    } else {
        "Ctrl+F"
    };
    assert!(rows.contains(&json!({"action": "Find component", "keys": find})));
}
