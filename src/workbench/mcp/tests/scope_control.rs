use super::Session;
use crate::scope::{Edge, Mode, Persistence, Trigger};
use serde_json::{Value, json};

#[test]
fn single_trigger_holds_a_record_and_rearms_without_a_window() {
    let mut session = Session::new();
    session.half_adder();
    session.call("scope_configure", json!({"open": true}));
    let ready = session.call(
        "scope_control",
        json!({"mode": "single", "channel": 0, "samples": 4, "pretrigger": 50}),
    );
    assert_eq!(ready["waiting_for_trigger"], true);
    assert!(
        session
            .error("scope_read", json!({}))
            .contains("waiting for a trigger")
    );

    let rising_edge = |session: &mut Session| {
        session.call(
            "set_inputs",
            json!({"values": [{"component": 0, "value": 0}]}),
        );
        session.call("step", json!({"count": 4}));
        session.call(
            "set_inputs",
            json!({"values": [{"component": 0, "value": 1}]}),
        );
        session.call("step", json!({"count": 4}));
    };
    rising_edge(&mut session);
    let first = session.call("scope_read", json!({}));
    assert_eq!(first["samples"], 4);
    let rows = first["rows"].as_array().unwrap();
    let levels: Vec<_> = rows
        .iter()
        .map(|row| row["values"][0].as_str().unwrap())
        .collect();
    assert_eq!(levels, ["0", "0", "1", "1"]);
    assert_eq!(
        session.call("scope_control", json!({}))["trigger_sample"],
        2
    );

    let csv = session.call("scope_read", json!({"format": "csv"}));
    assert_eq!(csv["csv"].as_str().unwrap().lines().count(), 5);
    let stats = session.call("scope_read", json!({"format": "measurements", "last": 2}));
    assert_eq!(stats["measurements"][0]["valid_samples"], 2);
    let tail = session.call("scope_read", json!({"last": 2}));
    assert_eq!(tail["rows"].as_array().unwrap(), &rows[2..]);
    rising_edge(&mut session);
    assert_eq!(session.call("scope_read", json!({})), first);

    let rearmed = session.call("scope_control", json!({"rearm": true}));
    assert_eq!(rearmed["waiting_for_trigger"], true);
    assert_eq!(rearmed["trigger_sample"], Value::Null);
    rising_edge(&mut session);
    let second = session.call("scope_read", json!({}));
    assert!(
        second["rows"][0]["update"].as_u64().unwrap()
            > first["rows"][3]["update"].as_u64().unwrap()
    );
}

#[test]
fn analog_and_digital_freeze_match_the_window() {
    for id in ["digital:Half-adder", "analog:rc"] {
        let mut person = Session::new();
        let mut agent = Session::new();
        for session in [&mut person, &mut agent] {
            session.call("open_example", json!({"id": id, "discard_changes": true}));
            session.call("scope_configure", json!({"open": true}));
            session.call("step", json!({"count": 40}));
        }
        person.draw();
        if let Some(live) = &person.editor.sample.analog {
            person.editor.analog_timing_view.set_frozen(live, true);
        } else {
            person
                .editor
                .timing_view
                .set_frozen(&person.editor.sample, true);
        }
        assert_eq!(
            agent.call("scope_control", json!({"frozen": true}))["frozen"],
            true
        );
        let frozen = agent.call("scope_read", json!({"last": 4}));
        assert_eq!(person.call("scope_read", json!({"last": 4})), frozen);
        for session in [&mut person, &mut agent] {
            session.call("step", json!({"count": 40}));
            assert_eq!(session.call("scope_read", json!({"last": 4})), frozen);
        }
        agent.call("scope_control", json!({"frozen": false}));
        assert_ne!(agent.call("scope_read", json!({"last": 4})), frozen);
        let status = agent.call("get_status", json!({}));
        assert_eq!(status["unsaved_changes"], false);
        assert_eq!(status["can_undo"], false);
    }
}

#[test]
fn analog_trigger_and_persistence_match_the_window_settings() {
    let mut person = Session::new();
    let mut agent = Session::new();
    for session in [&mut person, &mut agent] {
        session.call(
            "open_example",
            json!({"id": "analog:rc", "discard_changes": true}),
        );
        session.call("step", json!({"count": 40}));
    }
    let trigger = Trigger {
        mode: Mode::Normal,
        channel: 1,
        edge: Edge::Falling,
        level: 1.5,
        hysteresis: 0.1,
        samples: 64,
        pretrigger: 40,
        holdoff_ms: 0.05,
    };
    let frame = person.editor.sample.analog.as_ref().unwrap();
    person
        .editor
        .analog_timing_view
        .set_trigger(frame.as_ref(), trigger, false);
    person
        .editor
        .analog_timing_view
        .set_persistence(Persistence::Hold, false);
    person.draw();

    let state = agent.call(
        "scope_control",
        json!({
            "mode": "normal", "channel": 1, "edge": "falling", "level": 1.5,
            "hysteresis": 0.1, "samples": 64, "pretrigger": 40, "holdoff_ms": 0.05,
            "persistence": "hold",
        }),
    );
    assert_eq!(agent.editor.worker_trigger, person.editor.worker_trigger);
    assert_eq!(person.call("scope_control", json!({})), state);
    let invalid = agent.error("scope_control", json!({"level": 2.0, "hysteresis": -0.1}));
    assert!(invalid.contains("hysteresis"), "{invalid}");
    assert_eq!(agent.call("scope_control", json!({})), state);
    let cleared = agent.call(
        "scope_control",
        json!({"persistence": "fade", "clear_persistence": true}),
    );
    assert_eq!(cleared["persistence"], "fade");
    assert_eq!(cleared["past_sweeps"], 0);
    // Closing the analog scope resets its capture controls, as in the window.
    agent.call("scope_configure", json!({"open": false}));
    agent.call("scope_configure", json!({"open": true}));
    let reopened = agent.call("scope_control", json!({}));
    assert_eq!(reopened["persistence"], "off");
    assert_eq!(reopened["trigger"]["mode"], "live");
}

