use super::{Env, INSTRUCTIONS, definitions};
use crate::circuit::Signal;
use crate::workbench::Workbench;
use eframe::egui::Context;
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use solidcraft_mcp_server::check_arguments;

mod atomic_move;
mod diagram_commands;
mod wiring;
mod clipboard;
mod scoped_keyboard;
mod subcircuit_documents;
mod coverage;
mod scope_validation;
mod example_folders;
mod model_curves;
mod instance_clocks;
mod equivalence;
mod truth_tables;
mod keyboard_input;
mod linked_documents;
mod navigation;
mod current_samples;
mod properties;
mod remembered_inputs;
mod scope_control;
mod speaker_audio;
mod scope_view;
mod scoped_tones;
mod scoped_inputs;
mod scoped_toggles;
mod scoped_buttons;
mod subcircuit_signals;
mod view_options;

struct Session {
    ctx: Context,
    editor: Workbench,
}

impl Session {
    fn new() -> Self {
        let ctx = Context::default();
        let editor = Workbench::new(&ctx, None, None);
        Self { ctx, editor }
    }

    /// Runs a tool without the schema check that `tools/call` makes first.
    fn unchecked(&mut self, name: &str, args: &Value) -> Value {
        let env = Env {
            ctx: &self.ctx,
            gpu: None,
            headless: true,
        };
        self.editor.mcp_call(&env, name, args)
    }

    /// Draws one frame of the window, as the interface thread would next.
    fn draw(&mut self) {
        let size = eframe::egui::vec2(1260.0, 800.0);
        let mut output = self.ctx.run_ui(
            eframe::egui::RawInput {
                screen_rect: Some(eframe::egui::Rect::from_min_size(
                    eframe::egui::Pos2::ZERO,
                    size,
                )),
                ..Default::default()
            },
            |ui| self.editor.draw(ui),
        );
        output.textures_delta.clear();
    }

    fn raw(&mut self, name: &str, args: Value) -> Value {
        check_arguments(&definitions(), name, &args).expect("arguments match the listed schema");
        let env = Env {
            ctx: &self.ctx,
            gpu: None,
            headless: true,
        };
        self.editor.mcp_call(&env, name, &args)
    }

    /// The reply of a call that succeeds.
    fn call(&mut self, name: &str, args: Value) -> Value {
        let result = self.raw(name, args);
        let text = result["content"][0]["text"].as_str().unwrap();
        assert_ne!(result["isError"], true, "{name} failed: {text}");
        serde_json::from_str(text).unwrap()
    }

    /// The message of a call that fails.
    fn error(&mut self, name: &str, args: Value) -> String {
        let result = self.raw(name, args);
        assert_eq!(result["isError"], true, "{name} succeeded: {result}");
        result["content"][0]["text"].as_str().unwrap().to_owned()
    }

    /// An empty digital circuit holding a half adder built through the tools.
    fn half_adder(&mut self) {
        self.call("new_circuit", json!({"discard_changes": true}));
        self.call(
            "add_components",
            json!({"components": [
                {"kind": "input", "at": [0, 0], "label": "A"},
                {"kind": "input", "at": [0, 160], "label": "B"},
                {"kind": "xor", "at": [200, 0]},
                {"kind": "and", "at": [200, 120]},
                {"kind": "output", "at": [380, 20], "label": "SUM"},
                {"kind": "output", "at": [380, 140], "label": "CARRY"},
            ]}),
        );
        self.call(
            "connect",
            json!({"links": [
                {"from": {"component": 0}, "to": {"component": 2, "pin": 0}},
                {"from": {"component": 0}, "to": {"component": 3, "pin": 0}, "via": [[60, 0], [60, 120]]},
                {"from": {"component": 1}, "to": {"component": 3, "pin": 1}, "via": [[120, 160]]},
                {"from": {"component": 1}, "to": {"component": 2, "pin": 1}, "via": [[120, 160], [120, 40]]},
                {"from": {"component": 2, "pin": 2}, "to": {"component": 4}},
                {"from": {"component": 3, "pin": 2}, "to": {"component": 5}},
            ]}),
        );
    }
}

#[fixture]
fn session() -> Session {
    Session::new()
}

