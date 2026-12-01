use super::{Env, INSTRUCTIONS, definitions};
use crate::circuit::Signal;
use crate::workbench::Workbench;
use eframe::egui::Context;
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use solidcraft_mcp_server::check_arguments;

mod clipboard;
mod coverage;
mod model_curves;
mod equivalence;
mod navigation;
mod properties;
mod scope_control;
mod scope_view;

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
fn subcircuit_tools_share_extraction_definition_edits_and_undo() {
    let mut session = Session::new();
    session.half_adder();
    let original = session.editor.mcp_document();
    let preview = session.call(
        "subcircuit",
        json!({"action":"extract","components":[2,3],"preview":true}),
    );
    assert_eq!(preview["ports"].as_array().unwrap().len(), 4);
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
        .circuit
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
        session.editor.circuit.wires.len()
    );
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

mod model_library;
