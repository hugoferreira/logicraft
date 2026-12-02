use super::support::{bit, empty_with};
use logic_workbench::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use logic_workbench::examples::Example;
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::sim::Simulator;
use logic_workbench::{circuit, import, rom, subcircuit};

#[test]
fn crossings_are_separate_until_a_wire_ends_there() {
    let low = Node::new(Kind::Input, Point(-40, 0), "A");
    let high = Node::new(Kind::Constant, Point(0, -40), "B");
    let mut circuit = empty_with(
        vec![low, high],
        vec![
            Wire(Point(-40, 0), Point(40, 0)),
            Wire(Point(0, -40), Point(0, 40)),
        ],
    );
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(40, 0)), bit(0));
    assert_eq!(sim.at(Point(0, 40)), bit(1));
    circuit.wire_path(&[Point(0, 0), Point(20, 20)]);
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(40, 0)), Signal::Conflict);
    assert_eq!(sim.at(Point(0, 40)), Signal::Conflict);
    assert_eq!(sim.conflicts(), 1);
}

#[test]
fn rotation_moves_pin_connections_and_survives_saving() {
    let mut circuit = Circuit::half_adder();
    let old = circuit.nodes[2].pos;
    circuit.move_node(2, old, 1);
    assert_eq!(Simulator::new(&circuit).at(Point(380, 20)), bit(1));
    assert_eq!(
        Circuit::from_json(&circuit.to_json()).unwrap().nodes,
        circuit.nodes
    );
}

#[test]
fn an_unsupported_component_is_reported_and_kept_as_a_placeholder() {
    let (circuit, report) = import::digital::parse(
        r#"
        <circuit><version>1</version><attributes/><visualElements>
        <visualElement><elementName>ExternalUnsupported</elementName><elementAttributes>
        <entry><string>Label</string><string>A &amp; B</string></entry>
        <entry><string>Bits</string><int>32</int></entry>
        <entry><string>Data</string><data>00,01</data></entry>
        </elementAttributes><pos x="-20" y="20"/></visualElement>
        </visualElements><wires/><measurementOrdering/></circuit>
    "#,
    )
    .unwrap();
    assert_eq!(circuit.unsupported(), 1);
    assert_eq!(circuit.nodes[0].name(), "ExternalUnsupported");
    assert_eq!(circuit.nodes[0].label, "A & B");
    assert_eq!(
        report.lines(),
        [
            "Dropped “Bits” on ExternalUnsupported.",
            "Dropped “Data” on ExternalUnsupported.",
            "Unsupported component ExternalUnsupported.",
        ]
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("project.logicraft");
    circuit.save(&path).unwrap();
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains(r#""kind": "other""#) && saved.contains("ExternalUnsupported"));
    assert_eq!(import::load(&path).unwrap(), circuit);
}

#[test]
fn selector_layout_changes_keep_connected_wires_on_their_pins() {
    let mut mux = Node::new(Kind::Mux, Point(0, 0), "");
    let mut circuit = empty_with(
        vec![mux.clone()],
        vec![
            Wire(Point(0, 40), Point(-100, 40)),
            Wire(Point(20, 60), Point(20, 100)),
            Wire(Point(40, 20), Point(100, 20)),
        ],
    );
    mux.selector_bits = 2;
    mux.flip_selector = true;
    circuit.set_node(0, mux);
    assert_eq!(
        circuit.wires,
        [
            Wire(Point(0, 20), Point(-100, 40)),
            Wire(Point(20, -20), Point(20, 100)),
            Wire(Point(40, 40), Point(100, 20)),
        ]
    );
}

#[test]
fn tunnels_are_named_case_sensitive_nets_and_can_carry_a_bus() {
    let mut data = Node::new(Kind::Input, Point(0, 0), "");
    data.bits = 16;
    data.initial = 0x8123;
    let circuit = empty_with(
        vec![
            data,
            Node::new(Kind::Tunnel, Point(0, 0), " DATA "),
            Node::new(Kind::Tunnel, Point(60, 0), "DATA"),
            Node::new(Kind::Tunnel, Point(80, 0), "data"),
            Node::new(Kind::Tunnel, Point(100, 0), ""),
        ],
        vec![],
    );
    let circuit = Circuit::from_json(&circuit.to_json()).unwrap();
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(60, 0)), Signal::Bits(0x8123, 16));
    assert_eq!(sim.at(Point(80, 0)), Signal::Z);
    assert_eq!(sim.at(Point(100, 0)), Signal::Z);
}