#[test]
fn live_ram_write_targets_only_the_active_nested_instance() {
    use crate::circuit::{Circuit, Kind, Node, Point};
    use crate::subcircuit::{self, Module};
    use std::sync::Arc;

    let define = |name: &str, mut nodes: Vec<Node>| {
        nodes.push(Node::new(Kind::Input, Point(0, 0), "A"));
        let circuit = Circuit {
            nodes,
            ..Circuit::default()
        };
        Arc::new(Module::from_circuit(name.into(), circuit).unwrap())
    };
    let mut ram = Node::new(Kind::Sram, Point(200, 0), "RAM");
    ram.bits = 8;
    ram.address_bits = 4;
    let leaf = define(
        "Leaf",
        vec![ram, Node::new(Kind::Rom, Point(200, 200), "ROM")],
    );
    let outer = define("Outer", vec![subcircuit::component(leaf, Point(200, 0))]);
    let circuit = Circuit {
        nodes: vec![
            subcircuit::component(outer.clone(), Point(200, 0)),
            subcircuit::component(outer, Point(200, 400)),
        ],
        ..Circuit::default()
    };
    let mut session = Session::new();
    session.editor.load(circuit, "Two nested instances".into(), None);
    session.call("set_simulation", json!({"running": false}));
    let original = session.editor.mcp_document();
    let open = |session: &mut Session, instance| {
        session.call("set_view", json!({"tab": 0, "open_subcircuit": instance}));
        session.call("set_view", json!({"open_subcircuit": 0}));
    };
    let read = |session: &mut Session, expected| {
        let memory = session.call("memory_read", json!({"component": 0, "start": 5, "count": 1}));
        assert_eq!(memory["words"], json!([expected]));
    };

    open(&mut session, 0);
    read(&mut session, "00");
    let write = session.call(
        "memory_write",
        json!({"component": 0, "start": 5, "words": ["A5"]}),
    );
    assert_eq!(write["words_written"], 1);
    read(&mut session, "A5");
    assert!(
        session
            .error("memory_write", json!({"component": 0, "start": 5, "words": ["1FF"]}))
            .contains("too wide")
    );
    read(&mut session, "A5");

    open(&mut session, 1);
    read(&mut session, "00");
    assert!(
        session
            .error("memory_write", json!({"component": 0, "words": ["B7"], "startup": true}))
            .contains("read-only")
    );
    assert!(
        session
            .error("memory_write", json!({"component": 1, "words": ["C4"]}))
            .contains("read-only")
    );
    read(&mut session, "00");
    open(&mut session, 0);
    read(&mut session, "A5");

    session.call("set_view", json!({"tab": 0}));
    assert_eq!(session.editor.mcp_document(), original);
    assert!(!session.editor.dirty());
    assert!(!session.editor.session.document().can_undo());
    session.call("set_simulation", json!({"restart": true}));
    open(&mut session, 0);
    read(&mut session, "00");
}

#[test]
fn subcircuit_tools_share_extraction_definition_edits_and_undo() {
    let mut session = Session::new();
    session.half_adder();
    let original = session.editor.mcp_document();
    let preview = session.call(
        "subcircuit",
        json!({"action":"extract","components":[2,3],"preview":true}),
    );
    let ports = preview["ports"].as_array().unwrap();
    assert_eq!(ports.len(), 4);
    for (direction, count) in [("input", 2), ("output", 2)] {
        assert_eq!(
            ports
                .iter()
                .filter(|port| port["direction"] == direction)
                .count(),
            count
        );
    }
    let undo_len = session.editor.session.document().undo_len();
    let error = session.error(
        "subcircuit",
        json!({"action": "extract", "components": [2, 3], "port_names": ["A", " A ", "C", "D"]}),
    );
    assert!(error.contains("need distinct labels"), "{error}");
    assert_eq!(session.editor.session.document().undo_len(), undo_len);
    assert_eq!(session.editor.mcp_document(), original);
    let block = session.call(
        "subcircuit",
        json!({"action":"extract","components":[2,3],"name":"Half adder"}),
    );
    let instance = block["index"].as_u64().unwrap();
    let placed = session.call(
        "add_components",
        json!({"components":[{"kind":"subcircuit","definition":"Half adder","at":[480,400]}]}),
    );
    assert!(placed["added"].as_array().is_some());
    let before_edit = session.editor.mcp_document();
    session.call("subcircuit", json!({"action":"edit","component":instance}));
    session.draw();
    let draft: Value = serde_json::from_str(&session.editor.mcp_document()).unwrap();
    let port = draft["components"]
        .as_array()
        .unwrap()
        .iter()
        .position(|node| node["kind"] == "output" && node["portId"].is_number())
        .unwrap();
    session.call(
        "update_component",
        json!({"component":port,"set":{"label":"SUM renamed"}}),
    );
    session.call("subcircuit", json!({"action":"apply"}));
    assert!(session.editor.mcp_document().contains("SUM renamed"));
    session.call("undo", json!({}));
    assert_eq!(session.editor.mcp_document(), before_edit);
    let placements: Vec<_> = session
        .editor
        .circuit()
        .nodes
        .iter()
        .enumerate()
        .filter_map(|(index, node)| node.module.is_some().then_some(index))
        .collect();
    session.call("remove_items", json!({"components":placements}));
    let saved = session.editor.mcp_document();
    assert!(saved.contains("\"version\": 4"));
    session.call("replace_circuit", json!({"document":saved}));
    let library = session.call("subcircuit", json!({}));
    assert_eq!(library["definitions"][0]["definition"], "Half adder");
    session.call(
        "subcircuit",
        json!({"action":"edit","definition":"Half adder"}),
    );
    session.call("subcircuit", json!({"action":"cancel"}));
    session.call(
        "add_components",
        json!({"components":[{"kind":"subcircuit","definition":"Half adder","at":[480,400]}]}),
    );
}

