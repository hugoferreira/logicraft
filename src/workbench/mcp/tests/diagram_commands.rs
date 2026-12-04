use super::Session;
use serde_json::json;

#[test]
fn author_previews_checks_terminal_graph_and_rejects_stale_drafts() {
    let mut s = Session::new();
    s.call("new_circuit", json!({}));
    let mut intent = json!({
        "components":[{"id":"A","kind":"input"},{"id":"B","kind":"input"},
                      {"id":"Gate","kind":"and"},{"id":"Y","kind":"output"}],
        "nets":[{"id":"left","pins":[{"component":"A"},{"component":"Gate","pin":0}]},
                {"id":"right","pins":[{"component":"B"},{"component":"Gate","pin":1}]},
                {"id":"result","pins":[{"component":"Gate","pin":2},{"component":"Y"}]}]
    });
    let preview = s.call("author", intent.clone());
    assert_eq!(preview["safe_to_apply"], true, "{preview}");
    assert_eq!(preview["applied"], false);
    assert!(s.editor.circuit().nodes.is_empty());

    let mut collision = intent.clone();
    collision["components"][0]["at"] = json!([0, 0]);
    collision["components"][1]["at"] = json!([0, 0]);
    let blocked = s.call("author", collision);
    assert_eq!(blocked["safe_to_apply"], false, "{blocked}");
    assert!(s.editor.circuit().nodes.is_empty());

    intent["expected_revision"] = preview["revision"].clone();
    let applied = s.call("author", intent.clone());
    assert_eq!(applied["applied"], true, "{applied}");
    let table = s.call("truth_table", json!({}));
    assert_eq!(
        table["rows"],
        json!([
            [["0", "0"], ["0"]],
            [["0", "1"], ["0"]],
            [["1", "0"], ["0"]],
            [["1", "1"], ["1"]]
        ])
    );
    let net = s.call("netlist", json!({"anchor":{"component":"Y"}}));
    assert_eq!(net["total"], 1);
    assert_eq!(net["nets"][0]["widths"], json!([1]));
    assert_eq!(net["nets"][0]["drivers"].as_array().unwrap().len(), 1);
    assert_eq!(net["nets"][0]["loads"].as_array().unwrap().len(), 1);
    assert!(net["nets"][0]["terminals"][0].get("at").is_none());
    assert!(s.error("author", intent).contains("revision"));
    s.call("undo", json!({}));
    assert!(s.editor.circuit().nodes.is_empty());
}

#[test]
fn author_connects_declared_nets_through_tunnel_aliases() {
    let mut s = Session::new();
    s.call("new_circuit", json!({}));
    let mut intent = json!({
        "components": [
            {"id":"A","kind":"input","at":[0,0]},
            {"id":"T1","kind":"tunnel","label":"X","rotation":2,"at":[160,0]},
            {"id":"T2","kind":"tunnel","label":"X","at":[0,160]},
            {"id":"Y","kind":"output","at":[160,160]}
        ],
        "nets": [
            {"id":"source","pins":[{"component":"A"},{"component":"T1"}]},
            {"id":"sink","pins":[{"component":"T2"},{"component":"Y"}]}
        ]
    });
    let preview = s.call("author", intent.clone());
    assert_eq!(preview["safe_to_apply"], true, "{preview}");
    assert!(s.editor.circuit().nodes.is_empty());

    intent["expected_revision"] = preview["revision"].clone();
    let applied = s.call("author", intent);
    assert_eq!(applied["applied"], true, "{applied}");
    let table = s.call("truth_table", json!({}));
    assert_eq!(table["rows"], json!([[["0"], ["0"]], [["1"], ["1"]]]));
}

#[test]
fn arrangement_quality_preview_can_block_wire_growth_without_an_edit() {
    let mut s = Session::new();
    s.call("new_circuit", json!({}));
    s.call(
        "add_components",
        json!({"components":[
            {"kind":"input","label":"A","at":[0,0]},{"kind":"output","label":"Y","at":[360,0]}
        ]}),
    );
    s.call(
        "connect",
        json!({"links":[{"from":{"component":"A"},"to":{"component":"Y"},"bend":"auto"}]}),
    );
    let initial = s.editor.circuit().clone();
    let history = s.editor.session.document().undo_len();
    let mut edit = json!({"action":"move","components":["Y"],"direction":"right","steps":2,
                         "preview":true,"quality":{"max_added_wire_length":0}});
    let preview = s.call("arrange", edit.clone());
    assert_eq!(preview["safe_to_apply"], false);
    assert_eq!(preview["diagnostics"][0]["added"], 40);
    assert_eq!(s.editor.circuit(), &initial);
    assert_eq!(s.editor.session.document().undo_len(), history);

    edit["preview"] = json!(false);
    edit["expected_revision"] = preview["revision"].clone();
    edit["quality"]["max_added_wire_length"] = json!(40);
    let applied = s.call("arrange", edit);
    assert_eq!(applied["applied"], true);
    assert_eq!(s.editor.session.document().undo_len(), history + 1);
}

