use super::{Env, Session};
use crate::circuit::{Circuit, Kind, Node, Point};
use crate::format::CircuitDocument as _;
use crate::workbench::document::Action;
use serde_json::{Value, json};

#[test]
fn opening_an_embedded_copy_matches_the_inspector_and_respects_document_guards() {
    let mut person = Session::new();
    let mut agent = Session::new();
    let extract = |session: &mut Session| {
        session.half_adder();
        let block = session.call(
            "subcircuit",
            json!({"action": "extract", "components": [2, 3], "name": "Half adder"}),
        );
        block["index"].as_u64().unwrap()
    };
    let instance = extract(&mut person);
    assert_eq!(instance, extract(&mut agent));
    let parent = agent.editor.circuit().clone();
    let history = agent.editor.session.document().undo_len();
    let rejected = agent.error(
        "subcircuit",
        json!({"action": "open_document", "component": instance}),
    );
    assert!(rejected.contains("unsaved edits"), "{rejected}");
    assert_eq!(*agent.editor.circuit(), parent);
    assert_eq!(agent.editor.session.document().undo_len(), history);

    let opening =
        json!({"action": "open_document", "component": instance, "discard_changes": true});
    agent.call("set_view", json!({"open_subcircuit": instance}));
    let rejected = agent.error("subcircuit", opening.clone());
    assert!(rejected.contains("read-only"), "{rejected}");
    assert_eq!(agent.editor.active_tab(), 1);
    agent.call("set_view", json!({"tab": 0}));
    agent.call(
        "subcircuit",
        json!({"action": "edit", "component": instance}),
    );
    let draft = agent.editor.mcp_document();
    let rejected = agent.error("subcircuit", opening.clone());
    assert!(rejected.contains("Apply or cancel"), "{rejected}");
    assert_eq!(agent.editor.mcp_document(), draft);
    assert!(agent.editor.definition_tabs.active().is_some());
    agent.call("subcircuit", json!({"action": "cancel"}));
    assert_eq!(*agent.editor.circuit(), parent);

    let index = usize::try_from(instance).unwrap();
    person.editor.open_module_group(index, &person.ctx);
    assert_eq!(*person.editor.circuit(), parent);
    assert!(person.editor.definition_tabs.active().is_some());
    let inspector_copy = person.editor.innermost_editor();
    assert_eq!(inspector_copy.title, "Half adder copy");
    // The window may have a prompt or an import report for the previous document.
    agent.editor.pending = Some(Action::NewAnalog);
    agent.editor.import_report = Some(("Previous import", vec!["Old report".into()]));
    let env = Env {
        ctx: &agent.ctx,
        gpu: None,
        headless: false,
    };
    let result = agent.editor.mcp_call(&env, "subcircuit", &opening);
    assert_ne!(result["isError"], true, "{result}");
    let opened: Value =
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(opened["title"], parent.nodes[index].name());
    assert_eq!(opened["path"], Value::Null);
    assert_eq!(opened["unsaved_changes"], false);
    assert_eq!(opened["can_undo"], false);
    assert!(opened["notice"].as_str().unwrap().contains("Opened a copy"));
    assert_eq!(agent.editor.circuit(), inspector_copy.circuit());
    assert!(agent.editor.pending.is_none());
    assert!(agent.editor.import_report.is_none());
}

#[test]
fn opening_a_linked_subcircuit_reloads_the_file_and_preserves_the_parent_on_error() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Cell.logicraft");
    let mut definition = Circuit {
        nodes: vec![
            Node::new(Kind::Input, Point(0, 0), "Original input"),
            Node::new(Kind::Output, Point(160, 0), "Output"),
        ],
        ..Circuit::default()
    };
    definition.save(&path).unwrap();

    let mut agent = Session::new();
    let added = agent.call(
        "add_components",
        json!({"components": [
            {"kind": "subcircuit", "at": [800, 0], "file": path},
            {"kind": "subcircuit", "at": [1000, 0], "builtin": "7400"},
        ]}),
    );
    let parent = agent.editor.circuit().clone();
    let linked = added["added"][0]["index"].as_u64().unwrap();
    let builtin = added["added"][1]["index"].as_u64().unwrap();
    let rejected = agent.error(
        "subcircuit",
        json!({"action": "open_document", "component": builtin, "discard_changes": true}),
    );
    assert!(rejected.contains("built-in"), "{rejected}");
    assert_eq!(*agent.editor.circuit(), parent);

    let opening = json!({"action": "open_document", "component": linked, "discard_changes": true});
    std::fs::remove_file(&path).unwrap();
    agent.error("subcircuit", opening.clone());
    assert_eq!(*agent.editor.circuit(), parent);
    assert!(agent.editor.dirty());

    definition.nodes[0].label = "New input from disk".into();
    definition.save(&path).unwrap();
    let opened = agent.call("subcircuit", opening);
    assert_eq!(opened["title"], "Cell");
    assert_eq!(
        opened["path"],
        path.canonicalize().unwrap().display().to_string()
    );
    assert_eq!(agent.editor.circuit().nodes[0].label, "New input from disk");
    assert_eq!(opened["can_undo"], false);
    assert!(!agent.editor.dirty());
}

#[test]
fn define_embeds_and_places_a_native_document_as_one_edit() {
    let mut session = Session::new();
    session.half_adder();
    let document = session.call("get_circuit", json!({"document": true}))["document"].clone();
    session.call("new_circuit", json!({"discard_changes": true}));

    let command = json!({
        "action": "define", "name": "Half adder", "document": document, "at": [20, 40],
    });
    let result = session.call("subcircuit", command.clone());
    assert_eq!(result["ports"].as_array().unwrap().len(), 4);
    assert_eq!(result["instance"]["definition"], "Half adder");
    assert_eq!(result["instance"]["at"], json!([20, 40]));
    assert!(session.error("subcircuit", command).contains("already exists"));
    let saved = Circuit::from_json(&session.editor.mcp_document()).unwrap();
    assert!(saved.nodes[0].module_usable());
    session.call("undo", json!({}));
    assert!(session.editor.circuit().nodes.is_empty());
    assert!(session.editor.circuit().subcircuits.is_empty());
    session.call("redo", json!({}));
    assert!(session.editor.circuit().nodes[0].module_usable());
}

#[test]
fn define_rejects_unresolved_links_without_creating_an_edit() {
    let mut session = Session::new();
    session.call("new_circuit", json!({"discard_changes": true}));
    let error = session.error("subcircuit", json!({
        "action": "define", "name": "Broken",
        "document": {
            "format": crate::format::FORMAT, "version": crate::format::VERSION, "domain": "digital",
            "components": [{"kind": "subcircuit", "at": [0, 0], "file": "/missing.logicraft"}],
        },
    }));
    assert!(error.contains("self-contained"), "{error}");
    assert!(session.editor.circuit().subcircuits.is_empty());
    assert_eq!(session.editor.session.document().undo_len(), 0);
}