#[rstest]
fn every_listed_tool_runs_and_the_instructions_name_listed_tools(mut session: Session) {
    let tools = definitions();
    let names: Vec<&str> = tools
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len());
    for name in &names {
        let env = Env {
            ctx: &session.ctx,
            gpu: None,
            headless: true,
        };
        let result = session.editor.mcp_call(&env, name, &json!({}));
        let text = result["content"][0]["text"].as_str().unwrap_or_default();
        assert!(
            !text.starts_with("unknown tool"),
            "{name} is listed without an implementation"
        );
    }
    let quoted = INSTRUCTIONS
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|word| word.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
        .filter(|word| word.contains('_') || names.contains(word));
    for word in quoted {
        assert!(
            names.contains(&word) || ["discard_changes"].contains(&word),
            "the instructions name `{word}`, which is not a tool"
        );
    }
}

#[rstest]
fn a_circuit_built_through_the_tools_simulates_and_undoes_step_by_step(mut session: Session) {
    session.half_adder();
    let table = session.call("truth_table", json!({}));
    assert_eq!(table["inputs"], json!(["A", "B"]));
    assert_eq!(table["outputs"], json!(["SUM", "CARRY"]));
    let rows: Vec<String> = table["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            format!("{}{}>{}{}", row[0][0], row[0][1], row[1][0], row[1][1]).replace('"', "")
        })
        .collect();
    assert_eq!(rows, ["00>00", "01>10", "10>10", "11>01"]);

    session.call(
        "set_inputs",
        json!({"values": [{"component": 0, "value": 1}, {"component": 1, "value": "0x1"}]}),
    );
    let signals = session.call("read_signals", json!({"components": [4, 5]}));
    assert_eq!(signals["components"][0]["value"]["value"], 0);
    assert_eq!(signals["components"][1]["value"]["value"], 1);
    assert_eq!(session.call("list_issues", json!({}))["count"], 0);

    // Placing and wiring were one edit each.
    let undone = session.call("undo", json!({"steps": 5}));
    assert_eq!(undone["steps"], 2);
    assert_eq!(undone["components"], 0);
    let redone = session.call("redo", json!({"steps": 2}));
    assert_eq!(redone["components"], 6);
    assert_eq!(session.editor.signal(5), Signal::Bits(0, 1));
}

