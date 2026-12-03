use super::Session;
use crate::circuit::{Point, Wire};
use crate::format::MAX_COORDINATE;
use crate::workbench::canvas::region::CLIPBOARD_PREFIX;
use eframe::egui::{self, Event, OutputCommand};
use serde_json::{Value, json};

fn draw_clipboard_event(session: &mut Session, event: Event) -> egui::FullOutput {
    let ctx = session.ctx.clone();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1260.0, 800.0),
            )),
            events: vec![Event::PointerGone, event],
            ..Default::default()
        },
        |ui| session.editor.draw(ui),
    );
    output.textures_delta.clear();
    output
}

#[test]
fn clipboard_copy_and_paste_match_window_events_across_circuits() {
    let mut source = Session::new();
    source.half_adder();
    let nodes: Vec<_> = (0..source.editor.circuit().nodes.len()).collect();
    let wires: Vec<_> = (0..source.editor.circuit().wires.len()).collect();
    source.call(
        "set_view",
        json!({"select": {"components": nodes, "wires": wires}}),
    );
    let original = source.editor.circuit().clone();
    let history = source.editor.session.document().undo_len();
    let copy = source.call("clipboard", json!({"action": "copy"}));
    let fragment = copy["fragment"].as_str().unwrap();
    assert_eq!(*source.editor.circuit(), original);
    assert_eq!(source.editor.session.document().undo_len(), history);
    let window_copy = draw_clipboard_event(&mut source, Event::Copy)
        .platform_output
        .commands
        .into_iter()
        .find_map(|command| match command {
            OutputCommand::CopyText(text) => Some(text),
            _ => None,
        })
        .expect("window copy");
    assert_eq!(fragment, window_copy);

    let cut = source.call(
        "clipboard",
        json!({"action": "cut", "components": nodes, "wires": wires}),
    );
    assert_eq!(cut, copy);
    assert!(source.editor.circuit().nodes.is_empty());
    assert!(source.editor.circuit().wires.is_empty());
    assert_eq!(source.editor.session.document().undo_len(), history + 1);
    source.call("undo", json!({}));
    assert_eq!(*source.editor.circuit(), original);
    source.call("redo", json!({}));
    assert!(source.editor.circuit().nodes.is_empty());

    let mut agent = Session::new();
    let mut person = Session::new();
    for destination in [&mut agent, &mut person] {
        destination.call("new_circuit", json!({"discard_changes": true}));
        destination.call(
            "add_components",
            json!({"components":[{"kind":"input","label":"Existing","at":[0,400]}]}),
        );
    }
    let before = agent.editor.circuit().clone();
    let pasted = agent.call(
        "clipboard",
        json!({"action": "paste", "fragment": fragment}),
    );
    draw_clipboard_event(&mut person, Event::Paste(window_copy));
    assert_eq!(agent.editor.circuit(), person.editor.circuit());
    assert_eq!(agent.editor.session.document().undo_len(), 2);
    assert_eq!(pasted["components"], json!([1, 2, 3, 4, 5, 6]));
    assert_eq!(agent.editor.circuit().nodes[1].pos, Point(20, 20));
    assert_eq!(agent.editor.circuit().nodes[0], before.nodes[0]);
    let table = agent.call("truth_table", json!({}));
    assert_eq!(table["outputs"], json!(["SUM", "CARRY"]));
    assert_eq!(
        table["rows"].as_array().unwrap().last().unwrap()[1],
        json!(["0", "1"])
    );
    agent.call("undo", json!({}));
    assert_eq!(*agent.editor.circuit(), before);
    agent.call("redo", json!({}));
    assert_eq!(agent.editor.circuit(), person.editor.circuit());
}

#[test]
fn clipboard_paste_selects_new_wires_after_existing_wires_split() {
    let mut source = Session::new();
    let mut destination = Session::new();
    for session in [&mut source, &mut destination] {
        session.call("new_circuit", json!({"discard_changes": true}));
    }
    source.call("add_wires", json!({"paths": [[[0,0],[0,40]]]}));
    let copy = source.call("clipboard", json!({"action":"copy","wires":[0]}));
    destination.call("add_wires", json!({"paths": [[[0,20],[100,20]]]}));
    let pasted = destination.call(
        "clipboard",
        json!({"action":"paste","fragment":copy["fragment"],"at":[20,40]}),
    );

    assert_eq!(
        destination.editor.circuit().wires,
        [
            Wire(Point(0, 20), Point(20, 20)),
            Wire(Point(20, 20), Point(100, 20)),
            Wire(Point(20, 20), Point(20, 60)),
        ]
    );
    assert_eq!(pasted["wires"], json!([2]));
    let cut = destination.call("clipboard", json!({"action":"cut"}));
    assert!(
        cut["fragment"]
            .as_str()
            .unwrap()
            .starts_with(CLIPBOARD_PREFIX)
    );
    assert_eq!(destination.editor.circuit().wires.len(), 2);
    assert!(
        destination
            .editor
            .circuit()
            .wires
            .iter()
            .all(|wire| wire.0.1 == 20 && wire.1.1 == 20)
    );
}