#[test]
fn invalid_digital_trigger_settings_leave_the_scope_unchanged() {
    let mut session = Session::new();
    assert!(session.error("scope_control", json!({})).contains("closed"));
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "input", "label": "BUS", "at": [0, 0], "bits": 8},
            {"kind": "input", "label": "GATE", "at": [0, 60]},
        ]}),
    );
    session.call("scope_configure", json!({"open": true}));
    let before = session.call("scope_control", json!({}));
    for (args, message) in [
        (
            json!({"mode": "single", "channel": 0, "persistence": "hold"}),
            "Channel 0",
        ),
        (json!({"level": 1}), "analog"),
        (json!({"rearm": true}), "single"),
        (json!({"samples": 1}), "samples"),
        (json!({"pretrigger": 91}), "pretrigger"),
        (json!({"holdoff_ms": 60001}), "holdoff_ms"),
    ] {
        let error = session.error("scope_control", args);
        assert!(error.contains(message), "{error}");
        assert_eq!(session.call("scope_control", json!({})), before);
    }
    let armed = session.call("scope_control", json!({"mode": "normal"}));
    assert_eq!(armed["trigger"]["channel"], 1);
}

#[test]
fn large_scope_csv_matches_the_window_and_reports_its_size_at_the_inline_limit() {
    let mut session = Session::new();
    session.call("new_circuit", json!({"discard_changes": true}));
    let components: Vec<_> = (0..32)
        .map(|index| {
            json!({
                "kind": "input", "bits": 64, "initial": "0xffffffffffffffff",
                "at": [index * 200, 0], "label": format!("Bus {index}"),
            })
        })
        .collect();
    session.call("add_components", json!({"components": components}));
    session.call("set_simulation", json!({"running": false}));
    session.call("scope_configure", json!({"open": true, "depth": 2048}));
    session.call("step", json!({"count": 2048}));
    session.call("scope_control", json!({"frozen": true}));

    let folder = tempfile::tempdir().unwrap();
    let csv = folder.path().join("scope.csv");
    std::fs::write(&csv, b"previous export").unwrap();
    let saved = session.call("scope_read", json!({"format": "csv", "path": csv}));
    assert_eq!(saved["samples"], 2048);
    assert_eq!(saved["channels"].as_array().unwrap().len(), 32);
    let mut expected = Vec::new();
    session
        .editor
        .write_analysis_csv(crate::workbench::Analysis::Timing, &mut expected)
        .unwrap();
    assert_eq!(std::fs::read(&csv).unwrap(), expected);
    assert_eq!(saved["bytes"], expected.len());
    assert!(expected.len() > 256 * 1024);
    assert_eq!(
        session.error("scope_read", json!({"format": "csv"})),
        format!(
            "The export is {} bytes. Pass `path` to write it to a file.",
            expected.len()
        ),
    );

    let vcd = folder.path().join("scope.vcd");
    let inline = session.call("scope_read", json!({"format": "vcd"}));
    let filed = session.call("scope_read", json!({"format": "vcd", "path": vcd}));
    let contents = std::fs::read(&vcd).unwrap();
    assert_eq!(contents, inline["vcd"].as_str().unwrap().as_bytes());
    assert_eq!(filed["bytes"], contents.len());
}

#[test]
fn analog_scope_files_match_inline_csv_and_preserve_an_existing_file_on_error() {
    let mut session = Session::new();
    session.call(
        "open_example",
        json!({"id": "analog:rc", "discard_changes": true}),
    );
    session.call("set_simulation", json!({"running": false}));
    session.call("step", json!({"count": 200}));
    session.call("scope_control", json!({"frozen": true}));
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("scope.csv");
    let inline = session.call("scope_read", json!({"format": "csv"}));
    let saved = session.call("scope_read", json!({"format": "csv", "path": path}));
    let contents = std::fs::read(&path).unwrap();
    assert_eq!(contents, inline["csv"].as_str().unwrap().as_bytes());
    assert_eq!(saved["bytes"], contents.len());
    assert!(
        session
            .error("scope_read", json!({"format": "vcd", "path": path}))
            .contains("digital scope")
    );
    assert_eq!(std::fs::read(&path).unwrap(), contents);

    // An empty digital scope reaches the CSV writer, which refuses the capture.
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call("scope_configure", json!({"open": true}));
    assert!(
        session
            .error("scope_read", json!({"format": "csv", "path": path}))
            .contains("capture is empty")
    );
    assert_eq!(std::fs::read(&path).unwrap(), contents);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

#[test]
fn pin_selected_trigger_matches_the_recorded_channel() {
    let mut session = Session::new();
    session.half_adder();
    session.call("scope_configure", json!({"open": true}));
    let ready = session.call("scope_control", json!({
        "mode": "single", "source": {"component": 1, "pin": "Out"},
    }));
    assert_eq!(ready["trigger"]["channel"], 1);
    assert_eq!(ready["waiting_for_trigger"], true);
    session.error("scope_control", json!({"channel": 0, "source": {"component": 1}}));
    session.error("scope_control", json!({"source": [9999, 9999]}));
    assert_eq!(session.call("scope_control", json!({})), ready);
}