#[rstest]
fn properties_use_the_native_names_and_report_the_codecs_errors(mut session: Session) {
    session.half_adder();
    let wide = session.call(
        "update_component",
        json!({"component": 2, "set": {"inputs": 3, "label": "parity"}}),
    );
    assert_eq!(wide["inputs"], 3);
    assert_eq!(wide["pins"].as_array().unwrap().len(), 4);
    let narrow = session.call(
        "update_component",
        json!({"component": 2, "set": {"inputs": null}}),
    );
    assert!(narrow.get("inputs").is_none());
    assert_eq!(narrow["label"], "parity");

    let unknown = session.error(
        "update_component",
        json!({"component": 2, "set": {"colour": "red"}}),
    );
    assert!(unknown.contains("colour"), "{unknown}");
    // The codec reads the component alone and must not report its position there.
    assert!(!unknown.contains("component 1"), "{unknown}");
    assert!(unknown.contains("describe_component"), "{unknown}");

    // A live value differs from the stored one until `initial` is set.
    let live = session.call(
        "set_inputs",
        json!({"values": [{"component": 1, "value": 1}]}),
    );
    assert!(live["note"].as_str().unwrap().contains("initial"));
    session.call(
        "update_component",
        json!({"component": 1, "set": {"initial": 1}}),
    );
    let stored = session.call(
        "set_inputs",
        json!({"values": [{"component": 1, "value": 1}]}),
    );
    assert!(stored.get("note").is_none(), "{stored}");
    assert!(
        session
            .error(
                "add_components",
                json!({"components": [{"kind": "flux", "at": [0, 0]}]})
            )
            .contains("flux")
    );
    assert!(
        session
            .error("describe_component", json!({"kind": "dFlipFlop"}))
            .contains("list_components")
    );
    let described = session.call("describe_component", json!({"kind": "clock"}));
    assert_eq!(described["frequency"], 1);
    assert_eq!(described["pins"][0]["direction"], "output");
}

#[rstest]
fn moved_parts_stay_wired_and_pin_names_resolve(mut session: Session) {
    session.half_adder();
    session.call(
        "set_inputs",
        json!({"values": [{"component": 0, "value": 1}]}),
    );
    session.call("move_items", json!({"components": [4], "dx": 80, "dy": 40}));
    let sum = session.call("read_signals", json!({"components": [4]}));
    assert_eq!(sum["components"][0]["value"]["value"], 1);

    let chip = session.call(
        "add_components",
        json!({"components": [{"kind": "subcircuit", "at": [0, 400], "builtin": "7400"}]}),
    );
    let pins = chip["added"][0]["pins"].as_array().unwrap();
    assert_eq!(pins.len(), 14);
    let name = pins[0]["name"].as_str().unwrap().to_owned();
    let probe = session.call(
        "read_signals",
        json!({"points": [{"component": 6, "pin": name}]}),
    );
    assert_eq!(probe["points"][0]["at"], pins[0]["at"]);
    assert!(
        session
            .error(
                "connect",
                json!({"links": [{"from": {"component": 6, "pin": "nope"}, "to": [0, 0]}]})
            )
            .contains("its pins are")
    );
}

#[rstest]
fn unsaved_edits_are_kept_until_the_caller_discards_or_saves_them(mut session: Session) {
    session.half_adder();
    assert!(session.error("new_circuit", json!({})).contains("unsaved"));
    assert!(session.error("save_circuit", json!({})).contains("path"));

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("adder");
    let saved = session.call("save_circuit", json!({"path": path}));
    assert!(
        saved["saved"]
            .as_str()
            .unwrap()
            .ends_with("adder.logicraft")
    );
    assert_eq!(
        session.call("get_status", json!({}))["unsaved_changes"],
        false
    );

    session.call("new_circuit", json!({"domain": "analog"}));
    assert_eq!(session.call("get_status", json!({}))["domain"], "analog");
    let opened = session.call("open_circuit", json!({"path": saved["saved"]}));
    assert_eq!(opened["components"], 6);
    assert_eq!(opened["format"], "Logicraft");
    let circuit = session.call("get_circuit", json!({"components": [4]}));
    assert_eq!(circuit["components"][0]["label"], "SUM");
    assert_eq!(
        circuit["wires"].as_array().unwrap().len(),
        session.editor.circuit().wires.len()
    );
}

#[rstest]
#[case::clock("clock", false)]
#[case::input("input", false)]
#[case::saved_dip("dipSwitch", true)]
#[case::bus_keypad("digitKeypad", true)]
#[case::analog_toggle("analog.switch", false)]
fn press_rejects_hold_and_release_on_click_controls(
    mut session: Session,
    #[case] kind: &str,
    #[case] needs_bit: bool,
) {
    let domain = if kind.starts_with("analog.") {
        "analog"
    } else {
        "digital"
    };
    session.call(
        "new_circuit",
        json!({"domain":domain,"discard_changes":true}),
    );
    session.call("set_simulation", json!({"running":false}));
    let mut component = json!({"kind":kind,"at":[0,0]});
    if kind == "dipSwitch" {
        component["rememberSwitches"] = true.into();
    }
    if kind == "digitKeypad" {
        component["keypadMode"] = "bus".into();
    }
    session.call("add_components", json!({"components":[component]}));
    let document = session.editor.mcp_document();
    let undo = session.editor.session.document().undo_len();
    let updates = session.call("get_status", json!({}))["updates"].clone();
    let mut args = json!({"component":0});
    if needs_bit {
        args["bit"] = 0.into();
    }
    for action in ["press", "release"] {
        let mut rejected = args.clone();
        rejected["action"] = action.into();
        let error = session.error("press", rejected);
        assert!(error.contains("click"), "{error}");
        assert_eq!(session.call("get_status", json!({}))["updates"], updates);
        assert_eq!(session.editor.mcp_document(), document);
        assert_eq!(session.editor.session.document().undo_len(), undo);
    }
    assert_eq!(session.call("press", args)["action"], "click");
}

