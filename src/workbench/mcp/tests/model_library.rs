use super::{Env, Session, check_arguments, definitions};
use crate::format::CircuitDocument as _;
use crate::storage::model_library::{Catalog, Model};
use eframe::egui::{self, Pos2, Rect, vec2};
use serde_json::{Value, json};
use std::path::Path;

const TOOL: &str = "model_library";

fn session_with_catalog(directory: &Path) -> Session {
    let mut session = Session::new();
    session.editor.model_libraries.catalog = Catalog::load(Some(directory.to_path_buf()));
    session
}

#[test]
fn snapshots_revisions_and_undo_preserve_effective_model_settings() {
    let directory = tempfile::tempdir().unwrap();
    let mut session = session_with_catalog(directory.path());
    let catalog = session.call(TOOL, json!({}));
    let builtins = catalog["libraries"][0]["name"].as_str().unwrap();
    let builtin_models = session.call(TOOL, json!({"library":builtins, "family":"opAmp"}));
    let builtin = &builtin_models["presets"][0];
    assert_eq!(builtin["family"], "opAmp");
    assert_eq!(
        session.call(
            TOOL,
            json!({"library":builtins, "family":"opAmp", "limit":1})
        )["presets"],
        json!([builtin])
    );
    assert_eq!(
        session.call(TOOL, json!({"library":builtins, "offset":1000}))["presets"],
        json!([])
    );

    session.call("new_circuit", json!({"domain":"analog"}));
    session.call(
        "add_components",
        json!({"components":[
            {"kind":"analog.configurableOpAmp", "at":[0,0]},
            {"kind":"analog.configurableDiode", "at":[200,0]}
        ]}),
    );
    let initial = session.editor.circuit().clone();
    let history = session.editor.session.document().undo_len();
    session.call(TOOL, json!({"action":"create", "library":"Bench"}));
    let saved = session.call(
        TOOL,
        json!({"action":"save_preset", "library":"bench", "name":"From part", "component":0}),
    );
    let id = saved["preset"]["id"].as_u64().unwrap();
    assert!(id >= 256);
    assert_eq!(saved["preset"]["revision"], 1);
    assert_eq!(*session.editor.circuit(), initial);
    assert_eq!(session.editor.session.document().undo_len(), history);

    let apply = json!({"action":"apply_preset", "library":"Bench", "family":"opAmp", "preset_id":id, "component":0});
    let applied = session.call(TOOL, apply.clone());
    assert_eq!(applied["changed"], true);
    assert_eq!(applied["preset"], saved["preset"]);
    let from_first_revision = session.editor.circuit().clone();
    let settings = Model::OpAmp(from_first_revision.nodes[0].analog.op_amp());
    assert_eq!(settings.write("From part"), saved["preset"]);
    assert_eq!(session.call(TOOL, apply.clone())["changed"], false);
    assert_eq!(session.editor.session.document().undo_len(), history + 1);

    let revised = session.call(
        TOOL,
        json!({"action":"save_preset", "library":"Bench", "name":"From built-in", "family":"opAmp",
        "preset_id":id, "revision":1, "model":builtin}),
    );
    assert_eq!(revised["preset"]["id"], id);
    assert_eq!(revised["preset"]["revision"], 2);
    assert_eq!(revised["preset"]["parameters"], builtin["parameters"]);
    assert_eq!(*session.editor.circuit(), from_first_revision);
    assert_eq!(session.call(TOOL, apply.clone())["changed"], true);
    let applied_revision = session.editor.circuit().clone();
    let settings = Model::OpAmp(applied_revision.nodes[0].analog.op_amp());
    assert_eq!(settings.write("From built-in"), revised["preset"]);
    assert_eq!(
        crate::circuit::Circuit::from_json(&applied_revision.to_json()).unwrap(),
        applied_revision
    );

    assert!(session.error(TOOL, json!({"action":"save_preset", "library":"Bench", "name":"Old revision", "family":"opAmp", "preset_id":id, "revision":1})).contains("revision changed"));
    let mut incompatible = apply;
    incompatible["component"] = json!(1);
    assert!(session.error(TOOL, incompatible).contains("family"));
    assert_eq!(*session.editor.circuit(), applied_revision);
    assert_eq!(session.editor.session.document().undo_len(), history + 2);
    session.call("undo", json!({"steps":2}));
    assert_eq!(*session.editor.circuit(), initial);
    session.call("redo", json!({"steps":2}));
    assert_eq!(*session.editor.circuit(), applied_revision);
}

