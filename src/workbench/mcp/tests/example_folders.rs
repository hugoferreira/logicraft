use super::{Env, Session};
use crate::workbench::{Action, ExampleLibrary};
use logicraft_test_support::{EMPTY_DIGITAL_CIRCUIT, TestFiles};
use serde_json::{Value, json};
use std::path::Path;

const DIGITAL: &str = "digital-library";
const CIRCUIT_JS: &str = "circuitjs-library";

fn select(session: &mut Session, source: &str, path: &Path) -> Value {
    session.call(
        "set_example_folder",
        json!({"source": source, "path": path}),
    )
}

fn list(session: &mut Session, source: &str) -> Value {
    session.call("list_examples", json!({"source": source}))
}

#[test]
fn digital_folder_matches_the_window_and_open_requires_discard_consent() {
    let files = TestFiles::default();
    files.write(
        "examples/combinatorial/HalfAdder.dig",
        EMPTY_DIGITAL_CIRCUIT,
    );
    files.write("examples/74xx/hexCounter.dig", EMPTY_DIGITAL_CIRCUIT);
    let mut session = Session::new();
    let initial = session.editor.circuit().clone();
    let selected = select(&mut session, DIGITAL, files.path());
    assert_eq!(
        selected,
        json!({"source": DIGITAL, "folder": files.path(), "total": 2})
    );
    let window_catalog = session.editor.example_browser.catalog().unwrap();
    assert_eq!(window_catalog.entries[0].display_title, "Half adder");
    assert_eq!(*session.editor.circuit(), initial);
    assert_eq!(session.editor.session.document().undo_len(), 0);

    let results = session.call(
        "list_examples",
        json!({"source": DIGITAL, "query": "counter"}),
    );
    let examples = results["examples"].as_array().unwrap();
    assert_eq!(examples.len(), 1);
    assert_eq!(examples[0]["title"], "Three-digit hexadecimal counter");
    let id = &examples[0]["id"];
    session.call(
        "add_components",
        json!({"components": [{"kind": "input", "at": [500, 0]}]}),
    );
    assert!(
        session
            .error("open_example", json!({"id": id}))
            .contains("unsaved")
    );
    assert!(session.editor.dirty());
    let opened = session.call("open_example", json!({"id": id, "discard_changes": true}));
    assert_eq!(opened["title"], "Three-digit hexadecimal counter");
    assert_eq!(opened["domain"], "digital");
    assert_eq!(opened["unsaved_changes"], false);
    assert!(opened["path"].is_null());
    assert_eq!(session.editor.session.document().undo_len(), 0);
}

#[test]
fn circuitjs_selection_uses_the_importer_and_failed_choices_keep_the_catalog() {
    let files = TestFiles::default();
    files.write(
        "circuits/diac.txt",
        "$ 1 5.0E-6 10 50 5.0\n203 0 0 64 0 0 500 1e8 30 0.01\n",
    );
    files.write(
        "setuplist.txt",
        "+Demonstrations\ndiac.txt Diac demonstration\n-\n",
    );
    let mut session = Session::new();
    assert_eq!(
        select(&mut session, CIRCUIT_JS, &files.path().join("circuits"))["total"],
        1
    );
    let current = list(&mut session, CIRCUIT_JS);
    let entry = &current["examples"][0];
    assert_eq!(entry["title"], "Diac demonstration");
    assert_eq!(entry["category"], "Demonstrations");

    let invalid = TestFiles::default();
    invalid.write("circuits/broken.txt", "unreadable circuit data");
    for path in [
        Path::new("circuits"),
        &invalid.path().join("missing"),
        invalid.path(),
    ] {
        session.error(
            "set_example_folder",
            json!({"source": CIRCUIT_JS, "path": path}),
        );
        assert_eq!(list(&mut session, CIRCUIT_JS), current);
    }
    let opened = session.call("open_example", json!({"id": entry["id"]}));
    assert_eq!(opened["title"], "Diac demonstration");
    assert_eq!(opened["domain"], "analog");
    assert_eq!(opened["components"], 1);
    assert_eq!(opened["import_report"].as_array().unwrap().len(), 1);
}

#[test]
fn replacing_a_folder_rejects_stale_ids_and_preserves_the_other_library() {
    let files = TestFiles::default();
    files.write(
        "digital-one/combinatorial/HalfAdder.dig",
        EMPTY_DIGITAL_CIRCUIT,
    );
    files.write("digital-two/74xx/hexCounter.dig", EMPTY_DIGITAL_CIRCUIT);
    files.write(
        "circuits/ohms.txt",
        "$ 1 5.0E-6 10 50 5.0\nr 0 0 64 0 0 100\n",
    );
    let mut session = Session::new();
    select(&mut session, DIGITAL, &files.path().join("digital-one"));
    select(&mut session, CIRCUIT_JS, files.path());
    let other_library = list(&mut session, CIRCUIT_JS);
    let old_id = list(&mut session, DIGITAL)["examples"][0]["id"].clone();
    assert_eq!(old_id, "digital-library:0");
    // Use the window's folder-choice operation to change the catalog underneath MCP.
    session
        .editor
        .example_browser
        .choose_folder(&files.path().join("digital-two"))
        .unwrap();
    assert_eq!(list(&mut session, CIRCUIT_JS), other_library);
    let initial = session.editor.circuit().clone();
    let error = session.error("open_example", json!({"id": old_id}));
    assert!(error.contains("library has changed"), "{error}");
    assert_eq!(*session.editor.circuit(), initial);
    let entry = &list(&mut session, DIGITAL)["examples"][0];
    assert_ne!(entry["id"], old_id);
    assert_eq!(
        session.call("open_example", json!({"id": entry["id"]}))["title"],
        entry["title"]
    );
}

#[test]
fn switching_folders_during_save_confirmation_does_not_replace_the_document() {
    let files = TestFiles::default();
    files.write("one/combinatorial/HalfAdder.dig", EMPTY_DIGITAL_CIRCUIT);
    files.write("two/74xx/hexCounter.dig", EMPTY_DIGITAL_CIRCUIT);
    let mut session = Session::new();
    select(&mut session, DIGITAL, &files.path().join("one"));
    session.call(
        "add_components",
        json!({"components": [{"kind": "input", "at": [500, 0]}]}),
    );
    let dirty_circuit = session.editor.circuit().clone();
    session.editor.action(
        Action::InstalledExample {
            library: ExampleLibrary::Digital,
            index: 0,
            revision: session.editor.example_browser.revision(),
        },
        &session.ctx,
    );
    let env = Env {
        ctx: &session.ctx,
        gpu: None,
        headless: false,
    };
    let reply = session.editor.mcp_call(
        &env,
        "set_example_folder",
        &json!({
            "source": DIGITAL, "path": files.path().join("two"),
        }),
    );
    assert_ne!(reply["isError"], true, "{reply}");

    let pending = session
        .editor
        .pending
        .take()
        .expect("save confirmation still refers to the example selected in the window");
    session.editor.perform(pending, &session.ctx);
    assert_eq!(*session.editor.circuit(), dirty_circuit);
    assert!(session.editor.dirty());
    assert_eq!(session.editor.session.document().undo_len(), 1);
    assert!(
        session
            .editor
            .notice
            .as_deref()
            .unwrap()
            .contains("library has changed")
    );
}