#[rstest]
#[case::input("input", "set_inputs", 0)]
#[case::clock("clock", "one bit", 1)]
fn press_rejects_wide_targets_and_leaves_the_worker_available(
    mut session: Session,
    #[case] kind: &str,
    #[case] reason: &str,
    #[case] writable: usize,
) {
    session.call("new_circuit", json!({"discard_changes":true}));
    session.call("set_simulation", json!({"running":false}));
    session.call(
        "add_components",
        json!({"components":[
            {"kind":kind,"at":[0,0],"bits":4},
            {"kind":"input","at":[0,80],"bits":4},
        ]}),
    );
    let updates = session.call("get_status", json!({}))["updates"].clone();

    assert!(
        session
            .error("press", json!({"component":0}))
            .contains(reason)
    );
    assert_eq!(session.call("get_status", json!({}))["updates"], updates);
    let written = session.call(
        "set_inputs",
        json!({"values":[{"component":writable,"value":9}]}),
    );
    assert_eq!(written["set"][0]["value"]["value"], 9);
}

#[rstest]
fn an_analog_example_reports_voltages_and_scope_measurements(mut session: Session) {
    let examples = session.call("list_examples", json!({"query": "rc filter"}));
    assert_eq!(examples["examples"][0]["id"], "analog:rc");
    session.call(
        "open_example",
        json!({"id": "analog:rc", "discard_changes": true}),
    );
    session.call("step", json!({"count": 200}));
    let channels = session.call("scope_configure", json!({}));
    assert_eq!(channels["open"], true);
    assert_eq!(channels["channels"].as_array().unwrap().len(), 2);

    let measured = session.call("scope_read", json!({"format": "measurements", "last": 200}));
    let input = &measured["measurements"][0];
    assert_eq!(input["unit"], "V");
    // The scope keeps one sample for every few solver steps.
    assert!(input["valid_samples"].as_u64().unwrap() >= 40);
    assert!(input["max"].as_f64().unwrap() > input["min"].as_f64().unwrap());
    let csv = session.call("scope_read", json!({"format": "csv"}));
    assert!(
        csv["csv"]
            .as_str()
            .unwrap()
            .starts_with("Time (s),Voltage Vin (V)")
    );

    let source = session.call("read_signals", json!({"components": [0]}));
    assert!(source["components"][0]["pins"][0]["voltage"].is_number());
    assert!(session.error("truth_table", json!({})).contains("digital"));
}

#[rstest]
fn momentary_switches_hold_release_and_click_without_editing_the_document(mut session: Session) {
    session.call(
        "new_circuit",
        json!({"domain":"analog","discard_changes":true}),
    );
    session.call("set_simulation", json!({"running":false}));
    session.call(
        "add_components",
        json!({"components":[{"kind":"analog.pushSwitch","at":[0,0]}]}),
    );
    let document = session.editor.mcp_document();
    let undo = session.editor.session.document().undo_len();

    let held = session.call("press", json!({"component":0,"action":"press"}));
    assert_eq!(held["position"], 1);
    let released = session.call("press", json!({"component":0,"action":"release"}));
    assert_eq!(released["position"], 0);

    let before_click = session.call("get_status", json!({}))["updates"]
        .as_u64()
        .unwrap();
    let clicked = session.call("press", json!({"component":0}));
    assert_eq!(clicked["position"], 0);
    assert_eq!(
        session.call("get_status", json!({}))["updates"],
        before_click + 2
    );
    assert_eq!(session.editor.mcp_document(), document);
    assert_eq!(session.editor.session.document().undo_len(), undo);
}