#[test]
fn nested_register_instances_keep_separate_state_and_round_trip_relative_paths() {
    let dir = tempfile::tempdir().unwrap();
    let child_path = dir.path().join("Cell.logicraft");
    let child = Example::Register.circuit();
    child.save(&child_path).unwrap();
    let module = import::module(&child_path).unwrap();
    let mut parent = Circuit::default();
    for (index, at) in [Point(0, 0), Point(300, 0)].into_iter().enumerate() {
        let instance = subcircuit::component(module.clone(), at);
        for pin in instance.pins().into_iter().filter(|p| !p.output) {
            let mut input = Node::new(
                Kind::Input,
                instance.transform(pin.offset),
                format!("{}_{index}", instance.pin_name(&pin)),
            );
            input.bits = pin.bits.unwrap();
            parent.nodes.push(input);
        }
        parent.nodes.push(instance);
    }
    let parent_dir = dir.path().join("parents");
    std::fs::create_dir(&parent_dir).unwrap();
    let parent_path = parent_dir.join("Parent.logicraft");
    parent.save(&parent_path).unwrap();
    assert!(
        std::fs::read_to_string(&parent_path)
            .unwrap()
            .contains("../Cell.logicraft")
    );
    let parent = import::load(&parent_path).unwrap();
    assert_eq!(parent.unsupported(), 0);
    let mut sim = Simulator::new(&parent);
    for (data, clk, enable, value) in [(0, 1, 2, 9), (4, 5, 6, 3)] {
        sim.set_source(data, Signal::Bits(value, 4));
        sim.set_source(enable, bit(1));
        sim.settle();
        sim.set_source(clk, bit(1));
        sim.settle();
    }
    assert_eq!(sim.read_node(3, &parent.nodes[3]), Signal::Bits(9, 4));
    assert_eq!(sim.read_node(7, &parent.nodes[7]), Signal::Bits(3, 4));
    let mut edited = parent.clone();
    edited
        .nodes
        .push(Node::new(Kind::Note, Point(100, 120), "Independent edit"));
    let sim = sim.after_edit(&parent, &edited);
    assert_eq!(sim.read_node(3, &edited.nodes[3]), Signal::Bits(9, 4));
    assert_eq!(sim.read_node(7, &edited.nodes[7]), Signal::Bits(3, 4));
    let mut shifted = edited.clone();
    shifted.nodes.insert(
        0,
        Node::new(Kind::Note, Point(100, 160), "Edit before both instances"),
    );
    let sim = sim.after_edit(&edited, &shifted);
    assert_eq!(sim.read_node(4, &shifted.nodes[4]), Signal::Bits(9, 4));
    assert_eq!(sim.read_node(8, &shifted.nodes[8]), Signal::Bits(3, 4));
    assert!(parent.save(&child_path).unwrap_err().contains("itself"));
}

#[test]
fn subcircuit_instances_keep_tunnels_local_to_each_definition() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("TunnelCell.logicraft");
    let cell = empty_with(
        vec![
            Node::new(Kind::Input, Point(0, 0), "I"),
            Node::new(Kind::Tunnel, Point(0, 0), "shared"),
            Node::new(Kind::Tunnel, Point(40, 0), "shared"),
            Node::new(Kind::Output, Point(40, 0), "O"),
        ],
        vec![],
    );
    cell.save(&path).unwrap();
    let module = import::module(&path).unwrap();
    let circuit = empty_with(
        vec![
            Node::new(Kind::Input, Point(0, 0), "A"),
            subcircuit::component(module.clone(), Point(0, 0)),
            Node::new(Kind::Power, Point(100, 0), "B"),
            subcircuit::component(module, Point(100, 0)),
            Node::new(Kind::Tunnel, Point(200, 0), "shared"),
        ],
        vec![],
    );
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(Point(60, 0)), bit(0));
    assert_eq!(sim.at(Point(160, 0)), bit(1));
    assert_eq!(sim.at(Point(200, 0)), Signal::Z);
}

