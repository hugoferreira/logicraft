use super::Session;
use crate::runtime::{Command, Runtime};
use rstest::rstest;
use serde_json::{Value, json};
use std::sync::{Once, mpsc};
use std::time::Duration;

// The worker publishes its first frame, then waits in the normal repaint
// callback. Subsequent commands are queued against a real old frame.
fn stall_worker(session: &mut Session) -> mpsc::Sender<()> {
    let (first_frame, published) = mpsc::channel();
    let (resume, suspended) = mpsc::channel();
    let first = Once::new();
    *session.editor.session.runtime_mut() = Runtime::spawn(session.editor.circuit().clone(), false, move || {
        first.call_once(|| {
            let _ = first_frame.send(());
            let _ = suspended.recv();
        });
    });
    published.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(session.editor.settle());
    resume
}

#[rstest]
#[case("read_signals", json!({"components": [0]}))]
#[case("read_display", json!({"component": 0}))]
#[case("list_issues", json!({}))]
#[case("memory_read", json!({"component": 0}))]
#[case("cpu_trace", json!({}))]
fn simulation_reads_reject_a_stale_frame(#[case] name: &str, #[case] args: Value) {
    let mut session = Session::new();
    if name == "memory_read" {
        session.call("new_circuit", json!({}));
        session.call(
            "add_components",
            json!({"components": [{"kind": "rom", "at": [0, 0]}]}),
        );
    }
    let resume = stall_worker(&mut session);
    session.editor.session.send(Command::Run(false));

    let error = session.error(name, args);
    assert!(
        error.contains("current simulation frame"),
        "{name}: {error}"
    );
    resume.send(()).unwrap();
    let status = session.call("get_status", json!({}));
    assert_eq!(status["sample_current"], true);
    assert!(status["updates"].is_number());
}

#[test]
fn scope_export_refuses_a_stale_frame_before_touching_the_file() {
    let mut session = Session::new();
    session.call("scope_configure", json!({"open": true}));
    let resume = stall_worker(&mut session);
    session.editor.session.send(Command::Run(false));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("scope.csv");
    std::fs::write(&path, b"existing capture").unwrap();

    let error = session.error("scope_read", json!({"format": "csv", "path": path}));
    assert!(error.contains("current simulation frame"), "{error}");
    assert_eq!(std::fs::read(path).unwrap(), b"existing capture");
    resume.send(()).unwrap();
}

#[test]
fn input_acknowledgement_omits_the_old_value_and_recovers_after_the_command() {
    let mut session = Session::new();
    let resume = stall_worker(&mut session);
    let before = session.call("read_signals", json!({"components": [0]}));
    assert_eq!(before["components"][0]["value"]["value"], 1);
    let queued = session.call(
        "set_inputs",
        json!({"values": [{"component": 0, "value": 0}]}),
    );
    assert_eq!(queued["sample_current"], false);
    assert!(queued["set"][0]["value"].is_null(), "{queued}");
    resume.send(()).unwrap();

    let latest = session.call("read_signals", json!({"components": [0]}));
    assert_eq!(latest["components"][0]["value"]["value"], 0);
    assert!(session.editor.session.runtime().is_current(&session.editor.sample));
}

#[test]
fn status_reports_new_document_metadata_while_the_worker_is_still_updating() {
    let mut session = Session::new();
    let resume = stall_worker(&mut session);
    let pending = session.call("new_circuit", json!({"domain": "analog"}));
    assert_eq!(pending["domain"], "analog");
    assert_eq!(pending["components"], 0);
    assert_eq!(pending["sample_current"], false);
    for field in ["updates", "conflicts", "solver_error", "time_s"] {
        assert!(pending.get(field).is_none(), "{field}: {pending}");
    }
    resume.send(()).unwrap();
    let current = session.call("get_status", json!({}));
    assert_eq!(current["sample_current"], true);
    assert!(current["updates"].is_number());
    assert!(current["time_s"].is_number());
}

#[test]
fn a_queued_step_does_not_report_observations_from_an_earlier_frame() {
    let mut session = Session::new();
    let resume = stall_worker(&mut session);
    let pending = session.call("step", json!({"observe": {"components": [0]}}));
    assert_eq!(pending["steps"], 1);
    assert_eq!(pending["sample_current"], false);
    assert_eq!(pending["observation"], Value::Null);
    resume.send(()).unwrap();
    let latest = session.call("read_signals", json!({"components": [0]}));
    assert!(latest["updates"].is_number());
}