#[rstest]
fn rom_contents_are_written_as_an_edit_and_read_back(mut session: Session) {
    session.call("new_circuit", json!({"discard_changes": true}));
    session.call(
        "add_components",
        json!({"components": [{"kind": "rom", "at": [0, 0], "addressBits": 4, "bits": 8}]}),
    );
    let written = session.call(
        "memory_write",
        json!({"component": 0, "start": 2, "words": "A9 01 2*FF"}),
    );
    assert_eq!(written["words_written"], 4);
    let read = session.call("memory_read", json!({"component": 0, "count": 8}));
    assert_eq!(
        read["words"],
        json!(["00", "00", "A9", "01", "FF", "FF", "00", "00"])
    );
    assert!(
        session
            .error(
                "memory_write",
                json!({"component": 0, "start": 15, "words": [1, 2]})
            )
            .contains("exceeds")
    );
    session.call("undo", json!({}));
    let erased = session.call("memory_read", json!({"component": 0, "count": 4}));
    assert_eq!(erased["words"], json!(["00", "00", "00", "00"]));
}

#[rstest]
fn memory_import_checks_the_destination_before_reading_or_parsing(mut session: Session) {
    use crate::circuit::{Circuit, Kind, Node, Point};

    let mut rom = Node::new(Kind::Rom, Point(0, 0), "ROM");
    rom.bits = 8;
    rom.address_bits = 4;
    let circuit = Circuit {
        nodes: vec![rom],
        ..Circuit::default()
    };
    session.editor.load(circuit, "Memory import".into(), None);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("image.bin");
    let original = session.editor.mcp_document();
    let overflow = session.error(
        "memory_write",
        json!({"component": 0, "start": 16, "file": path}),
    );
    assert!(overflow.contains("exceeds memory"), "{overflow}");

    let oversized_words = session.error(
        "memory_write",
        json!({"component": 0, "start": 14, "words": ["invalid", 1, 2]}),
    );
    assert!(
        oversized_words.contains("exceeds memory"),
        "{oversized_words}"
    );
    let bad_word = session.error(
        "memory_write",
        json!({"component": 0, "start": 14, "words": [1, "invalid"]}),
    );
    assert!(bad_word.contains("not a hexadecimal word"), "{bad_word}");

    std::fs::write(&path, [0xA5, 0xFF, 0x42]).unwrap();
    let oversized = session.error(
        "memory_write",
        json!({"component": 0, "start": 14, "file": path}),
    );
    assert!(oversized.contains("exceeds memory"), "{oversized}");
    assert_eq!(session.editor.mcp_document(), original);
    assert!(!session.editor.session.document().can_undo());

    std::fs::write(&path, [0xA5, 0xFF]).unwrap();
    let written = session.call(
        "memory_write",
        json!({"component": 0, "start": 14, "file": path}),
    );
    assert_eq!(written["words_written"], 2);
    let read = session.call(
        "memory_read",
        json!({"component": 0, "start": 14, "count": 2}),
    );
    assert_eq!(read["words"], json!(["A5", "FF"]));
    session.call("undo", json!({}));
    assert_eq!(session.editor.mcp_document(), original);
}