#[test]
fn restart_keeps_named_probe_channels_and_clocked_stimulus_returns_edges() {
    let mut s = Session::new();
    s.call("new_circuit", json!({}));
    s.call(
        "add_components",
        json!({"components":[
            {"kind":"clock","label":"CLK","at":[0,0],"realtime":false},
            {"kind":"not","label":"Invert","at":[220,0]},
            {"kind":"output","label":"Y","at":[440,0]}
        ]}),
    );
    s.call(
        "connect",
        json!({"links":[
            {"from":{"component":"CLK"},"to":{"component":"Invert","pin":0},"bend":"auto"},
            {"from":{"component":"Invert","pin":1},"to":{"component":"Y"},"bend":"auto"}
        ]}),
    );
    let config = s.call(
        "scope_configure",
        json!({"open":true,"add":[{"at":{"component":"Invert","pin":1},"label":"Q"}]}),
    );
    assert!(
        config["channels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|channel| channel["label"] == "Q")
    );
    s.call("set_simulation", json!({"restart":true,"running":false}));
    assert_eq!(
        s.call("scope_configure", json!({}))["channels"],
        config["channels"]
    );

    let invalid = json!({"steps":[{"clock":"CLK","edge":"rising"},{"clock":"unknown"}]});
    assert!(s.error("stimulus", invalid).contains("unknown"));
    let response = s.call(
        "stimulus",
        json!({
            "observe":{"components":["Y"]},
            "steps":[{"clock":"CLK","edge":"rising"},{"clock":"CLK","edge":"falling"}]
        }),
    );
    assert_eq!(response["completed"], 2, "{response}");
    assert_eq!(response["rows"][0]["clock"]["edge"], "rising");
    assert_eq!(
        response["rows"][0]["observation"]["components"][0]["value"]["value"],
        0
    );
    assert_eq!(response["rows"][1]["clock"]["edge"], "falling");
    assert_eq!(
        response["rows"][1]["observation"]["components"][0]["value"]["value"],
        1
    );
}

#[test]
fn grouping_preserves_internal_offsets_and_arrange_rejects_a_stale_revision() {
    let mut s = Session::new();
    s.call("new_circuit", json!({}));
    s.call(
        "add_components",
        json!({"components":[
            {"kind":"input","label":"Left A","at":[0,0]},
            {"kind":"input","label":"Left B","at":[0,80]},
            {"kind":"input","label":"Right A","at":[480,160]},
            {"kind":"input","label":"Right B","at":[480,240]}
        ]}),
    );
    let mut request = json!({"action":"align","axis":"horizontal","anchor":"Left A",
        "groups":[["Left A","Left B"],["Right A","Right B"]],"preview":true});
    let preview = s.call("arrange", request.clone());
    assert_eq!(preview["safe_to_apply"], true, "{preview}");
    assert_eq!(
        preview["positions"],
        json!([
            {"component":2,"at":[480,0]},{"component":3,"at":[480,80]}
        ])
    );
    request["preview"] = json!(false);
    request["expected_revision"] = preview["revision"].clone();
    assert_eq!(s.call("arrange", request.clone())["applied"], true);
    assert!(s.error("arrange", request).contains("revision"));
}

#[test]
fn author_compacts_columns_and_levels_terminal_pins() {
    let mut s = Session::new();
    s.call("new_circuit", json!({}));
    let preview = s.call(
        "author",
        json!({
            "components": [
                {"id":"A","kind":"input"}, {"id":"B","kind":"input"},
                {"id":"Fast","kind":"buffer","row":2},
                {"id":"Slow first","kind":"buffer","row":3},
                {"id":"Slow last","kind":"buffer","row":3},
                {"id":"SUM","kind":"output"}, {"id":"COUT","kind":"output"}
            ],
            "nets": [
                {"id":"a","pins":[{"component":"A"},{"component":"Fast","pin":0}]},
                {"id":"b","pins":[{"component":"B"},{"component":"Slow first","pin":0}]},
                {"id":"forward","pins":[{"component":"Slow first","pin":1},{"component":"Slow last","pin":0}]},
                {"id":"sum","pins":[{"component":"Fast","pin":1},{"component":"SUM"}]},
                {"id":"carry","pins":[{"component":"Slow last","pin":1},{"component":"COUT"}]}
            ]
        }),
    );
    assert_eq!(preview["safe_to_apply"], true, "{preview}");
    assert_eq!(preview["diagnostics"], json!([]), "{preview}");
    let at = |index: usize| &preview["positions"][index]["at"];
    assert_eq!(at(0)[1], at(2)[1], "{preview}");
    assert_eq!(at(1)[1], at(3)[1], "{preview}");
    assert_eq!(at(5)[0], at(6)[0], "{preview}");
    assert_eq!(preview["metrics"]["crossings"], 0, "{preview}");
    assert_eq!(preview["metrics"]["bends"], 0, "{preview}");
    assert!(at(6)[0].as_i64().unwrap() <= 600, "{preview}");
}

#[test]
fn author_delegates_gate_pins_and_routes_a_crossing_free_full_adder() {
    use crate::circuit::Wire;

    let mut s = Session::new();
    let mut intent: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../evals/experiments/author-routing/full-adder-request.json"
    ))
    .unwrap();
    for net in intent["nets"].as_array_mut().unwrap() {
        for pin in net["pins"].as_array_mut().unwrap() {
            if matches!(pin["pin"].as_u64(), Some(0 | 1)) {
                pin["pin"] = json!("auto");
            }
        }
    }
    let preview = s.call("author", intent.clone());
    assert_eq!(preview["safe_to_apply"], true, "{preview}");
    assert_eq!(preview["diagnostics"], json!([]), "{preview}");
    assert_eq!(preview["metrics"]["crossings"], 0, "{preview}");
    intent["expected_revision"] = preview["revision"].clone();
    let applied = s.call("author", intent);
    assert_eq!(applied["applied"], true, "{applied}");
    assert_eq!(applied["positions"], preview["positions"]);
    assert_eq!(applied["metrics"], preview["metrics"]);

    let circuit = &s.editor.circuit();
    let pin = |node: usize, index| circuit.nodes[node].positioned_pins().nth(index).unwrap().1;
    let (sum_from, sum_to) = (pin(5, 2), pin(8, 0));
    assert_eq!(sum_from.1, sum_to.1);
    assert!(circuit.wires.contains(&Wire(sum_from, sum_to)));
    assert!(pin(9, 0).1 > sum_to.1);
    assert!(sum_to.0 - pin(0, 0).0 <= 960);
    assert!([pin(3, 0).1, pin(3, 1).1].contains(&pin(1, 0).1));
    assert!([pin(5, 0).1, pin(5, 1).1].contains(&pin(2, 0).1));

    let table = s.call("truth_table", json!({}));
    let rows = table["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    for row in rows {
        let sum = row[0]
            .as_array()
            .unwrap()
            .iter()
            .filter(|&value| value == "1")
            .count();
        assert_eq!(
            row[1],
            json!([(sum % 2).to_string(), (sum / 2).to_string()])
        );
    }
    assert_eq!(s.call("list_issues", json!({}))["count"], 0);
}

