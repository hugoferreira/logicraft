use super::Session;
use crate::circuit::{Circuit, Point, Wire};
use crate::runtime::{MAX_ADDED_NET_TRACES, Runtime};
use serde_json::json;
use std::sync::{Once, mpsc};
use std::time::Duration;

#[test]
fn rejected_analog_batch_preserves_the_open_scope_and_frozen_capture() {
    let mut session = Session::new();
    session.call("open_example", json!({"id": "analog:rc"}));
    let before = session.call(
        "scope_configure",
        json!({"add": [{"at": [0, 20], "label": "Source"}]}),
    );
    session.call("scope_control", json!({"frozen": true}));
    let rows = session.call("scope_read", json!({}));
    let error = session.error(
        "scope_configure",
        json!({
            "open": false,
            "clear": true,
            "add": [{"at": [200, 20]}, {"at": {"component": 99}}],
        }),
    );
    assert!(error.contains("component 99"), "{error}");

    let after = session.call("scope_configure", json!({}));
    assert_eq!(after["open"], true);
    assert_eq!(after["channels"], before["channels"]);
    assert_eq!(session.call("scope_control", json!({}))["frozen"], true);
    assert_eq!(session.call("scope_read", json!({})), rows);
}

#[test]
fn analog_capacity_checks_the_whole_batch_and_uses_surviving_net_aliases() {
    let mut session = Session::new();
    session.call("open_example", json!({"id": "analog:rc"}));
    let before = session.call(
        "scope_configure",
        json!({"add": [
            {"at": [0, 20], "label": "Source"},
            {"at": [200, 20], "label": "Output"},
            {"current": 1, "label": "Resistor"},
        ]}),
    );
    assert_eq!(before["channels"].as_array().unwrap().len(), 3);
    let error = session.error(
        "scope_configure",
        json!({"add": [{"at": [0, 100]}, {"at": [0, 20], "minus": [200, 20]}]}),
    );
    assert!(error.contains("holds 4 traces"), "{error}");
    assert_eq!(
        session.call("scope_configure", json!({}))["channels"],
        before["channels"]
    );

    let after = session.call(
        "scope_configure",
        json!({"remove": [0], "add": [
            {"at": [260, 20], "label": "Output alias"},
            {"at": [0, 100], "label": "Ground"},
            {"at": [0, 20], "minus": [200, 20], "label": "Drop"},
        ]}),
    );
    assert_eq!(after["channels"].as_array().unwrap().len(), 4);
    for (slot, label) in ["Ground", "Vout", "Resistor", "Drop"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(after["channels"][slot]["channel"], slot);
        assert_eq!(after["channels"][slot]["label"], label);
    }
    let rebuilt = session.call(
        "scope_configure",
        json!({"clear": true, "add": [{"at": [0, 20], "label": "New source"}]}),
    );
    assert_eq!(rebuilt["channels"].as_array().unwrap().len(), 1);
    assert_eq!(rebuilt["channels"][0]["label"], "New source");
}

#[test]
fn rejected_digital_batch_preserves_the_panel_channels_and_capture() {
    let mut session = Session::new();
    session.half_adder();
    let before = session.call(
        "scope_configure",
        json!({"add": [{"at": {"component": 0}, "label": "Input net"}]}),
    );
    let channel = before["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|channel| channel["label"] == "Input net")
        .unwrap()["channel"]
        .clone();
    session.call("scope_control", json!({"frozen": true}));
    let rows = session.call("scope_read", json!({}));
    for invalid in [
        json!({"open": false, "remove": [channel], "depth": 1}),
        json!({"remove": [channel], "add": [{"at": {"component": 1}}, {"at": [0]}]}),
        json!({"remove": [channel], "add": [{"at": [2400, 400]}]}),
    ] {
        session.error("scope_configure", invalid);
        let after = session.call("scope_configure", json!({}));
        assert_eq!(after["open"], true);
        assert_eq!(after["channels"], before["channels"]);
        assert_eq!(session.call("scope_control", json!({}))["frozen"], true);
        assert_eq!(session.call("scope_read", json!({})), rows);
    }
}

#[test]
fn digital_capacity_is_checked_after_original_index_removal_and_net_deduplication() {
    let mut session = Session::new();
    let circuit = Circuit {
        wires: (0..=MAX_ADDED_NET_TRACES as i32)
            .map(|row| Wire(Point(0, 40 * row), Point(20, 40 * row)))
            .collect(),
        ..Circuit::default()
    };
    session
        .editor
        .load(circuit, "Independent scope nets".into(), None);
    let additions = (0..MAX_ADDED_NET_TRACES)
        .map(|row| json!({"at": [0, 40 * row], "label": format!("Original {row}")}))
        .collect::<Vec<_>>();
    let before = session.call("scope_configure", json!({"add": additions}));
    assert_eq!(
        before["channels"].as_array().unwrap().len(),
        MAX_ADDED_NET_TRACES
    );
    let extra = json!({"at": [0, 40 * MAX_ADDED_NET_TRACES], "label": "Extra"});
    let error = session.error("scope_configure", json!({"open": false, "add": [extra]}));
    assert!(error.contains("added nets"), "{error}");
    assert_eq!(session.call("scope_configure", json!({})), before);

    let after = session.call(
        "scope_configure",
        json!({"remove": [0, 0], "add": [
            {"at": [20, 40], "label": "Alias"},
            extra
        ]}),
    );
    assert_eq!(
        after["channels"].as_array().unwrap().len(),
        MAX_ADDED_NET_TRACES
    );
    assert_eq!(after["channels"][0]["label"], "Original 1");
    assert_eq!(
        after["channels"][MAX_ADDED_NET_TRACES - 1]["label"],
        "Extra"
    );
}

#[test]
fn an_unpublished_batch_acknowledges_all_queued_additions() {
    let mut session = Session::new();
    session.call("open_example", json!({"id": "analog:rc"}));
    session.call("scope_configure", json!({"open": false}));
    let (published, first_frame) = mpsc::channel();
    let (resume, paused) = mpsc::channel();
    let first = Once::new();
    *session.editor.session.runtime_mut() = Runtime::spawn(session.editor.circuit().clone(), false, move || {
        first.call_once(|| {
            let _ = published.send(());
            let _ = paused.recv();
        });
    });
    first_frame.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(session.editor.settle());
    let pending = session.call(
        "scope_configure",
        json!({"add": [
            {"at": [0, 20], "label": "Source"},
            {"at": [200, 20], "label": "Output"},
        ]}),
    );
    resume.send(()).unwrap();
    assert_eq!(pending["sample_current"], false);
    assert!(pending["channels"].is_null());

    let current = session.call("scope_configure", json!({}));
    assert_eq!(current["sample_current"], true);
    assert_eq!(current["channels"].as_array().unwrap().len(), 2);
    assert_eq!(current["channels"][0]["label"], "Source");
    assert_eq!(current["channels"][1]["label"], "Output");
}