#[rstest]
fn the_view_follows_selection_and_analysis_requests(mut session: Session) {
    session.half_adder();
    let view = session.call(
        "set_view",
        json!({"select": {"components": [2, 3]}, "analysis": "scope", "zoom": 2.0}),
    );
    assert_eq!(view["selection"]["components"], json!([2, 3]));
    assert_eq!(view["analysis"], "scope");
    assert_eq!(view["zoom"], 2.0);
    let rows = session.call("scope_read", json!({"last": 4}));
    let labels: Vec<&str> = rows["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|channel| channel["label"].as_str().unwrap())
        .collect();
    assert_eq!(labels, ["A", "B", "SUM", "CARRY"]);
    session.call("set_view", json!({"analysis": "none"}));
    assert!(session.error("scope_read", json!({})).contains("closed"));
}

#[rstest]
fn removing_a_digital_trace_keeps_the_other_channels_and_their_rows(mut session: Session) {
    session.half_adder();
    let opened = session.call("scope_configure", json!({"open": true}));
    assert_eq!(opened["open"], true);
    let channels = opened["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 4);
    let traced = session.call(
        "scope_configure",
        json!({"add": [{"at": {"component": 0, "pin": 0}, "label": "A net"}]}),
    );
    let channels = traced["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 5);
    assert_eq!(channels[4]["label"], "A net");
    session.call(
        "set_inputs",
        json!({"values": [{"component": 0, "value": 0}]}),
    );
    session.call(
        "set_inputs",
        json!({"values": [{"component": 0, "value": 1}]}),
    );
    session.call(
        "set_inputs",
        json!({"values": [{"component": 0, "value": 0}]}),
    );
    let before = session.call("scope_read", json!({"last": 64}));
    let rows_before = before["rows"].as_array().unwrap().to_owned();
    assert!(rows_before.len() >= 3);
    assert!(
        rows_before
            .iter()
            .all(|row| row["values"].as_array().unwrap().len() == 5)
    );
    let removed = session.call("scope_configure", json!({"remove": [4]}));
    let channels = removed["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 4);
    assert_eq!(channels[3]["label"], "CARRY");
    let after = session.call("scope_read", json!({"last": 64}));
    let rows_after = after["rows"].as_array().unwrap();
    assert_eq!(rows_after.len(), rows_before.len());
    for (after, before) in rows_after.iter().zip(&rows_before) {
        assert_eq!(after["update"], before["update"]);
        assert_eq!(after["time_s"], before["time_s"]);
        let values_after = after["values"].as_array().unwrap();
        let values_before = before["values"].as_array().unwrap();
        assert_eq!(values_after, &values_before[..4]);
    }
    // Built-in channels and unknown channels are refused.
    let error = session.error("scope_configure", json!({"remove": [0]}));
    assert!(error.contains("follows the circuit"), "{error}");
    let error = session.error("scope_configure", json!({"remove": [99]}));
    assert!(error.contains("does not exist"), "{error}");
}

#[rstest]
fn removing_digital_traces_uses_one_channel_list(mut session: Session) {
    session.half_adder();
    session.call(
        "scope_configure",
        json!({"add": [
            {"at": {"component": 0, "pin": 0}, "label": "A net"},
            {"at": {"component": 1, "pin": 0}, "label": "B net"}
        ]}),
    );
    let error = session.error("scope_configure", json!({"remove": [0, 5]}));
    assert!(error.contains("follows the circuit"), "{error}");
    let channels = session.call("scope_configure", json!({}));
    assert_eq!(channels["channels"][4]["label"], "A net");
    assert_eq!(channels["channels"][5]["label"], "B net");

    let removed = session.call("scope_configure", json!({"remove": [4, 4]}));
    let channels = removed["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 5);
    assert_eq!(channels[4]["label"], "B net");
}

#[rstest]
fn quit_acknowledges_then_closes_after_its_reply_is_due(mut session: Session) {
    let reply = session.call("quit", json!({}));
    assert_eq!(reply, json!({"quit": true}));
    assert!(session.editor.mcp_quit_armed());
    // The close waits for the delivery window, so it is not due yet.
    session.editor.mcp_close_if_due(&session.ctx);
    assert!(session.editor.mcp_quit_armed());
    assert!(!session.editor.close_allowed());
    std::thread::sleep(std::time::Duration::from_millis(600));
    session.editor.mcp_close_if_due(&session.ctx);
    assert!(!session.editor.mcp_quit_armed());
    assert!(session.editor.close_allowed());
}

#[rstest]
fn quit_refuses_unsaved_edits_until_they_are_discarded(mut session: Session) {
    session.half_adder();
    let refused = session.error("quit", json!({}));
    assert!(refused.contains("unsaved"), "{refused}");
    assert!(!session.editor.mcp_quit_armed());
    let reply = session.call("quit", json!({"discard_changes": true}));
    assert_eq!(reply, json!({"quit": true}));
}

#[rstest]
fn quit_refuses_an_open_definition_draft(mut session: Session) {
    session.half_adder();
    let block = session.call(
        "subcircuit",
        json!({"action": "extract", "components": [2, 3], "name": "Half adder"}),
    );
    let instance = block["index"].as_u64().unwrap();
    session.call(
        "subcircuit",
        json!({"action": "edit", "component": instance}),
    );
    // Discarding the circuit does not override a draft: it must be applied
    // or cancelled first.
    let refused = session.error("quit", json!({"discard_changes": true}));
    assert!(refused.contains("Apply or cancel"), "{refused}");
    assert!(!session.editor.mcp_quit_armed());
    session.call("subcircuit", json!({"action": "cancel"}));
    let reply = session.call("quit", json!({"discard_changes": true}));
    assert_eq!(reply, json!({"quit": true}));
}

mod model_library;