#[test]
fn clipboard_paste_embeds_a_file_subcircuit_and_survives_save_and_reopen() {
    let mut definition = Session::new();
    definition.half_adder();
    let source_files = tempfile::tempdir().unwrap();
    let source_path = source_files.path().join("half-adder.logicraft");
    definition.call("save_circuit", json!({"path":source_path}));

    let mut source = Session::new();
    source.call("new_circuit", json!({"discard_changes":true}));
    source.call(
        "add_components",
        json!({"components":[{"kind":"subcircuit","at":[0,0],"file":source_path}]}),
    );
    assert!(
        !source.editor.circuit().nodes[0]
            .module
            .as_ref()
            .unwrap()
            .embedded
    );
    let copied = source.call("clipboard", json!({"action":"copy","components":[0]}));
    source_files.close().unwrap();

    let mut destination = Session::new();
    destination.call("new_circuit", json!({"discard_changes":true}));
    destination.call(
        "clipboard",
        json!({"action":"paste","fragment":copied["fragment"]}),
    );
    let module = destination.editor.circuit().nodes[0].module.as_ref().unwrap();
    assert!(module.embedded);
    assert_eq!(module.ports.len(), 4);
    assert_eq!(module.circuit.wires, definition.editor.circuit().wires);
    let output_files = tempfile::tempdir().unwrap();
    let output_path = output_files.path().join("pasted.logicraft");
    destination.call("save_circuit", json!({"path":output_path}));
    let mut reopened = Session::new();
    reopened.call("open_circuit", json!({"path":output_path}));
    assert!(reopened.editor.circuit().nodes[0].module_usable());
    assert_eq!(
        reopened.editor.circuit().nodes[0]
            .module
            .as_ref()
            .unwrap()
            .circuit
            .wires,
        definition.editor.circuit().wires
    );

    destination.call("set_view", json!({"open_subcircuit":0}));
    let selected = destination.call("clipboard", json!({"action":"copy","components":[0]}));
    let document = selected["fragment"]
        .as_str()
        .unwrap()
        .strip_prefix(CLIPBOARD_PREFIX)
        .unwrap();
    let document: Value = serde_json::from_str(document).unwrap();
    assert_eq!(document["components"][0]["kind"], "input");
    assert!(
        destination
            .error("clipboard", json!({"action":"cut","components":[0]}))
            .contains("read-only")
    );
    assert!(
        destination
            .error(
                "clipboard",
                json!({"action":"paste","fragment":copied["fragment"]})
            )
            .contains("read-only")
    );
}

#[test]
fn clipboard_rejects_invalid_pastes_without_changing_the_destination() {
    let mut analog = Session::new();
    analog.call(
        "open_example",
        json!({"id":"analog:rc","discard_changes":true}),
    );
    let nodes: Vec<_> = (0..analog.editor.circuit().nodes.len()).collect();
    let wires: Vec<_> = (0..analog.editor.circuit().wires.len()).collect();
    let copy = analog.call(
        "clipboard",
        json!({"action":"copy","components":nodes,"wires":wires}),
    );

    let mut destination = Session::new();
    let before = destination.editor.circuit().clone();
    let history = destination.editor.session.document().undo_len();
    let out_of_bounds = format!(
        "{CLIPBOARD_PREFIX}{}",
        json!({
            "format": "logicraft", "version": 4, "domain": "digital",
            "wires": [[MAX_COORDINATE - 20, 0, MAX_COORDINATE, 0]]
        })
    );
    for (fragment, reason) in [
        ("text from another program", "Logicraft clipboard"),
        ("Logicraft selection\n{broken", "Could not paste"),
        (copy["fragment"].as_str().unwrap(), "same type"),
        (&out_of_bounds, "coordinate range"),
    ] {
        let error = destination.error("clipboard", json!({"action":"paste","fragment":fragment}));
        assert!(error.contains(reason), "{error}");
        assert_eq!(*destination.editor.circuit(), before);
        assert_eq!(destination.editor.session.document().undo_len(), history);
    }
    destination.call(
        "new_circuit",
        json!({"domain":"analog","discard_changes":true}),
    );
    destination.call(
        "clipboard",
        json!({"action":"paste","fragment":copy["fragment"]}),
    );
    assert_eq!(
        destination.editor.circuit().nodes.len(),
        analog.editor.circuit().nodes.len()
    );
    assert_eq!(
        destination.editor.circuit().wires.len(),
        analog.editor.circuit().wires.len()
    );
}