#[test]
fn a_missing_or_circular_subcircuit_keeps_the_reference_visible() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Self.dig");
    std::fs::write(
        &path,
        r#"<circuit><visualElements>
        <visualElement><elementName>Self.dig</elementName><pos x="0" y="0"/></visualElement>
        <visualElement><elementName>Missing.dig</elementName><pos x="40" y="0"/></visualElement>
        </visualElements><wires/></circuit>"#,
    )
    .unwrap();
    let circuit = import::load(&path).unwrap();
    assert_eq!(circuit.unsupported(), 2);
    assert!(
        circuit.nodes[0]
            .module_error
            .as_ref()
            .unwrap()
            .contains("Circular")
    );
    assert!(
        circuit.nodes[1]
            .module_error
            .as_ref()
            .unwrap()
            .contains("Missing.dig")
    );
    assert!(circuit.to_json().contains("Missing.dig"));
}

#[test]
fn original_custom_subcircuit_retains_its_pin_positions() {
    let Some(folder) = std::env::var_os("DIGITAL_EXAMPLES") else {
        return;
    };
    let path = std::path::PathBuf::from(folder).join("combinatorial/FullAdder.dig");
    let module = import::module(&path).unwrap();
    let instance = subcircuit::component(module, Point(0, 0));
    assert!(instance.module_usable());
    let pins: std::collections::HashMap<_, _> = instance
        .pins()
        .into_iter()
        .map(|p| (instance.pin_name(&p), p.offset))
        .collect();
    assert_eq!(pins["A_i"], Point(20, 0));
    assert_eq!(pins["C_{i-1}"], Point(0, 40));
    assert_eq!(pins["S_i"], Point(40, 80));
    let mut a = Node::new(Kind::Input, pins["A_i"], "A");
    a.initial = 1;
    let b = Node::new(Kind::Power, pins["B_i"], "B");
    let carry = Node::new(Kind::Ground, pins["C_{i-1}"], "Cin");
    let circuit = empty_with(vec![a, b, carry, instance], vec![]);
    let sim = Simulator::new(&circuit);
    assert_eq!(sim.at(pins["S_i"]), bit(0));
    assert_eq!(sim.at(pins["C_i"]), bit(1));
}

#[test]
fn boxed_pin_layouts_preserve_pin_identity_and_keep_chip_and_symbol_geometry() {
    use circuit::{GRID, PinLayout};

    let mut rom = Node::new(Kind::Rom, Point(200, 0), "");
    rom.bits = 8;
    rom.rom = Some(std::sync::Arc::new(
        rom::RomImage::from_text("00,42").unwrap(),
    ));
    let mut address = Node::new(Kind::Input, Point(0, 0), "");
    address.bits = 2;
    address.initial = 1;
    let select = Node::new(Kind::Power, Point(0, 2 * GRID), "");
    let out = Point(420, GRID);
    let mut circuit = empty_with(
        vec![rom.clone(), address, select],
        vec![
            Wire(Point(0, 0), Point(200, 0)),
            Wire(Point(0, 2 * GRID), Point(200, 2 * GRID)),
            Wire(Point(260, GRID), out),
        ],
    );
    for layout in [
        PinLayout::AllRight,
        PinLayout::AllLeft,
        PinLayout::Split,
        PinLayout::Default,
    ] {
        rom.pin_layout = layout;
        circuit.set_node(0, rom.clone());
        circuit = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(circuit.nodes[0].pin_layout, layout);
        assert_eq!(Simulator::new(&circuit).at(out), Signal::Bits(0x42, 8));
        let pins = circuit.nodes[0].pins();
        let input_x = if layout == PinLayout::AllRight {
            5 * GRID
        } else {
            0
        };
        assert_eq!(pins[0].offset.0, input_x);
        assert_eq!(pins[1].offset.0, input_x);
        assert_eq!(
            pins[2].offset.0,
            match layout {
                PinLayout::AllLeft => 0,
                PinLayout::Default => 3 * GRID,
                _ => 5 * GRID,
            }
        );
    }

    let mut nand = Node::new(Kind::Nand, Point(0, 0), "");
    let native = nand.pins()[0].offset;
    nand.pin_layout = PinLayout::AllRight;
    assert!(!nand.supports_pin_layout());
    assert_eq!(nand.pins()[0].offset, native);
    rom.chip_view = true;
    rom.pin_layout = PinLayout::AllRight;
    assert!(!rom.supports_pin_layout());
    assert_eq!(rom.pins()[0].offset, rom.package().unwrap().offset(1));
}
