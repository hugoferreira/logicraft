use super::{Env, Session};
use crate::scope::{Capture, ScopeView};
use rstest::rstest;
use serde_json::{Value, json};
use std::{ops::Range, sync::Arc};

fn navigate_in_window<T: Capture>(view: &mut ScopeView<T>, frame: &Arc<T>) -> Range<usize> {
    let frame = Arc::clone(view.frame(frame));
    let length = frame.sample_count();
    view.zoom(length, true);
    view.move_window(&frame, -5);
    view.set_signal_visibility(1, false);
    view.place_marker(&frame, 0, 5);
    view.place_marker(&frame, 1, 2);
    view.visible_range(length)
}

#[rstest]
#[case::digital("digital:Half-adder")]
#[case::analog("analog:rc")]
fn navigation_and_measurement_follow_the_window_scope(#[case] id: &str) {
    let mut agent = Session::new();
    let mut person = Session::new();
    for session in [&mut agent, &mut person] {
        session.call("open_example", json!({"id": id, "discard_changes": true}));
        session.call("scope_configure", json!({"open": true}));
        if id.starts_with("digital:") {
            session.call("scope_configure", json!({"depth": 256}));
        }
        session.call("step", json!({"count": 800}));
    }
    person.draw();
    let all = agent.call("scope_read", json!({"last": 4096}));
    let all_rows = all["rows"].as_array().unwrap();
    let expected = if let Some(live) = &person.editor.sample.analog {
        navigate_in_window(&mut person.editor.analog_timing_view, live)
    } else {
        navigate_in_window(&mut person.editor.timing_view, &person.editor.sample)
    };
    assert!(expected.len() > 64);
    let channels: Vec<_> = all["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|channel| channel["channel"].as_u64().unwrap())
        .filter(|&channel| channel != 1)
        .collect();
    let state = agent.call(
        "scope_view",
        json!({
            "zoom": "in", "pan": -5, "cursor_a": 5, "cursor_b": 2,
            "visible_channels": channels,
        }),
    );
    assert_eq!(state, person.call("scope_view", json!({})));
    assert_eq!(
        state["visible"],
        json!({"start": expected.start, "end": expected.end})
    );
    assert_eq!(state["visible_channels"], json!(channels));
    assert_eq!(state["frozen"], true);

    let visible = agent.call("scope_read", json!({"range": "visible"}));
    assert_eq!(visible["rows"].as_array().unwrap(), &all_rows[expected]);
    let cursors = agent.call("scope_read", json!({"range": "cursors"}));
    assert_eq!(cursors["rows"].as_array().unwrap(), &all_rows[2..=5]);
    let measured = agent.call(
        "scope_read",
        json!({"format": "measurements", "range": "cursors"}),
    );
    assert_eq!(
        measured,
        person.call(
            "scope_read",
            json!({"format": "measurements", "range": "cursors"})
        )
    );
    assert_eq!(measured["samples"], 4);
    let measured_channels: Vec<_> = measured["measurements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reading| {
            assert_eq!(reading["valid_samples"], 4);
            reading["channel"].as_u64().unwrap()
        })
        .collect();
    assert_eq!(measured_channels, channels);

    let restored = agent.call("scope_view", json!({"zoom":"fit","clear_cursors":true}));
    assert_eq!(
        restored["visible"],
        json!({"start": 0, "end": all_rows.len()})
    );
    assert_eq!(restored["cursor_a"], Value::Null);
    assert!(
        agent
            .error("scope_read", json!({"range":"cursors"}))
            .contains("Place cursors")
    );
    assert_eq!(agent.call("get_status", json!({}))["can_undo"], false);
}

#[test]
fn invalid_navigation_leaves_the_view_unchanged() {
    let mut session = Session::new();
    session.call("scope_configure", json!({"open":true}));
    session.call("step", json!({"count":32}));
    let before = session.call("scope_view", json!({}));
    assert!(
        session
            .error("scope_view", json!({"zoom":"in","cursor_a":9999}))
            .contains("cursor_a")
    );
    assert!(
        session
            .error("scope_view", json!({"zoom":"in","visible_channels":[99]}))
            .contains("channel 99")
    );
    assert!(
        session
            .error("scope_view", json!({"floating":true}))
            .contains("window-attached")
    );
    assert_eq!(session.call("scope_view", json!({})), before);
    assert_eq!(
        session.call("scope_view", json!({"axis":"updates"}))["axis"],
        "updates"
    );
    session.call(
        "open_example",
        json!({"id":"analog:rc", "discard_changes":true}),
    );
    assert!(
        session
            .error("scope_view", json!({"axis":"time"}))
            .contains("digital")
    );
    assert_eq!(session.call("scope_view", json!({}))["axis"], Value::Null);
}

#[test]
fn a_window_attached_session_can_float_and_dock_the_scope() {
    let mut session = Session::new();
    session.call("scope_configure", json!({"open":true}));
    let env = Env {
        ctx: &session.ctx,
        gpu: None,
        headless: false,
    };
    for floating in [true, false] {
        let result = session
            .editor
            .mcp_call(&env, "scope_view", &json!({"floating": floating}));
        assert_ne!(result["isError"], true, "{result}");
        let state: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(state["floating"], floating);
        assert_eq!(session.editor.scope_floating, floating);
    }
}
