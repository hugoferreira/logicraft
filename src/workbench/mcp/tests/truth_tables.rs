use super::Session;
use crate::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use crate::subcircuit::{self, Module, ModuleSetting};
use serde_json::json;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn parameterized_blocks() -> Session {
    let xor = Node::new(Kind::Xor, Point(200, 0), "");
    let pins: Vec<_> = xor.positioned_pins().map(|(_, at)| at).collect();
    let mut input = Node::new(Kind::Input, Point(0, pins[0].1), "A");
    input.module_setting = Some(Arc::new(ModuleSetting::Port(1)));
    let mut mask = Node::new(Kind::Constant, Point(0, pins[1].1), "Mask");
    mask.initial = 0;
    mask.module_setting = Some(Arc::new(ModuleSetting::Parameter(2)));
    let mut output = Node::new(Kind::Output, Point(400, pins[2].1), "Q");
    output.module_setting = Some(Arc::new(ModuleSetting::Port(3)));
    let mask_out = mask.positioned_pins().next().unwrap().1;
    let mut circuit = Circuit {
        wires: vec![
            Wire(input.pos, pins[0]),
            Wire(mask_out, pins[1]),
            Wire(pins[2], output.pos),
        ],
        nodes: vec![
            input,
            mask,
            xor,
            output,
            Node::new(Kind::Input, Point(0, 200), "Private input"),
            Node::new(Kind::Output, Point(0, 400), "Private output"),
        ],
        ..Circuit::default()
    };
    circuit.symbol.explicit_ports = true;
    let block = Arc::new(Module::from_circuit("XOR with mask".into(), circuit).unwrap());
    let normal = subcircuit::component(block.clone(), Point(0, 0));
    let mut inverted = subcircuit::component(block, Point(0, 140));
    inverted.module_setting = Some(Arc::new(ModuleSetting::Overrides([(2, 1)].into())));
    let parent = Arc::new(
        Module::from_circuit(
            "Parent".into(),
            Circuit {
                nodes: vec![
                    normal,
                    inverted,
                    Node::new(Kind::Output, Point(300, 0), "Y"),
                ],
                ..Circuit::default()
            },
        )
        .unwrap(),
    );
    let root = Circuit {
        nodes: vec![subcircuit::component(parent, Point(0, 0))],
        ..Circuit::default()
    };
    let mut session = Session::new();
    session.editor.load(root, "Nested blocks".into(), None);
    session
}

fn open_block(session: &mut Session, index: usize) {
    session.call("set_view", json!({"tab": 0, "open_subcircuit": 0}));
    session.call("set_view", json!({"open_subcircuit": index}));
}

#[test]
fn mcp_truth_tables_use_public_inputs_and_the_active_instances_parameters() {
    let mut session = parameterized_blocks();
    let document = session.editor.mcp_document();
    let folder = tempfile::tempdir().unwrap();
    let csv = folder.path().join("truth.csv");
    for (index, outputs) in [(0, ["0", "1"]), (1, ["1", "0"])] {
        open_block(&mut session, index);
        let table = session.call("truth_table", json!({"show": true}));
        assert_eq!(table["inputs"], json!(["A"]));
        assert_eq!(table["outputs"], json!(["Q"]));
        assert_eq!(table["row_count"], 2);
        assert_eq!(table["subcircuit_path"], json!([0, index]));
        assert_eq!(
            table["rows"],
            json!([[["0"], [outputs[0]]], [["1"], [outputs[1]]]])
        );
        let exported = session.call("export_truth_table", json!({"path": csv}));
        assert_eq!(exported["row_count"], 2);
        let expected = format!("A,Q\r\n0,{}\r\n1,{}\r\n", outputs[0], outputs[1]);
        assert_eq!(std::fs::read_to_string(&csv).unwrap(), expected);
    }
    session.call("set_view", json!({"tab": 0}));
    assert!(
        session
            .error("truth_table", json!({}))
            .contains("Add an input and an output")
    );
    assert_eq!(session.editor.mcp_document(), document);
    assert!(!session.editor.dirty());
}

fn drawn_outputs(session: &mut Session) -> Vec<Signal> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        session.draw();
        if let Some(table) = &session.editor.table {
            let table = table.as_ref().expect("the active block has a truth table");
            return table.rows.iter().map(|(_, row)| row[0]).collect();
        }
        assert!(
            Instant::now() < deadline,
            "the truth panel never received its table"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_window_does_not_show_a_previous_tabs_pending_truth_table() {
    let mut session = parameterized_blocks();
    open_block(&mut session, 0);
    session.call("set_view", json!({"analysis": "truth"}));
    session.draw(); // Start the first tab's background calculation.

    open_block(&mut session, 1);
    session.call("set_view", json!({"analysis": "truth"}));
    assert_eq!(
        drawn_outputs(&mut session),
        [Signal::Bits(1, 1), Signal::Bits(0, 1)]
    );

    open_block(&mut session, 0);
    assert_eq!(
        drawn_outputs(&mut session),
        [Signal::Bits(0, 1), Signal::Bits(1, 1)]
    );
}
