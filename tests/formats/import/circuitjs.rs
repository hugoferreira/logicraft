use logic_workbench::analog::{Part, Settings, logic::Family};
use logic_workbench::circuit::{Circuit, GRID, Kind, Node, Point, Wire};
use logic_workbench::format::CircuitDocument as _;
use logic_workbench::import::circuitjs::parse;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn assert_leakage(actual: f64, forward_drop: f64) {
        const DIODE_EMISSION_COEFFICIENT: f64 = 2.0;
        const THERMAL_VOLTAGE: f64 = 0.025865;
        let expected =
            1.0 / (forward_drop / (DIODE_EMISSION_COEFFICIENT * THERMAL_VOLTAGE)).exp_m1();
        // The importer uses exp(x) - 1, which can round differently from exp_m1(x).
        assert!(
            (actual - expected).abs() <= 8.0 * f64::EPSILON * expected,
            "saturation current for a {forward_drop} V drop: expected {expected:e}, got {actual:e}"
        );
    }

    fn scale(coordinate: i64) -> i32 {
        const CIRCUITJS_GRID: f64 = 16.0;
        (coordinate as f64 * f64::from(GRID) / CIRCUITJS_GRID).round() as i32
    }

    fn fixture(name: &str) -> String {
        let path = format!(
            "{}/tests/fixtures/circuitjs/circuits/{name}.txt",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::read_to_string(path).unwrap()
    }

    /// The components of a circuit without free text, which the shipped
    /// examples leave out.
    fn parts(circuit: &Circuit) -> Vec<Node> {
        circuit
            .nodes
            .iter()
            .filter(|node| node.kind != Kind::Note)
            .cloned()
            .collect()
    }

    #[test]
    fn every_shipped_example_is_reproduced_from_its_circuitjs_source() {
        for example in logic_workbench::analog::examples::Example::GROUPS
            .iter()
            .flat_map(|(_, group)| *group)
        {
            let (imported, report) = parse(&fixture(example.id)).unwrap();
            assert!(report.is_empty(), "{}: {:?}", example.id, report.lines());
            let shipped = example.circuit().unwrap();
            assert_eq!(imported.analog, shipped.analog, "{}", example.id);
            let (ours, theirs) = (parts(&imported), parts(&shipped));
            assert_eq!(ours.len(), theirs.len(), "{}", example.id);
            for (index, (ours, theirs)) in ours.iter().zip(&theirs).enumerate() {
                let brief = |node: &Node| {
                    format!(
                        "{:?} at {:?} rotation {} mirrored {} initial {} label {:?} analog {:?}",
                        node.kind,
                        node.pos,
                        node.rotation,
                        node.mirrored,
                        node.initial,
                        node.label,
                        node.analog
                    )
                };
                assert_eq!(
                    brief(ours),
                    brief(theirs),
                    "{} component {index}",
                    example.id
                );
                assert_eq!(ours, theirs, "{} component {index}", example.id);
            }
            let wires = |circuit: &Circuit| -> BTreeSet<(Point, Point)> {
                circuit
                    .wires
                    .iter()
                    .map(|&Wire(a, b)| (a.min(b), a.max(b)))
                    .collect()
            };
            assert_eq!(wires(&imported), wires(&shipped), "{}", example.id);
        }
    }

    #[test]
    fn terminals_follow_the_element_direction() {
        let import = |body: &str| parse(&format!("$ 1 5.0E-6 10 50 5.0\n{body}")).unwrap().0;
        let terminals = |node: &Node| -> Vec<Point> {
            node.pins()
                .iter()
                .map(|pin| node.transform(pin.offset))
                .collect()
        };
        // An NPN transistor has its collector above a horizontal element and
        // to the right of a vertical one. A PNP transistor and the flip flag
        // each mirror it.
        for (line, collector) in [
            ("t 0 0 48 0 0 1 0 0 100", Point(60, -20)),
            ("t 0 0 48 0 0 -1 0 0 100", Point(60, 20)),
            ("t 0 0 48 0 1 1 0 0 100", Point(60, 20)),
            ("t 0 0 -48 0 0 1 0 0 100", Point(-60, -20)),
            ("t 0 0 0 48 0 1 0 0 100", Point(20, 60)),
            ("t 0 0 0 -48 0 1 0 0 100", Point(20, -60)),
            // An N-channel MOSFET has its drain there, and a P-channel one
            // its source.
            ("f 0 0 48 0 0 1.5 0.02", Point(60, -20)),
            ("f 0 0 -48 0 0 1.5 0.02", Point(-60, -20)),
            ("f 0 0 -48 0 1 1.5 0.02", Point(-60, 20)),
        ] {
            let circuit = import(line);
            assert_eq!(terminals(&circuit.nodes[0])[1], collector, "{line}");
        }
        // The swap flag exchanges the op-amp inputs.
        let plain = import("a 0 16 64 16 0");
        assert_eq!(
            terminals(&plain.nodes[0]),
            [Point(0, 0), Point(0, 40), Point(80, 20)]
        );
        let swapped = import("a 0 16 64 16 1");
        assert_eq!(terminals(&swapped.nodes[0])[0], Point(0, 40));
    }

    #[test]
    fn logic_elements_become_ideal_gates_inputs_and_probes() {
        // A NOR gate that starts high, a small NAND gate, an inverter, two
        // logic inputs and a logic output.
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n153 96 272 208 272 0 2 5 5\n151 96 400 208 400 1 2 0 10\n\
             I 208 272 272 272 0 0.5 5\nL 96 256 96 208 0 1 false 5 0\n\
             L 96 288 96 336 2 0 false 3.3 0.2\nM 272 272 320 272 0 2.5",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let terminals = |node: &Node| -> Vec<Point> {
            node.pins()
                .iter()
                .map(|pin| node.transform(pin.offset))
                .collect()
        };
        let [nor, nand, inverter, high, low, output] = &circuit.nodes[..] else {
            panic!("{} components", circuit.nodes.len());
        };
        assert_eq!(nor.kind, Kind::Analog(Part::NorGate));
        assert_eq!(
            [0, 1, 2].map(|index| nor.analog.extra(index)),
            [Family::Ideal.field(), 5.0, 1.0]
        );
        assert_eq!(nand.kind, Kind::Analog(Part::NandGate));
        assert_eq!([1, 2].map(|index| nand.analog.extra(index)), [10.0, 0.0]);
        assert_eq!(inverter.kind, Kind::Analog(Part::NotGate));
        assert_eq!(high.kind, Kind::Analog(Part::LogicInput));
        assert_eq!((terminals(high), high.initial), (vec![Point(120, 320)], 1));
        assert_eq!(terminals(low), [Point(120, 360)]);
        assert_eq!(
            (low.initial, low.analog.value(), low.analog.extra(0)),
            (0, 3.3, 0.2)
        );
        assert_eq!(output.kind, Kind::Analog(Part::Probe));

        // Long symbols are shortened and wired back to their original
        // terminals. The NOR gate reads one high input, so its output falls
        // and the inverter raises the probed node.
        let mut solver = logic_workbench::analog::Solver::new(&circuit, circuit.analog.unwrap());
        for _ in 0..4 {
            assert!(solver.advance());
        }
        let sample = solver.sample();
        assert_eq!(sample.voltage(Point(260, 340)), Some(0.0));
        assert_eq!(sample.voltage(Point(340, 340)), Some(5.0));
    }

    #[test]
    fn wide_schmitt_gates_and_three_level_inputs_are_imported() {
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n151 0 0 64 0 2 3 5 5\n150 0 160 64 160 1 4 0 5\n\
             L 0 320 0 368 1 2 false 5 0",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let terminals = |node: &Node| -> Vec<Point> {
            node.pins()
                .iter()
                .map(|pin| node.transform(pin.offset))
                .collect()
        };
        let [nand, and, input] = &circuit.nodes[..] else {
            panic!("{} components", circuit.nodes.len());
        };
        assert_eq!(nand.kind, Kind::Analog(Part::NandGate));
        assert_eq!(nand.analog.gate_inputs(), 3);
        assert_eq!(
            terminals(nand),
            [Point(0, 20), Point(0, 0), Point(0, -20), Point(80, 0)]
        );
        assert_eq!(
            [2, 3].map(|index| nand.analog.extra(index)),
            [1.0, 1.0],
            "starts high with Schmitt inputs"
        );
        // The first input is on the right of input → output travel. The
        // small symbol halves the pitch and skips the centre row.
        assert_eq!(and.analog.gate_inputs(), 4);
        assert_eq!(
            terminals(and),
            [
                Point(0, 220),
                Point(0, 210),
                Point(0, 190),
                Point(0, 180),
                Point(80, 200)
            ]
        );
        assert_eq!(and.analog.extra(3), 0.0);
        assert_eq!(input.analog.extra(1), 1.0);
        assert_eq!(input.initial, 2);
        assert_eq!(input.analog.toggle_positions(Part::LogicInput), 3);
    }

    #[test]
    fn flip_flops_and_timers_keep_the_chip_pin_layout() {
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n155 0 0 64 0 14 5\n156 320 0 384 0 3 0\n\
             156 640 0 704 0 4 0\n165 0 320 96 320 0 5",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let [d, jk, plain_jk, ground, timer] = &circuit.nodes[..] else {
            panic!("{} components", circuit.nodes.len());
        };
        // Flags 2, 4 and 8 add reset and set pins and make them active-low.
        assert_eq!(d.kind, Kind::Analog(Part::DFlipFlop));
        assert_eq!(d.pins().len(), 6);
        assert_eq!(
            [2, 3].map(|index| d.analog.extra(index)),
            [1.0, 1.0],
            "starts high with active-low set and reset"
        );
        // A JK flip-flop clocks on the falling edge unless flag 4 is set.
        assert_eq!(jk.kind, Kind::Analog(Part::JkFlipFlop));
        assert_eq!(jk.pins().len(), 6);
        assert_eq!(
            [2, 3, 4].map(|index| jk.analog.extra(index)),
            [0.0, 0.0, 1.0]
        );
        assert_eq!(plain_jk.pins().len(), 5);
        assert_eq!(plain_jk.analog.extra(4), 0.0);
        // A timer without reset and ground pins has reset wired to Vcc and
        // its ground pin on a ground symbol.
        assert_eq!(ground.kind, Kind::Analog(Part::Ground));
        assert_eq!(timer.kind, Kind::Analog(Part::Timer555));
        assert_eq!(timer.analog.extra(0), 1.0);
        let mut powered = circuit.clone();
        let mut supply = Node::new(Kind::Analog(Part::DcRail), Point(80, 360), "");
        supply.analog.set_value(Part::DcRail, 9.0);
        powered.nodes.push(supply);
        let mut solver = logic_workbench::analog::Solver::new(&powered, powered.analog.unwrap());
        for _ in 0..4 {
            assert!(solver.advance());
        }
        let sample = solver.sample();
        // Vcc and reset share the supply, the control pin divides it, and
        // the grounded trigger holds the output at the supply.
        assert_eq!(sample.voltage(Point(80, 360)), Some(9.0));
        let pin = |index: usize| {
            let at = timer.transform(timer.pins()[index].offset);
            sample.voltage(at).unwrap()
        };
        assert!((pin(4) - 6.0).abs() < 1e-9, "control at {}", pin(4));
        assert!((pin(5) - 9.0).abs() < 1e-6, "output at {}", pin(5));
        assert_eq!(pin(6), 9.0, "reset follows Vcc");
    }

    #[test]
    fn transformers_keep_their_winding_polarity() {
        use logic_workbench::analog::Solver;
        // A 1:2 transformer driven on its first winding and loaded on its
        // second. Flag 4 reverses the second winding.
        for (flags, ratio) in [(0, 2.0), (4, -2.0)] {
            let (circuit, report) = parse(&format!(
                "$ 1 5.0E-6 10 50 5.0\nT 0 0 64 0 {flags} 4 2 0 0 0.999\n\
                 v 0 32 0 0 0 1 50 10 0 0 0.5\ng 0 32 0 48 0\n\
                 r 64 0 64 32 0 1000\ng 64 32 64 48 0"
            ))
            .unwrap();
            assert!(report.is_empty(), "{:?}", report.lines());
            assert_eq!(circuit.nodes[0].kind, Kind::Analog(Part::Transformer));
            assert_eq!(circuit.nodes[0].analog.value(), 4.0);
            assert_eq!(
                [0, 1, 3].map(|index| circuit.nodes[0].analog.extra(index)),
                [2.0, 0.999, 0.0]
            );
            let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
            let mut compared = 0;
            for _ in 0..2000 {
                assert!(solver.advance());
                let sample = solver.sample();
                let primary = sample.voltage(Point(0, 0)).unwrap();
                let secondary = sample.voltage(Point(80, 0)).unwrap();
                if primary.abs() > 2.0 {
                    compared += 1;
                    assert!(
                        (secondary / primary - ratio).abs() < 0.2,
                        "flags {flags}: {secondary} V from {primary} V"
                    );
                }
            }
            assert!(compared > 500);
        }
        // A vertical transformer puts its second side to the right.
        let (circuit, _) = parse("$ 1 5.0E-6 10 50 5.0\nT 0 0 48 64 8 4 1 0 0 0.999").unwrap();
        let node = &circuit.nodes[0];
        let pins: Vec<Point> = node
            .pins()
            .iter()
            .map(|pin| node.transform(pin.offset))
            .collect();
        assert_eq!(
            pins,
            [Point(0, 0), Point(60, 0), Point(0, 80), Point(60, 80)]
        );
    }

    #[test]
    fn relays_lines_conveyors_and_transconductance_amplifiers_are_imported() {
        use logic_workbench::analog::Solver;
        let import = |body: &str| {
            let (circuit, report) = parse(&format!("$ 1 5.0E-6 10 50 5.0\n{body}")).unwrap();
            assert!(report.is_empty(), "{body}: {:?}", report.lines());
            circuit
        };
        let terminals = |node: &Node| -> Vec<Point> {
            node.pins()
                .iter()
                .map(|pin| node.transform(pin.offset))
                .collect()
        };
        // A relay with a coil terminal at each end. The energized coil moves
        // the common contact from the first throw to the second.
        for (coil_volts, closed_throw) in [(0.0, Point(80, -20)), (5.0, Point(80, 20))] {
            let circuit = import(&format!(
                "178 0 0 64 0 22 1 0.1 0 0.05 1000000 0.02 50 0.015 0.005 0\n\
                 R 0 32 -32 32 0 0 40 {coil_volts} 0 0 0.5\ng 64 32 64 64 0\n\
                 R 0 0 -32 0 0 0 40 5 0 0 0.5\n\
                 r 64 -16 128 -16 0 1000\ng 128 -16 128 0 0\n\
                 r 64 16 128 16 0 1000\ng 128 16 144 16 0"
            ));
            let relay = &circuit.nodes[0];
            assert_eq!(relay.kind, Kind::Analog(Part::Relay));
            assert_eq!(relay.analog.value(), 0.1);
            assert_eq!(
                (0..5)
                    .map(|index| relay.analog.extra(index))
                    .collect::<Vec<_>>(),
                [50.0, 0.02, 0.015, 5.0, 0.05]
            );
            let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
            for _ in 0..6000 {
                assert!(solver.advance());
            }
            let sample = solver.sample();
            for throw in [Point(80, -20), Point(80, 20)] {
                let volts = sample.voltage(throw).unwrap();
                assert_eq!(
                    volts > 4.9,
                    throw == closed_throw,
                    "{coil_volts} V coil: {volts} V at {throw:?}"
                );
            }
        }
        let (circuit, report) =
            parse("$ 1 5.0E-6 10 50 5.0\n178 0 0 64 0 22 5 0.1 0 0.05 1000000 0.02 50").unwrap();
        assert!(circuit.nodes.is_empty());
        assert_eq!(
            report.lines(),
            ["Unsupported component CircuitJS1 relay with 5 poles."]
        );

        // Signal conductors on the element, return conductors a width away.
        let line = &import("171 0 0 64 0 0 1.0E-8 50.0 64 0.0").nodes[0];
        assert_eq!(line.kind, Kind::Analog(Part::TransmissionLine));
        assert_eq!(line.analog.value(), 50.0);
        assert!((line.analog.extra(0) - 0.01).abs() < 1e-12);
        assert_eq!(
            terminals(line),
            [Point(0, 0), Point(0, 80), Point(80, 0), Point(80, 80)]
        );
        let upright = &import("171 0 0 0 64 0 1.0E-8 50.0 32 0.0").nodes[0];
        assert_eq!(terminals(upright)[1], Point(40, 0));

        for (gain, part) in [("1.0", Part::CciiPlus), ("-1", Part::CciiMinus)] {
            let conveyor = &import(&format!("179 0 0 32 0 0 {gain}")).nodes[0];
            assert_eq!(conveyor.kind, Kind::Analog(part));
            // X above Y on the left and Z on the right. A wide chip is
            // shortened to the standard symbol.
            let [x, y, z] = terminals(conveyor)[..] else {
                unreachable!()
            };
            assert_eq!((x.1, y.1, z.1), (0, 80, 40));
            assert!(x.0 == y.0 && z.0 > x.0);
        }

        let amplifier =
            &import("402 0 0 112 0 0 0_0_40_-12_0_0_0.5 0_0_40_15_0_0_0.5 0_1_-7.6_0.5_100").nodes
                [0];
        assert_eq!(amplifier.kind, Kind::Analog(Part::Ota));
        assert_eq!(
            [0, 1].map(|index| amplifier.analog.extra(index)),
            [-12.0, 15.0]
        );
        // Inputs either side of the bias reference, the bias current pin
        // above the body, and the output on the reference row.
        let [first, second, reference, bias, output] = terminals(amplifier)[..] else {
            unreachable!()
        };
        assert_eq!((first.1, second.1, reference.1), (-40, 40, 0));
        assert!(first.0 == reference.0 && second.0 == reference.0);
        assert_eq!((bias.1, output.1), (-40, 0));
        assert!(reference.0 < bias.0 && bias.0 <= output.0);
    }

    #[test]
    fn element_flags_and_optional_parameters_are_honoured() {
        let import = |body: &str| parse(&format!("$ 1 5.0E-6 10 50 5.0\n{body}")).unwrap();
        let first = |body: &str| {
            let (circuit, report) = import(body);
            assert!(report.is_empty(), "{body}: {:?}", report.lines());
            circuit.nodes[0].clone()
        };
        let terminals = |node: &Node| -> Vec<Point> {
            node.pins()
                .iter()
                .map(|pin| node.transform(pin.offset))
                .collect()
        };
        // Numeric type codes for rails and voltage sources.
        assert_eq!(
            first("82 0 0 0 -32 0 0 40 9 0 0 0.5").kind,
            Kind::Analog(Part::DcRail)
        );
        assert_eq!(
            first("118 0 32 0 0 0 1 100 5 0 0 0.5").kind,
            Kind::Analog(Part::AcVoltage)
        );
        // The legacy cosine flag and a stored pulse duty.
        assert_eq!(first("v 0 32 0 0 2 1 30 5 0").analog.extra(1), 90.0);
        let legacy_pulse = first("v 0 32 0 0 0 5 30 5 0 0 0.25");
        let pulse = first("v 0 32 0 0 4 5 30 5 0 0 0.25");
        assert!((legacy_pulse.analog.extra(2) - 100.0 / std::f64::consts::TAU).abs() < 1e-9);
        assert_eq!(pulse.analog.extra(2), 25.0);
        // Capacitor series resistance and differential probe resistance.
        assert_eq!(
            first("c 0 0 64 0 4 1e-6 0 0 2.5")
                .analog
                .series_resistance(),
            2.5
        );
        assert_eq!(first("c 0 0 64 0 0 1e-6 0").analog.series_resistance(), 0.0);
        assert_eq!(first("p 0 0 64 0 0 0 0 1e7").analog.value(), 1e7);
        let (_, report) = import("l 0 0 64 0 0 1 0 0 0.5");
        assert_eq!(
            report.lines(),
            ["An inductor's saturation current was omitted."]
        );

        // A Zener voltage follows the forward drop only when flag 1 stores one.
        let plain = first("z 0 0 64 0 0 3.3");
        assert_eq!(plain.analog.value(), 3.3);
        assert_eq!(plain.analog.extra(0), first("d 0 0 64 0 0").analog.extra(0));
        let dropped = first("z 0 0 64 0 1 0.6 4.7");
        assert_eq!(dropped.analog.value(), 4.7);
        assert_leakage(dropped.analog.extra(0), 0.6);

        // LEDs: the current default model, the legacy model and a stored drop.
        let modern = first("162 0 0 64 0 2 default-led 1 0 0 0.01");
        let fresh = Node::new(Kind::Analog(Part::Led), Point(0, 0), "");
        assert_eq!(modern.analog.extra(0), fresh.analog.extra(0));
        assert_eq!(
            modern.analog.series_resistance(),
            fresh.analog.series_resistance()
        );
        for line in [
            "162 0 0 64 0 0 1 0 0",
            "162 0 0 64 0 2 old-default-led 1 0 0 0.01",
        ] {
            let legacy = first(line);
            assert!((legacy.analog.extra(0) / 2.2349907006671927e-18 - 1.0).abs() < 1e-6);
            assert_eq!(legacy.analog.extra(1), 2.0);
            assert_eq!(legacy.analog.series_resistance(), 0.0);
        }
        assert_leakage(first("162 0 0 64 0 1 1.8 1 0 0 0.01").analog.extra(0), 1.8);
        let (_, report) = import("t 0 0 48 0 0 1 0 0 100 early");
        assert_eq!(
            report.lines(),
            ["Transistor model early was replaced by the default transistor."]
        );

        // A centre-off switch keeps its disconnected position, and a label
        // shifts the throw count.
        let centre_off = first("S 0 0 64 0 1 2 false 0 2");
        assert_eq!(
            (centre_off.analog.throw_count(), centre_off.initial),
            (2, 2)
        );
        let labelled = first("S 0 0 64 0 4 1 false Range\\sA 0 3");
        assert_eq!(labelled.analog.throw_count(), 3);
        assert_eq!(labelled.label, "Range A");
        assert_eq!(first("s 0 0 64 0 4 0 false Power").label, "Power");

        // Potentiometer wiper side.
        let wiper = |line: &str| terminals(&first(line))[2];
        assert_eq!(wiper("174 0 0 64 0 0 1000 0.5 R"), Point(40, -10));
        assert_eq!(wiper("174 0 0 64 0 4 1000 0.5 R"), Point(40, 10));
        // Flag 2 turns the body onto the other axis.
        let turned = terminals(&first("174 0 0 64 16 2 1000 0.5 R"));
        assert!(turned[0].0 == turned[1].0 && turned[2].0 > turned[0].0);

        // Inverted inputs turn a gate into its De Morgan counterpart.
        for (line, part) in [
            ("150 0 0 64 0 4 2 0 5", Part::NorGate),
            ("151 0 0 64 0 4 2 0 5", Part::OrGate),
            ("152 0 0 64 0 4 3 0 5", Part::NandGate),
            ("153 0 0 64 0 12 2 0 5", Part::AndGate),
            ("154 0 0 64 0 4 2 0 5", Part::XorGate),
        ] {
            assert_eq!(first(line).kind, Kind::Analog(part), "{line}");
        }
        let (_, report) = import("154 0 0 64 0 4 3 0 5");
        assert_eq!(report.lines().len(), 1);

        // Parts that only lacked a mapping.
        let spdt = first("160 0 0 64 0 3 30 1e9 1.5");
        assert_eq!(spdt.kind, Kind::Analog(Part::AnalogSwitchSpdt));
        assert_eq!(
            terminals(&spdt),
            [Point(0, 0), Point(80, -20), Point(80, 20), Point(40, -20)]
        );
        assert_eq!(spdt.analog.value(), 30.0);
        assert_eq!(
            (0..4)
                .map(|index| spdt.analog.extra(index))
                .collect::<Vec<_>>(),
            [1e9, 1.5, 1.0, 1.0]
        );
        let schmitt = first("182 0 0 64 0 0 0.25 1 4 9 0.5");
        assert_eq!(schmitt.kind, Kind::Analog(Part::Schmitt));
        assert_eq!(schmitt.analog.value(), 0.25);
        assert_eq!(
            (0..4)
                .map(|index| schmitt.analog.extra(index))
                .collect::<Vec<_>>(),
            [1.0, 4.0, 9.0, 0.5]
        );
        assert_eq!(
            first("183 0 0 64 0 0 0.5 -0.1 0.1").kind,
            Kind::Analog(Part::InvertingSchmitt)
        );
        let varactor = first("176 0 0 64 0 1 0.7 -0.4 1e-11");
        assert_eq!(varactor.kind, Kind::Analog(Part::Varactor));
        assert!((varactor.analog.value() - 10.0).abs() < 1e-9);
        assert_leakage(varactor.analog.extra(0), 0.7);
        assert_eq!(first("A 0 0 0 -32 0").kind, Kind::Analog(Part::Antenna));
        assert_eq!(first("370 0 0 64 0 1 0").kind, Kind::Analog(Part::Ammeter));
        assert_eq!(
            first("211 0 0 64 0 0 1 8000 1").kind,
            Kind::Analog(Part::Speaker)
        );
        // Scopes, lines and boxes add nothing.
        let (circuit, report) = import("403 0 0 64 64 0 1\n423 0 0 64 0 0\nb 0 0 64 64 0");
        assert!(circuit.nodes.is_empty() && report.is_empty());
    }

    #[test]
    fn counters_keep_their_bits_modulus_and_pin_options() {
        let import = |body: &str| parse(&format!("$ 1 5.0E-6 10 50 5.0\n{body}")).unwrap();
        // Three bits, active-high reset, modulus six.
        let (circuit, report) = import("164 0 0 64 0 0 3 0 0 0 false 6");
        assert!(report.is_empty(), "{:?}", report.lines());
        let counter = &circuit.nodes[0];
        assert_eq!(counter.kind, Kind::Analog(Part::Counter));
        assert_eq!(
            (
                counter.analog.counter_bits(),
                counter.analog.counter_direction()
            ),
            (3, false)
        );
        assert_eq!(
            [0, 2, 3, 4].map(|index| counter.analog.extra(index)),
            [Family::Ideal.field(), 6.0, 0.0, 0.0]
        );
        // Old files omit the polarity, which leaves the reset active-low.
        // Flags 4 and 8 add the direction pin and select the falling edge.
        let (circuit, report) = import("164 0 0 64 0 13 4 0 5 0 0");
        let counter = &circuit.nodes[0];
        assert_eq!(
            report.lines(),
            ["A counter's stored count was reset to zero."]
        );
        assert_eq!(
            (
                counter.analog.counter_bits(),
                counter.analog.counter_direction()
            ),
            (4, true)
        );
        assert_eq!(counter.pins().len(), 7);
        assert_eq!([3, 4].map(|index| counter.analog.extra(index)), [1.0, 1.0]);
        let (_, report) = import("164 0 0 64 0 0 12 0");
        assert_eq!(
            report.lines(),
            ["Unsupported component CircuitJS1 counter with 12 bits."]
        );
    }

    #[test]
    fn additional_elements_keep_their_terminals_and_parameters() {
        let import = |body: &str| {
            let (circuit, report) = parse(&format!("$ 1 5.0E-6 10 50 5.0\n{body}")).unwrap();
            assert!(report.is_empty(), "{body}: {:?}", report.lines());
            circuit
        };
        let terminals = |node: &Node| -> Vec<Point> {
            node.pins()
                .iter()
                .map(|pin| node.transform(pin.offset))
                .collect()
        };
        let extras = |node: &Node, count: usize| -> Vec<f64> {
            (0..count).map(|index| node.analog.extra(index)).collect()
        };
        // Gate, drain, source. The source is on the left of a rightward or
        // downward element, and the swap flag or a reversed direction moves it.
        for (line, part, drain) in [
            ("j 0 0 48 0 0 -4 0.00125", Part::Njfet, Point(60, -20)),
            ("j 0 0 48 0 8 -4 0.00125", Part::Njfet, Point(60, 20)),
            ("j 0 0 -48 0 0 -4 0.00125", Part::Njfet, Point(-60, -20)),
            ("j 0 0 0 48 0 -4 0.00125", Part::Njfet, Point(20, 60)),
            ("j 0 0 48 0 1 -3 0.002", Part::Pjfet, Point(60, -20)),
        ] {
            let circuit = import(line);
            let node = &circuit.nodes[0];
            assert_eq!(node.kind, Kind::Analog(part), "{line}");
            assert_eq!(terminals(node)[1], drain, "{line}");
        }
        let jfet = &import("j 0 0 48 0 1 -3 0.002").nodes[0];
        assert_eq!((jfet.analog.value(), jfet.analog.extra(0)), (0.002, -3.0));

        let switch = &import("159 0 0 64 0 3 30 1e9 1.5").nodes[0];
        assert_eq!(
            terminals(switch),
            [Point(0, 0), Point(80, 0), Point(40, 20)]
        );
        assert_eq!(switch.analog.value(), 30.0);
        assert_eq!(extras(switch, 4), [1e9, 1.5, 1.0, 1.0]);
        let flipped = &import("159 0 0 64 0 4").nodes[0];
        assert_eq!(terminals(flipped)[2], Point(40, -20));
        assert_eq!(extras(flipped, 4), [1e10, 2.5, 0.0, 0.0]);

        let memristor = &import("m 0 0 64 0 0 200 8000 0 2.0E-8 5.0E-11").nodes[0];
        assert_eq!(memristor.kind, Kind::Analog(Part::Memristor));
        assert_eq!(memristor.analog.value(), 200.0);
        let [off, thickness, mobility] = extras(memristor, 3)[..] else {
            unreachable!()
        };
        assert_eq!(off, 8000.0);
        assert!((thickness - 20.0).abs() < 1e-9 && (mobility - 50.0).abs() < 1e-9);

        let gap = &import("187 0 0 64 0 0 500 1.0E8 2000 0.002").nodes[0];
        assert_eq!(gap.analog.value(), 2000.0);
        assert_eq!(extras(gap, 3), [500.0, 1e8, 0.002]);

        let lamp = &import("181 0 0 64 0 0 293 60 12 0.2 0.3").nodes[0];
        assert_eq!(lamp.analog.value(), 60.0);
        assert_eq!(extras(lamp, 3), [12.0, 0.2, 0.3]);

        assert_eq!(
            import("175 0 0 64 0 0").nodes[0].kind,
            Kind::Analog(Part::TunnelDiode)
        );

        for line in [
            "n 0 0 0 -32 0 1 40 2 0.5 0 0.5",
            "R 0 0 0 -32 0 6 40 2 0.5 0 0.5",
        ] {
            let noise = &import(line).nodes[0];
            assert_eq!(noise.kind, Kind::Analog(Part::Noise), "{line}");
            assert_eq!((noise.analog.value(), noise.analog.extra(0)), (2.0, 0.5));
        }
    }

    #[test]
    fn triangle_and_sawtooth_rails_become_grounded_sources() {
        use logic_workbench::analog::Solver;
        // A 1 kHz, 2 V triangle on a 3 V offset and a sawtooth, each read by a probe.
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\nR 0 0 0 -64 0 3 1000 2 3 0 0.5\nO 0 0 48 0 0\n\
             R 160 0 160 -64 0 4 1000 2 3 0 0.5\nO 160 0 208 0 0",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let kinds: Vec<Kind> = circuit.nodes.iter().map(|node| node.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Analog(Part::Ground),
                Kind::Analog(Part::TriangleVoltage),
                Kind::Analog(Part::Probe),
                Kind::Analog(Part::Ground),
                Kind::Analog(Part::SawVoltage),
                Kind::Analog(Part::Probe),
            ]
        );
        let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
        let (mut triangle, mut saw) = ((f64::MAX, f64::MIN), (f64::MAX, f64::MIN));
        let mut first = None;
        for _ in 0..200 {
            assert!(solver.advance());
            let sample = solver.sample();
            let value = sample.voltage(Point(0, 0)).unwrap();
            first.get_or_insert(value);
            triangle = (triangle.0.min(value), triangle.1.max(value));
            let value = sample.voltage(Point(200, 0)).unwrap();
            saw = (saw.0.min(value), saw.1.max(value));
        }
        // CircuitJS1's triangle starts at its minimum and its sawtooth ramps up.
        assert!((first.unwrap() - 1.0).abs() < 0.05, "{first:?}");
        for (low, high) in [triangle, saw] {
            assert!(
                (low - 1.0).abs() < 0.05 && (high - 5.0).abs() < 0.05,
                "{low} {high}"
            );
        }
    }

    #[test]
    fn unsupported_and_malformed_input_is_reported() {
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n150 0 0 64 0 0 9 5.0\nv 0 0 0 64 0 6 40 5 0\n\
             d 0 0 64 0 2 1N4148\nS 0 0 64 0 0 0 false 0 11\nx 10 10 20 20 0 24 hello\\sworld\n\
             o 0 64 0 2 5.0 0.025\nr 0 0 64 0 0 470",
        )
        .unwrap();
        assert_eq!(
            report.lines(),
            [
                "Diode model 1N4148 was replaced by the default diode.",
                "Unsupported component CircuitJS1 AND gate with 9 inputs.",
                "Unsupported component CircuitJS1 switch with 11 throws.",
                "Unsupported component CircuitJS1 voltage source with waveform 6.",
            ]
        );
        let kinds: Vec<Kind> = circuit.nodes.iter().map(|node| node.kind).collect();
        assert_eq!(
            kinds,
            [
                Kind::Analog(Part::Diode),
                Kind::Note,
                Kind::Analog(Part::Resistor)
            ]
        );
        assert_eq!(circuit.nodes[1].label, "hello world");
        assert_eq!(circuit.nodes[2].analog.value(), 470.0);

        for (text, reason) in [
            ("", "not a CircuitJS1 text export"),
            ("r 0 0 64 0 0 100", "not a CircuitJS1 text export"),
            ("<cir f=\"1\"></cir>", "XML exports are not supported"),
            ("$ 1 5e-6\nr 0 0 64", "incomplete"),
            ("$ 1 5e-6\nr 0 0 x 0 0 100", "Invalid coordinates"),
            ("$ 1 5e-6\nr 0 0 99999999999 0 0 100", "Invalid coordinates"),
            (
                "$ 1 5e-6\nr -9223372036854775808 0 64 0 0 100",
                "Invalid coordinates",
            ),
            ("$ 1 5e-6\nr 0 0 64 0 q 100", "Invalid flags"),
        ] {
            let error = parse(text).err().unwrap_or_else(|| panic!("{text}"));
            assert!(error.contains(reason), "{text} → {error}");
        }
        // Non-finite and out-of-range parameters fall back to the defaults.
        let (circuit, _) = parse("$ 1 nan\nr 0 0 64 0 0 inf\nc 0 0 64 0 0 -5 nan").unwrap();
        assert_eq!(circuit.nodes[0].analog.value(), 1000.0);
        assert_eq!(circuit.analog, Some(Settings::default()));
    }

    #[test]
    fn every_installed_circuit_imports_without_failing_the_solver() {
        let Some(folder) = std::env::var_os("CIRCUITJS_EXAMPLES") else {
            return;
        };
        let (mut files, mut complete, mut missing) = (0, 0, std::collections::BTreeMap::new());
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "txt") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            if text.trim_start().starts_with('<') {
                continue;
            }
            files += 1;
            let (circuit, report) = parse(&text).unwrap_or_else(|e| panic!("{path:?}: {e}"));
            let reread = Circuit::from_json(&circuit.to_json()).unwrap();
            for (saved, original) in reread.nodes.iter().zip(&circuit.nodes) {
                assert_eq!(saved, original, "{path:?}");
            }
            assert_eq!(reread, circuit, "{path:?}");
            if report.is_empty() {
                complete += 1;
            }
            for line in report.lines() {
                *missing.entry(line).or_insert(0) += 1;
            }
            let mut solver = logic_workbench::analog::Solver::new(&circuit, circuit.analog.unwrap());
            for _ in 0..20 {
                solver.advance();
            }
        }
        if std::env::var_os("LOGICRAFT_IMPORT_AUDIT").is_some() {
            eprintln!("{complete} of {files} circuits import completely");
            let mut missing: Vec<_> = missing.into_iter().collect();
            missing.sort_by_key(|(_, files)| std::cmp::Reverse(*files));
            for (line, files) in missing.iter().take(40) {
                eprintln!("{files:4} {line}");
            }
        }
        assert!(files > 0);
    }

    #[test]
    fn darlingtons_triodes_tapped_transformers_and_crossover_switches_are_imported() {
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n\
             400 368 464 416 464 0 0_1_-7.1_0.4_150 0_1_-7.6_0.5_150 1\n\
             400 416 464 368 464 0 0_-1_0_0_100 0_-1_0_0_100 -1\n\
             173 304 240 368 240 0 93.0 1360.0\n\
             169 144 144 208 144 0 0.1 2.0 0.3 -0.1\n\
             430 1088 160 1216 160 2 1 false\n\
             203 1264 432 1328 432 0 500 100000000 30 0.01\n\
             418 304 160 256 160 0 1 40 5 0 0 0.5 pin\\s10",
        )
        .unwrap();
        assert_eq!(
            report.lines(),
            ["A diac became a spark gap without its 0.6 V junction drop."]
        );
        let terminals = |node: &Node| -> Vec<Point> {
            node.pins()
                .iter()
                .map(|pin| node.transform(pin.offset))
                .collect()
        };
        let [npn, pnp, triode, tapped, cross, diac, external] = &circuit.nodes[..] else {
            panic!("{} components", circuit.nodes.len());
        };
        // The collector of an NPN pair is above a horizontal element in
        // either direction. A PNP pair has its emitter there.
        assert_eq!(npn.kind, Kind::Analog(Part::Ndarlington));
        assert_eq!(npn.analog.value(), 150.0);
        assert_eq!(terminals(npn)[1], Point(520, 560));
        assert_eq!(pnp.kind, Kind::Analog(Part::Pdarlington));
        assert_eq!(terminals(pnp)[1], Point(460, 600));
        assert_eq!(triode.kind, Kind::Analog(Part::Triode));
        assert_eq!(
            (triode.analog.value(), triode.analog.extra(0)),
            (93.0, 1360.0)
        );
        // The plate is above the grid and the cathode below it.
        let [grid, plate, cathode] = terminals(triode)[..] else {
            panic!("a triode has three terminals");
        };
        assert!(plate.1 < grid.1 && grid.1 < cathode.1 && cathode.0 < plate.0);
        assert_eq!(tapped.kind, Kind::Analog(Part::TappedTransformer));
        assert_eq!(
            (
                tapped.analog.value(),
                tapped.analog.extra(0),
                tapped.analog.extra(1)
            ),
            (0.1, 2.0, 0.99)
        );
        assert_eq!(cross.kind, Kind::Analog(Part::CrossSwitch));
        assert_eq!(cross.initial, 1);
        assert_eq!(diac.kind, Kind::Analog(Part::SparkGap));
        assert_eq!(
            (
                diac.analog.value(),
                diac.analog.extra(0),
                diac.analog.extra(2)
            ),
            (30.0, 500.0, 0.01)
        );
        assert_eq!(external.kind, Kind::Analog(Part::VariableRail));
        assert_eq!(
            (external.analog.value(), external.label.as_str()),
            (0.0, "pin 10")
        );
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
    }

    #[test]
    fn labelled_nodes_become_tunnels_that_join_their_nets() {
        use logic_workbench::analog::Solver;
        // A 5 V rail reaches a grounded resistor through two labelled nodes.
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\nR 0 0 -32 0 0 0 40 5 0\n207 0 0 48 0 4 data\\sbus\n\
             207 320 0 320 -48 0 data bus\nr 320 0 320 96 0 1000\ng 320 96 320 112 0",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let tunnels: Vec<&Node> = circuit
            .nodes
            .iter()
            .filter(|node| node.kind == Kind::Tunnel)
            .collect();
        assert_eq!(tunnels.len(), 2);
        assert!(tunnels.iter().all(|tunnel| tunnel.label == "data bus"));
        // The body points right for a rightward element and up for an
        // upward one.
        assert_eq!(tunnels[0].transform(Point(GRID, 0)), Point(GRID, 0));
        assert_eq!(tunnels[1].transform(Point(GRID, 0)), Point(400, -GRID));
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
        let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
        assert!(solver.advance());
        let voltage = solver.sample().voltage(Point(400, 0)).unwrap();
        assert!((voltage - 5.0).abs() < 1e-9, "{voltage}");
    }

    #[test]
    fn relays_join_their_poles_coils_and_contacts() {
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n\
             178 80 128 176 128 22 2 0.02 0.28 0.05 1000000 0.02 20 0.02 0.005 1\n\
             425 432 160 432 320 0 Q\\s1 0.2 0 0.02 20 0.015 0.005 3 0 0\n\
             426 432 544 432 704 4 Q\\s1 0.05 1000000 1\n\
             426 512 544 512 704 6 Q\\s1 0.07 1000000 0\n\
             425 752 160 752 320 0 Q3 0.2 0 0.02 20 0.015 0.05 1 0 0\n\
             426 992 544 992 704 6 lost 0.05 1000000 0",
        )
        .unwrap();
        assert_eq!(
            report.lines(),
            ["Unsupported component CircuitJS1 relay contact lost without a coil."]
        );
        let [packaged, latching, delayed] = &circuit.nodes[..] else {
            panic!("{} components", circuit.nodes.len());
        };
        assert!(
            circuit
                .nodes
                .iter()
                .all(|node| node.kind == Kind::Analog(Part::Relay))
        );
        assert_eq!(
            (packaged.analog.relay_poles(), packaged.pins().len()),
            (2, 8)
        );
        assert_eq!(
            (latching.analog.relay_poles(), latching.analog.relay_mode()),
            (2, 3)
        );
        assert_eq!(latching.label, "Q 1");
        assert_eq!(
            [1, 2, 3, 4].map(|index| latching.analog.extra(index)),
            [0.02, 0.015, 5.0, 0.05]
        );
        // The coil keeps its ends. The first contact closes when the relay
        // operates and the second one opens.
        let pins: Vec<Point> = latching
            .pins()
            .iter()
            .map(|pin| latching.transform(pin.offset))
            .collect();
        assert_eq!(
            pins[..3],
            [Point(540, 200), Point(540, 400), Point(540, 680)]
        );
        assert_eq!((pins[4], pins[6]), (Point(540, 880), Point(640, 880)));
        assert_eq!(
            (delayed.analog.relay_poles(), delayed.analog.relay_mode()),
            (1, 1)
        );
        assert_eq!(delayed.analog.extra(3), 50.0);
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
    }

    #[test]
    fn ring_counters_become_decoded_counters() {
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n163 368 320 384 320 2 10 5 0 0 0 0 0 0 0 0 0\n\
             163 160 272 208 272 4 3 0 5 0",
        )
        .unwrap();
        assert_eq!(
            report.lines(),
            ["A counter's stored count was reset to zero."]
        );
        let [ring, short] = &circuit.nodes[..] else {
            panic!("{} components", circuit.nodes.len());
        };
        assert_eq!(ring.kind, Kind::Analog(Part::Counter));
        assert!(ring.analog.counter_decoded() && ring.analog.counter_inhibit());
        assert_eq!((ring.analog.counter_bits(), ring.pins().len()), (10, 13));
        // The reset pin is active low unless flag 4 is set.
        assert_eq!((ring.analog.extra(3), short.analog.extra(3)), (1.0, 0.0));
        assert!(!short.analog.counter_inhibit());
        let names: Vec<&str> = short.pins().iter().map(|pin| pin.name).collect();
        assert_eq!(names, ["Clock", "Reset", "Q2", "Q1", "Q0"]);
        // Q0 is the first output from the left.
        let pins: Vec<Point> = short
            .pins()
            .iter()
            .map(|pin| short.transform(pin.offset))
            .collect();
        assert!(pins[4].0 < pins[3].0 && pins[3].0 < pins[2].0);
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
    }

    #[test]
    fn converters_and_toggle_flip_flops_keep_their_pins_and_options() {
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n193 848 112 912 112 0 5\n167 288 96 296 96 1 4\n\
             166 376 96 400 96 1 4\n405 720 336 784 336 1 3 2",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let names = |node: &Node| -> Vec<&str> { node.pins().iter().map(|pin| pin.name).collect() };
        let at = |node: &Node, name: &str| -> Point {
            let pin = node
                .pins()
                .into_iter()
                .find(|pin| pin.name == name)
                .unwrap();
            node.transform(pin.offset)
        };
        let [toggle, adc, dac, leds @ ..] = &circuit.nodes[..] else {
            panic!("{} components", circuit.nodes.len());
        };
        // A T flip-flop that starts high.
        assert_eq!(toggle.kind, Kind::Analog(Part::DFlipFlop));
        assert_eq!((toggle.analog.extra(2), toggle.analog.extra(4)), (1.0, 1.0));
        assert_eq!(names(adc), ["D0", "D1", "D2", "D3", "In", "Reference"]);
        assert!(at(adc, "In").0 < at(adc, "D0").0 && at(adc, "D3").1 < at(adc, "D0").1);
        assert!(at(dac, "D3").0 < at(dac, "Out").0 && at(dac, "Out").1 < at(dac, "Reference").1);
        // Three columns by two rows of LEDs. Their five row and column wires
        // are split where the LED pins rest on them.
        assert_eq!(leds.len(), 6);
        assert!(leds.iter().all(|led| led.kind == Kind::Analog(Part::Led)));
        assert_eq!(circuit.wires.len(), 12);
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
    }

    /// Imports a chip with a logic input on each listed CircuitJS1 point and
    /// returns the levels read at the output points for every input code.
    fn truth_table(
        chip: &str,
        inputs: &[(i32, i32)],
        outputs: &[(i32, i32)],
        codes: &[u64],
    ) -> Vec<u64> {
        use logic_workbench::analog::Solver;
        let mut text = format!("$ 1 5.0E-6 10 50 5.0\n{chip}\n");
        // A probe keeps each output point attached when the importer
        // shortens long leads.
        for (x, y) in outputs {
            text += &format!("O {x} {y} {} {y} 0\n", x + 48);
        }
        for (x, y) in inputs {
            text += &format!("L {x} {y} {} {y} 0 0 false 5 0\n", x - 48);
        }
        let (mut circuit, report) = parse(&text).unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        assert_eq!(Circuit::from_json(&circuit.to_json()).unwrap(), circuit);
        let first = circuit.nodes.len() - inputs.len();
        let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
        codes
            .iter()
            .map(|code| {
                for bit in 0..inputs.len() {
                    circuit.nodes[first + bit].initial = code >> bit & 1;
                }
                solver = solver.after_switch(&circuit);
                for _ in 0..6 {
                    assert!(solver.advance());
                }
                let sample = solver.sample();
                outputs
                    .iter()
                    .enumerate()
                    .fold(0, |levels, (bit, &(x, y))| {
                        let volts = sample
                            .voltage(Point(scale(x.into()), scale(y.into())))
                            .unwrap();
                        levels | u64::from(volts > 2.5) << bit
                    })
            })
            .collect()
    }

    #[test]
    fn multiplexers_and_demultiplexers_route_the_selected_line() {
        // A four-input multiplexer at (160, 160): inputs on the west side,
        // select lines below and the output on the east side.
        let inputs = [
            (160, 160),
            (160, 192),
            (160, 224),
            (160, 256),
            (224, 320),
            (256, 320),
        ];
        // Inputs 1 and 3 are high. The code's top two bits select.
        let codes: Vec<u64> = (0..4).map(|select| 0b1010 | select << 4).collect();
        assert_eq!(
            truth_table("184 160 160 192 160 0 2", &inputs, &[(288, 160)], &codes),
            [0, 1, 0, 1]
        );
        // An eight-output demultiplexer: outputs east, select lines below
        // and the input on the west side.
        let inputs = [(192, 448), (224, 448), (256, 448), (160, 160)];
        let outputs: Vec<(i32, i32)> = (0..8).map(|line| (320, 160 + 32 * line)).collect();
        assert_eq!(
            truth_table(
                "185 160 160 192 160 0 3",
                &inputs,
                &outputs,
                &[0b0101, 0b1101, 0b1110]
            ),
            [0, 1 << 5, 1 << 6]
        );
        let (circuit, _) = parse("$ 1 5.0E-6 10 50 5.0\n185 160 160 192 160 0 3").unwrap();
        assert_eq!(circuit.nodes[0].kind, Kind::Analog(Part::Multiplexer));
        assert_eq!(circuit.nodes[0].pins().len(), 12);
    }

    #[test]
    fn registers_load_on_the_clock_edge_or_while_transparent() {
        // Four bits: data west, outputs east, then the clock, the reset
        // and the set below the data. Bit 0 is the bottom row.
        let inputs = [
            (160, 256),
            (160, 224),
            (160, 192),
            (160, 160),
            (160, 288),
            (160, 320),
            (160, 352),
        ];
        let outputs = [(256, 256), (256, 224), (256, 192), (256, 160)];
        let (clock, reset, set) = (1 << 4, 1 << 5, 1 << 6);
        let codes = [
            0b1010,
            0b1010 | clock,
            0b0110 | clock,
            0b0110,
            0b0110 | reset,
            0b0110 | set,
            0b0110 | set | reset,
        ];
        // Edge-triggered: new data waits for the next rising edge.
        assert_eq!(
            truth_table("168 160 160 192 160 24 4", &inputs, &outputs, &codes),
            [0, 0b1010, 0b1010, 0b1010, 0, 0b1111, 0b1111]
        );
        // Transparent: data passes while the clock is high.
        assert_eq!(
            truth_table("168 160 160 192 160 28 4", &inputs, &outputs, &codes),
            [0, 0b1010, 0b0110, 0b0110, 0, 0b1111, 0b1111]
        );
        let (_, report) = parse("$ 1 5.0E-6 10 50 5.0\n168 160 160 192 160 32 4").unwrap();
        assert_eq!(report.lines().len(), 1);
    }

    #[test]
    fn oscillators_and_unijunction_transistors_keep_their_pins() {
        let (circuit, report) =
            parse("$ 1 5.0E-6 10 50 5.0\n158 432 224 464 224 0\n417 416 176 496 176 1").unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let [vco, ujt] = &circuit.nodes[..] else {
            panic!("{} components", circuit.nodes.len());
        };
        assert_eq!(vco.kind, Kind::Analog(Part::Vco));
        assert_eq!(vco.pins().len(), 6);
        assert_eq!(ujt.kind, Kind::Analog(Part::Ujt));
        // Base 1 is below base 2 for a rightward element.
        let pins: Vec<Point> = ujt
            .pins()
            .iter()
            .map(|pin| ujt.transform(pin.offset))
            .collect();
        assert!(pins[1].1 > pins[2].1 && pins[0].0 < pins[2].0);
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
    }

    #[test]
    fn displays_become_probes_or_leds() {
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n419 632 88 648 88 1 3 1\n157 880 232 1000 232 0 7 0 0\n\
             157 80 232 100 232 0 7 1 1",
        )
        .unwrap();
        assert_eq!(
            report.lines(),
            [
                "A numeric display became one probe per input.",
                "A seven-segment display became one probe per input."
            ]
        );
        let labels: Vec<&str> = circuit
            .nodes
            .iter()
            .filter(|node| node.kind == Kind::Analog(Part::Probe))
            .map(|node| node.label.as_str())
            .collect();
        assert_eq!(
            labels,
            ["D0", "D1", "D2", "a", "b", "c", "d", "e", "f", "g"]
        );
        // Seven segments and a decimal point share the cathode pin.
        let leds: Vec<&Node> = circuit
            .nodes
            .iter()
            .filter(|node| node.kind == Kind::Analog(Part::Led))
            .collect();
        assert_eq!(leds.len(), 8);
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
    }

    #[test]
    fn an_led_array_lights_the_led_between_a_driven_row_and_column() {
        use logic_workbench::analog::Solver;
        // Row 1 at 5 V through 330 Ω and column 2 grounded.
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\n405 160 160 224 160 0 3 2\nR 96 192 64 192 0 0 40 5 0\n\
             r 96 192 160 192 0 330\ng 256 224 256 256 0",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
        for _ in 0..3 {
            assert!(solver.advance());
        }
        let sample = solver.sample_with_flow(true);
        let lit: Vec<usize> = circuit
            .nodes
            .iter()
            .enumerate()
            .filter(|(index, node)| {
                node.kind == Kind::Analog(Part::Led) && sample.pin_currents[*index][0].abs() > 1e-3
            })
            .map(|(index, _)| index)
            .collect();
        // LEDs are added column by column, so column 2 row 1 is the last.
        assert_eq!(lit, [5]);
    }

    #[test]
    fn thyristors_keep_their_gate_position_and_latch() {
        use logic_workbench::analog::Solver;
        // A 12 V supply, a 1 kΩ load and an SCR with its gate switch open.
        let text = "$ 1 5.0E-6 10 50 5.0\nR 384 96 384 64 0 0 40 12 0\nr 384 160 384 96 0 1000\n\
             177 384 160 368 288 0 0 0\ng 384 288 384 320 0\ns 352 256 256 256 0 1 false\n\
             r 256 256 256 96 0 470\nw 256 96 384 96 0\n\
             206 1360 272 1312 528 0 0.011 0.008 100 false";
        let (mut circuit, report) = parse(text).unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let scr = &circuit.nodes[2];
        assert_eq!(scr.kind, Kind::Analog(Part::Scr));
        assert_eq!(
            (scr.analog.value(), scr.analog.extra(0), scr.analog.extra(1)),
            (10.0, 8.2, 50.0)
        );
        // The gate meets the switch that CircuitJS1 draws to it.
        let gate = scr.transform(scr.pins()[2].offset);
        assert_eq!(gate, Point(440, 320));
        let triac = circuit.nodes.last().unwrap();
        assert_eq!(triac.kind, Kind::Analog(Part::Scr));
        assert_eq!(
            (
                scr.analog.structure(Part::Scr, 0),
                triac.analog.structure(Part::Scr, 0)
            ),
            (0, 1)
        );
        assert_eq!(
            (
                triac.analog.value(),
                triac.analog.extra(0),
                triac.analog.extra(1)
            ),
            (11.0, 8.0, 100.0)
        );
        // The gate meets the diac that CircuitJS1 draws to it at (1328, 432).
        assert_eq!(triac.transform(triac.pins()[2].offset), Point(1660, 540));
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);

        let anode = Point(480, 200);
        let run = |solver: &mut Solver| {
            for _ in 0..20 {
                assert!(solver.advance());
            }
            solver.sample().voltage(anode).unwrap()
        };
        let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
        assert!(run(&mut solver) > 11.9, "blocks until triggered");
        // Closing the gate switch fires it. It stays on after the switch
        // opens because the load current exceeds the holding current.
        let switch = circuit
            .nodes
            .iter()
            .position(|node| node.kind == Kind::Analog(Part::Switch))
            .unwrap();
        circuit.nodes[switch].initial = 1;
        solver = solver.after_switch(&circuit);
        assert!(run(&mut solver) < 1.0);
        circuit.nodes[switch].initial = 0;
        solver = solver.after_switch(&circuit);
        assert!(run(&mut solver) < 1.0);
    }

    #[test]
    fn multi_throw_switches_and_current_sources_follow_circuitjs() {
        use logic_workbench::analog::Solver;
        // A four-throw switch at position 2: throws sit at 16, 0, −16 and
        // −32 beside the second point, so position 2 is the third contact.
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\nR 0 0 -32 0 0 0 40 5 0\nS 0 0 64 0 0 2 false 0 4\n\
             r 64 16 64 96 0 1000\ng 64 96 64 112 0\nO 64 16 96 16 0",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let switch = &circuit.nodes[1];
        assert_eq!(switch.analog.throw_count(), 4);
        assert_eq!(switch.initial, 2);
        let pins: Vec<Point> = switch
            .pins()
            .iter()
            .map(|pin| switch.transform(pin.offset))
            .collect();
        assert_eq!(
            pins,
            [
                Point(0, 0),
                Point(80, -20),
                Point(80, 0),
                Point(80, 20),
                Point(80, 40)
            ]
        );
        let reread = Circuit::from_json(&circuit.to_json()).unwrap();
        assert_eq!(reread, circuit);
        let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
        assert!(solver.advance());
        let voltage = |solver: &Solver, at| solver.sample().voltage(at).unwrap();
        assert!((voltage(&solver, Point(80, 20)) - 5.0).abs() < 1e-6);

        // 10 mA from the grounded first point to the second develops +10 V
        // across 1 kΩ at the second point.
        let (circuit, report) = parse(
            "$ 1 5.0E-6 10 50 5.0\ni 0 64 0 0 0 0.01\nr 64 0 64 64 0 1000\n\
             w 0 0 64 0 0\nw 0 64 64 64 0\ng 0 64 0 80 0",
        )
        .unwrap();
        assert!(report.is_empty(), "{:?}", report.lines());
        let mut solver = Solver::new(&circuit, circuit.analog.unwrap());
        assert!(solver.advance());
        assert!((voltage(&solver, Point(0, 0)) - 10.0).abs() < 1e-6);
    }
}