#[test]
fn file_workflows_share_the_catalog_and_refuse_stale_or_invalid_writes() {
    let installed = tempfile::tempdir().unwrap();
    let exchange = tempfile::tempdir().unwrap();
    let imported = tempfile::tempdir().unwrap();
    let mut a = session_with_catalog(installed.path());
    a.call(TOOL, json!({"action":"create", "library":"Device models"}));
    let saved = a.call(TOOL, json!({"action":"save_preset", "library":"Device models", "name":"Lab BJT", "family":"bjt"}));
    let id = saved["preset"]["id"].clone();
    let mut b = session_with_catalog(installed.path());
    let revise = json!({"action":"save_preset", "library":"Device models", "name":"Revised", "family":"bjt", "preset_id":id, "revision":1});
    a.call(TOOL, revise.clone());
    assert!(b.error(TOOL, revise).contains("changed on disk"));
    assert_eq!(
        b.call(TOOL, json!({"library":"Device models"}))["presets"][0]["revision"],
        1
    );
    b.call(TOOL, json!({"action":"reload"}));
    let current = b.call(TOOL, json!({"library":"Device models"}));
    assert_eq!(current["presets"][0]["name"], "Revised");
    assert_eq!(current["presets"][0]["revision"], 2);

    let path = exchange.path().join("device.json");
    b.call(
        TOOL,
        json!({"action":"export", "library":"Device models", "path":path}),
    );
    let mut target = session_with_catalog(imported.path());
    let import = json!({"action":"import", "path":path});
    target.call(TOOL, import.clone());
    assert_eq!(
        target.call(TOOL, json!({"library":"Device models"})),
        current
    );
    assert!(target.error(TOOL, import).contains("already exists"));
    let invalid = exchange.path().join("invalid.json");
    std::fs::write(&invalid, "{}").unwrap();
    assert!(
        target
            .error(TOOL, json!({"action":"import", "path":invalid}))
            .contains("version 1")
    );
    let catalog = target.call(TOOL, json!({}));
    let builtin = &catalog["libraries"][0]["name"];
    assert!(
        target
            .error(
                TOOL,
                json!({"action":"save_preset", "library":builtin, "name":"New", "family":"diode"})
            )
            .contains("editable")
    );
    assert!(
        target
            .error(
                TOOL,
                json!({"action":"export", "library":builtin, "path":path})
            )
            .contains("editable")
    );
    assert_eq!(target.call(TOOL, json!({})), catalog);
}

#[test]
fn export_rejects_relative_paths_without_replacing_the_destination() {
    let installed = tempfile::tempdir().unwrap();
    let exchange = tempfile::tempdir_in(".").unwrap();
    let path = Path::new(exchange.path().file_name().unwrap()).join("device.json");
    std::fs::write(&path, "existing contents").unwrap();
    let mut session = session_with_catalog(installed.path());
    session.call(TOOL, json!({"action":"create", "library":"Device models"}));

    assert_eq!(
        session.error(
            TOOL,
            json!({"action":"export", "library":"Device models", "path":path}),
        ),
        "path must be absolute"
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "existing contents");
}

#[test]
fn showing_a_library_requires_a_window_and_displays_the_selected_library() {
    let directory = tempfile::tempdir().unwrap();
    let mut session = session_with_catalog(directory.path());
    let action = json!({"action":"create", "library":"Workstation", "show":true});
    assert!(
        session
            .error(TOOL, action.clone())
            .contains("window-attached")
    );
    assert!(
        session
            .error(TOOL, json!({"library":"Workstation"}))
            .contains("No model library")
    );
    check_arguments(&definitions(), TOOL, &action).unwrap();
    let reply = session.editor.mcp_call(
        &Env {
            ctx: &session.ctx,
            gpu: None,
            headless: false,
        },
        TOOL,
        &action,
    );
    assert_ne!(reply["isError"], true, "{reply}");
    let mut visible = false;
    for _ in 0..3 {
        let mut output = session.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1260.0, 800.0))),
                ..Default::default()
            },
            |ui| session.editor.model_libraries.show(ui.ctx()),
        );
        visible |= output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == "Workstation")
        });
        output.textures_delta.clear();
    }
    assert!(visible);
    assert_eq!(
        session.call(TOOL, json!({"library":"Workstation"}))["presets"],
        Value::Array(vec![])
    );
}