#[test]
fn author_reserves_explicit_pins_before_assigning_automatic_inputs() {
    use crate::circuit::topology::{Connectivity, ExpandedCircuit, ROOT_SCOPE};

    let mut s = Session::new();
    let mut intent = json!({
        "components":[{"id":"A","kind":"input"},{"id":"B","kind":"input"},
                      {"id":"Gate","kind":"xor"},{"id":"Y","kind":"output"}],
        "nets":[{"id":"a","pins":[{"component":"A"},{"component":"Gate","pin":"auto"}]},
                {"id":"b","pins":[{"component":"B"},{"component":"Gate","pin":0}]},
                {"id":"y","pins":[{"component":"Gate","pin":2},{"component":"Y"}]}]
    });
    let mut overbooked = intent.clone();
    overbooked["nets"][0]["pins"]
        .as_array_mut()
        .unwrap()
        .push(json!({"component":"Gate","pin":"auto"}));
    assert!(
        s.error("author", overbooked)
            .contains("too few free interchangeable inputs")
    );

    let preview = s.call("author", intent.clone());
    intent["expected_revision"] = preview["revision"].clone();
    assert_eq!(s.call("author", intent)["applied"], true);
    let circuit = &s.editor.circuit();
    let connectivity = Connectivity::new(&ExpandedCircuit::new(circuit));
    let net = |node: usize, index| {
        let at = circuit.nodes[node].positioned_pins().nth(index).unwrap().1;
        connectivity.points[&(ROOT_SCOPE, at)]
    };
    assert_eq!(net(0, 0), net(2, 1));
    assert_eq!(net(1, 0), net(2, 0));
    assert_ne!(net(0, 0), net(1, 0));
}
