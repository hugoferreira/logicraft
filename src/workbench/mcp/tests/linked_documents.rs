use super::Session;
use logicraft_test_support::TestFiles;
use serde_json::{Value, json};

fn digital(components: Value) -> Value {
    json!({"format": "logicraft", "version": 4, "domain": "digital", "components": components})
}

fn block(output: &str) -> Value {
    digital(json!([
        {"kind": "input", "at": [0, 0], "label": "A"},
        {"kind": "output", "at": [200, 0], "label": output}
    ]))
}

#[test]
fn replacing_an_exported_document_keeps_links_with_the_same_basename_distinct() {
    let files = TestFiles::default();
    let first = files.write("one/Block.logicraft", block("One").to_string());
    let second = files.write("two/Block.logicraft", block("Two").to_string());
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "subcircuit", "at": [0, 0], "file": first},
            {"kind": "subcircuit", "at": [200, 0], "file": second}
        ]}),
    );
    let history = session.editor.session.document().undo_len();
    let document = session.call("get_circuit", json!({"document": true}));
    assert_eq!(document["document"], session.editor.mcp_document());
    session.call("replace_circuit", json!({"document": document["document"]}));
    let links = &session.editor.circuit().nodes;
    assert_eq!(
        links[0].module.as_ref().unwrap().path,
        first.canonicalize().unwrap()
    );
    assert_eq!(
        links[1].module.as_ref().unwrap().path,
        second.canonicalize().unwrap()
    );
    assert_eq!(session.editor.session.document().undo_len(), history);

    let mut destination = Session::new();
    let reply = destination.call("replace_circuit", json!({"document": document["document"]}));
    assert_eq!(reply["unsupported_parts"], 0);
    assert_eq!(destination.editor.circuit(), session.editor.circuit());
    let components = destination.call("get_circuit", json!({}));
    assert_eq!(
        components["components"][0]["file"],
        json!(first.canonicalize().unwrap())
    );
    assert_eq!(
        components["components"][1]["file"],
        json!(second.canonicalize().unwrap())
    );
}

#[test]
fn new_relative_links_resolve_from_the_saved_document_and_undo_as_one_edit() {
    let files = TestFiles::default();
    let leaf = files.write("parts/Leaf.logicraft", block("Y").to_string());
    files.write(
        "parts/Middle.logicraft",
        digital(json!([
            {"kind": "subcircuit", "at": [0, 0], "file": "Leaf.logicraft"},
            {"kind": "input", "at": [0, 100], "label": "A"}
        ]))
        .to_string(),
    );
    let root = files.write("Root.logicraft", digital(json!([])).to_string());
    let mut session = Session::new();
    session.call("open_circuit", json!({"path": root}));
    let before = session.editor.circuit().clone();

    let replacement = digital(json!([
        {"kind": "subcircuit", "at": [0, 0], "file": "parts/Middle.logicraft"},
    ]));
    let reply = session.call("replace_circuit", json!({"document": replacement}));
    assert_eq!(reply["unsupported_parts"], 0);
    let module = session.editor.circuit().nodes[0].module.as_ref().unwrap();
    let leaf_module = module.circuit.nodes[0].module.as_ref().unwrap();
    assert_eq!(leaf_module.path, leaf.canonicalize().unwrap());
    assert_eq!(session.editor.path.as_deref(), Some(root.as_path()));
    assert_eq!(session.editor.session.document().undo_len(), 1);
    session.call("undo", json!({}));
    assert_eq!(*session.editor.circuit(), before);
    assert_eq!(
        std::fs::read_to_string(root).unwrap(),
        digital(json!([])).to_string()
    );
}

#[test]
fn an_already_loaded_link_survives_a_missing_file_and_a_unique_legacy_name() {
    let files = TestFiles::default();
    let file = files.write("parts/Block.logicraft", block("Y").to_string());
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "subcircuit", "at": [0, 0], "file": file}
        ]}),
    );
    let before = session.editor.circuit().clone();
    let document = session.editor.mcp_document();
    std::fs::remove_file(file).unwrap();
    let legacy = digital(json!([
        {"kind": "subcircuit", "at": [0, 0], "file": "Block.logicraft"}
    ]));
    for document in [json!(document), legacy] {
        assert_eq!(
            session.call("replace_circuit", json!({"document": document}))["unsupported_parts"],
            0
        );
        assert_eq!(*session.editor.circuit(), before);
    }
    assert_eq!(session.editor.session.document().undo_len(), 1);
}

#[test]
fn ambiguous_legacy_names_never_reuse_the_wrong_link() {
    let files = TestFiles::default();
    let first = files.write("one/Block.logicraft", block("One").to_string());
    let second = files.write("two/Block.logicraft", block("Two").to_string());
    let mut session = Session::new();
    session.call("new_circuit", json!({}));
    session.call(
        "add_components",
        json!({"components": [
            {"kind": "subcircuit", "at": [0, 0], "file": first},
            {"kind": "subcircuit", "at": [200, 0], "file": second}
        ]}),
    );
    let before = session.editor.circuit().clone();
    let legacy = digital(json!([
        {"kind": "subcircuit", "at": [0, 0], "file": "Block.logicraft"}
    ]));
    let result = session.call("replace_circuit", json!({"document": legacy}));
    assert_eq!(result["unsupported_parts"], 1);
    assert!(session.editor.circuit().nodes[0].module.is_none());
    assert!(
        session.editor.circuit().nodes[0]
            .module_error
            .as_deref()
            .unwrap()
            .contains("ambiguous")
    );
    session.call("undo", json!({}));
    assert_eq!(*session.editor.circuit(), before);
}

#[test]
fn missing_and_cyclic_links_are_reported_without_attaching_a_definition() {
    let files = TestFiles::default();
    let root = files.write("Root.logicraft", digital(json!([])).to_string());
    let mut session = Session::new();
    session.call("open_circuit", json!({"path": root}));
    let replacement = digital(json!([
        {"kind": "subcircuit", "at": [0, 0], "file": "Root.logicraft"},
        {"kind": "subcircuit", "at": [200, 0], "file": "Missing.logicraft"}
    ]));
    let result = session.call("replace_circuit", json!({"document": replacement}));
    assert_eq!(result["unsupported_parts"], 2);
    let nodes = &session.editor.circuit().nodes;
    assert!(
        nodes[0]
            .module_error
            .as_deref()
            .unwrap()
            .contains("refers back to itself")
    );
    assert!(
        nodes[1]
            .module_error
            .as_deref()
            .unwrap()
            .contains("Missing.logicraft")
    );
    assert!(nodes.iter().all(|node| node.module.is_none()));
}
