use super::{Kernel, Lanes, NetBias, NetDrivers, Simulator, bits};
use crate::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use crate::rom::RomImage;
use std::sync::Arc;

use logicraft_test_support::driven_component;
use proptest::prelude::*;
use rstest::rstest;

#[rstest]
fn peripheral_input_level_requires_a_known_bit(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let mut terminal = Node::new(Kind::Terminal, Point(0, 0), "");
    terminal.terminal.rx = true;
    let mut circuit = driven_component(terminal, &[0]);
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    for signal in [
        bits(0, 1),
        bits(1, 1),
        Signal::Z,
        Signal::Unknown,
        Signal::Conflict,
    ] {
        sim.set_source(0, signal);
        sim.settle();
        assert_eq!(sim.peripheral_input_level(1, 0), signal.logic_level());
    }

    circuit.nodes[0].bits = 8;
    let sim = Simulator::with_kernel(&circuit, kernel);
    assert_eq!(sim.peripheral_input_level(1, 0), None);
}

#[test]
fn ordered_drivers_match_a_scalar_reference_on_each_lane() {
    let states = [
        Signal::Z,
        bits(0, 1),
        bits(1, 1),
        Signal::Unknown,
        Signal::Conflict,
    ];
    let merge = |previous, next| match (previous, next) {
        (Signal::Conflict, _) | (_, Signal::Conflict) => Signal::Conflict,
        (Signal::Unknown, _) | (_, Signal::Unknown) => Signal::Unknown,
        (Signal::Z, driven) | (driven, Signal::Z) => driven,
        (a, b) if a == b => a,
        _ => Signal::Conflict,
    };

    for count in 0..=4 {
        for pull in [Signal::Z, bits(0, 2), bits(3, 2)] {
            let bias = NetBias {
                width_conflict: false,
                pull,
            };
            let slots = NetDrivers::new((0..count).rev(), bias, 3);
            let mut driven = [Lanes::floating(3); 4];
            for mut sequence in 0..states.len().pow(count) {
                let mut expected = [Signal::Z; 2];
                for slot in (0..count as usize).rev() {
                    let digit = sequence % states.len();
                    sequence /= states.len();
                    let a = states[digit];
                    let b = states[(digit + slot + 1) % states.len()];
                    expected = [merge(expected[0], a), merge(expected[1], b)];
                    let [a, b] = [a, b].map(|signal| Lanes::of(signal, 1));
                    driven[slot] = Lanes {
                        value: a.value | b.value << 1,
                        floating: a.floating | b.floating << 1,
                        fault: a.fault | b.fault << 1,
                    };
                }
                let actual = slots.resolve(&driven);
                for (index, expected) in expected.into_iter().enumerate() {
                    let expected = if expected == Signal::Z {
                        match pull {
                            Signal::Bits(value, _) => bits(value >> index, 1),
                            _ => Signal::Z,
                        }
                    } else {
                        expected
                    };
                    assert_eq!(actual.lane(index).signal(1), expected, "{count} drivers");
                }
            }
        }
    }
}

fn start(kind: Kind, values: &[u64], kernel: Kernel) -> (Circuit, Simulator, Vec<Point>) {
    let mut node = Node::new(kind, Point(0, 0), "");
    node.bits = if kind.initial_storage_value() { 1 } else { 8 };
    let pins = node
        .positioned_pins()
        .filter_map(|(pin, point)| pin.output.then_some(point))
        .collect();
    let circuit = driven_component(node, values);
    let sim = Simulator::with_kernel(&circuit, kernel);
    (circuit, sim, pins)
}

proptest! {
    #[test]
    fn block_ram_matches_a_read_before_write_memory_model(
        updates in prop::collection::vec((0usize..4, any::<u8>(), any::<bool>()), 1..32),
    ) {
        for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
            let (_, mut sim, output) = start(Kind::RamBlock, &[0, 0, 0, 0], kernel);
            let mut memory = [0; 4];
            let mut last_read = sim.at(output[0]);
            for &(address, data, write) in &updates {
                sim.set_source(3, bits(0, 1));
                sim.set_source(0, bits(address as u64, 2));
                sim.set_source(1, bits(data.into(), 8));
                sim.set_source(2, bits(write.into(), 1));
                sim.settle();
                prop_assert_eq!(sim.at(output[0]), last_read, "held output for {:?}", kernel);

                sim.set_source(3, bits(1, 1));
                sim.settle();
                last_read = bits(memory[address].into(), 8);
                prop_assert_eq!(sim.at(output[0]), last_read, "rising edge for {:?}", kernel);
                if write {
                    memory[address] = data;
                }
                let words = sim.register_words(0, 4).unwrap();
                for (address, &value) in memory.iter().enumerate() {
                    prop_assert_eq!(words.get(address), bits(value.into(), 8), "cells for {:?}", kernel);
                }
            }
        }
    }
}

#[rstest]
fn block_ram_reads_before_write_and_holds_between_edges(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let (_, mut sim, q) = start(Kind::RamBlock, &[2, 0x5a, 1, 0], kernel);
    sim.set_source(3, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(0, 8));
    assert_eq!(sim.register_words(0, 4).unwrap().get(2), bits(0x5a, 8));
    sim.set_source(2, bits(0, 1));
    sim.set_source(3, bits(0, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(0, 8));
    sim.set_source(3, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(0x5a, 8));
}

#[rstest]
fn independent_ram_ports_and_tristate_read_controls(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let (_, mut sim, q) = start(Kind::RamDualAccess, &[1, 0, 0, 1, 0xa5, 1], kernel);
    assert_eq!(sim.at(q[0]), Signal::Z);
    sim.set_source(1, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), Signal::Z);
    assert_eq!(sim.at(q[1]), bits(0xa5, 8));
    sim.set_source(2, bits(1, 1));
    sim.set_source(5, bits(2, 2));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(0xa5, 8));
    assert_eq!(sim.at(q[1]), bits(0, 8));

    let (_, mut sim, q) = start(Kind::RamDual, &[1, 0x5a, 1, 0, 1], kernel);
    sim.set_source(3, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(0x5a, 8));
    sim.set_source(4, bits(0, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), Signal::Z);

    let (_, mut sim, q) = start(Kind::RamAsync, &[1, 0x3c, 1], kernel);
    assert_eq!(sim.at(q[0]), bits(0x3c, 8));
    sim.set_source(1, bits(0xc3, 8));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(0xc3, 8));
}

#[rstest]
fn shared_ram_bus_can_write_then_read_on_the_same_terminal(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    for kind in [Kind::RamSingle, Kind::RamSelected] {
        let mut node = Node::new(kind, Point(0, 0), "");
        node.bits = 8;
        let data = node.positioned_pins().last().unwrap().1;
        let mut circuit = driven_component(node, &[2, 1, 0, 0]);
        let source = Point(180, 0);
        let mut bus_driver = Node::new(Kind::Input, source, "");
        bus_driver.bits = 8;
        bus_driver.initial = 0xb6;
        circuit.nodes.push(bus_driver);
        circuit.wires.push(Wire(source, data));
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        sim.set_source(2, bits(1, 1));
        sim.settle();
        assert_eq!(sim.register_words(0, 4).unwrap().get(2), bits(0xb6, 8));
        sim.set_source(2, bits(0, 1));
        sim.set_source(5, Signal::Z);
        sim.set_source(3, bits(1, 1));
        sim.settle();
        assert_eq!(sim.at(data), bits(0xb6, 8));
    }
}

#[rstest]
fn selected_ram_samples_inverted_controls_and_bus_changes(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let mut node = Node::new(Kind::RamSelected, Point(0, 0), "");
    node.bits = 8;
    node.address_bits = 2;
    let pins = crate::circuit::ram::layout(node.kind).unwrap().inputs;
    node.async_invert = 1 << pins.select.unwrap() | 1 << pins.write_enable;
    let data = node.positioned_pins().last().unwrap().1;
    let mut circuit = driven_component(node, &[0, 1, 1, 0]);
    let mut driver = Node::new(Kind::Input, Point(180, 0), "");
    driver.bits = 8;
    circuit.wires.push(Wire(driver.pos, data));
    circuit.nodes.push(driver);
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    let bus = 5;
    let cell = |sim: &Simulator| sim.register_words(0, 4).unwrap().get(2);

    sim.set_source(0, bits(2, 2));
    sim.set_source(bus, bits(0x5a, 8));
    sim.settle();
    assert_eq!(cell(&sim), bits(0, 8));

    // Inverted select and write enable both go active. Read enable stays low.
    sim.set_source(1, bits(0, 1));
    sim.set_source(2, bits(0, 1));
    sim.settle();
    assert_eq!(cell(&sim), bits(0x5a, 8));

    // Only the bus changed. The active write must still sample its driven lanes.
    sim.set_source(bus, Signal::from_driven_lanes(0xa0, 0xf0, 8));
    sim.settle();
    assert_eq!(cell(&sim), bits(0xa0, 8));

    sim.set_source(2, Signal::Unknown);
    sim.set_source(bus, bits(0xff, 8));
    sim.settle();
    assert_eq!(cell(&sim), bits(0xa0, 8));

    sim.set_source(2, bits(1, 1));
    sim.set_source(3, bits(1, 1));
    sim.set_source(bus, Signal::Z);
    sim.settle();
    assert_eq!(sim.at(data), bits(0xa0, 8));

    sim.set_source(0, bits(1, 2));
    sim.settle();
    assert_eq!(sim.at(data), bits(0, 8));
    sim.set_source(1, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(data), Signal::Z);
}

#[rstest]
fn eeprom_inverted_controls_write_to_the_address_latched_on_entry(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let mut node = Node::new(Kind::Eeprom, Point(0, 0), "");
    node.bits = 8;
    node.address_bits = 4;
    node.async_invert = 0b1111;
    let offsets: Vec<_> = node.pins().into_iter().map(|pin| pin.offset).collect();
    assert_eq!(
        offsets,
        [
            Point(0, 0),
            Point(0, 20),
            Point(0, 60),
            Point(0, 80),
            Point(60, 40)
        ]
    );

    let data = Point(60, 40);
    let mut circuit = driven_component(node, &[0xd, 0, 1, 1]);
    let source = Point(180, 0);
    let mut driver = Node::new(Kind::Input, source, "");
    driver.bits = 8;
    driver.initial = 0xb6;
    circuit.nodes.push(driver);
    circuit.wires.push(Wire(source, data));

    let mut sim = Simulator::with_kernel(&circuit, kernel);
    sim.set_source(2, bits(0, 1));
    sim.settle();
    sim.set_source(0, bits(0xc, 4));
    sim.settle();
    sim.set_source(2, bits(1, 1));
    sim.settle();
    let words = sim.register_words(0, 4).unwrap();
    assert_eq!(words.get(2), bits(0xb6, 8));
    assert_eq!(words.get(3), bits(0, 8));

    sim.set_source(5, Signal::Z);
    sim.set_source(0, bits(0xd, 4));
    sim.set_source(3, bits(0, 1));
    sim.settle();
    assert_eq!(sim.at(data), bits(0xb6, 8));
}

#[rstest]
fn bus_transceiver_preserves_floating_lanes_in_both_directions(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
    #[values(4, 64)] width: u8,
) {
    let mut node = Node::new(Kind::BusTransceiver, Point(0, 0), "");
    node.bits = width;
    let terminals: Vec<_> = node
        .positioned_pins()
        .filter_map(|(pin, point)| pin.output.then_some((point, pin.bits.unwrap())))
        .collect();
    let mut circuit = driven_component(node, &[1]);
    for &(point, width) in &terminals {
        let mut source = Node::new(Kind::Input, point, "");
        source.bits = width;
        source.high_z = true;
        circuit.nodes.push(source);
    }
    let last = usize::from(width);
    let [bus, bit0, bit1, bit2, last_bit] = [0, 1, 2, 3, last].map(|index| terminals[index].0);
    let driven = 1 | (1 << (width - 1));
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    let partial = Signal::from_driven_lanes(1, driven, width);
    sim.set_source(2, partial);
    sim.settle();
    assert_eq!(
        [sim.at(bit0), sim.at(bit1), sim.at(bit2), sim.at(last_bit)],
        [bits(1, 1), Signal::Z, Signal::Z, bits(0, 1)]
    );

    sim.set_source(2, Signal::from_driven_lanes(driven, driven, width));
    sim.settle();
    assert_eq!(sim.at(bit0), bits(1, 1));
    assert_eq!(sim.at(bit1), Signal::Z);
    assert_eq!(sim.at(last_bit), bits(1, 1));

    sim.set_kernel(Kernel::FullScan);
    sim.settle();
    sim.set_kernel(kernel);
    sim.settle();
    assert_eq!(sim.at(last_bit), bits(1, 1));

    sim.set_source(0, bits(0, 1));
    sim.set_source(2, Signal::Z);
    sim.set_source(3, bits(1, 1));
    sim.set_source(2 + last, bits(0, 1));
    sim.settle();
    assert_eq!(sim.at(bus), partial);
    sim.set_source(3, Signal::Unknown);
    sim.set_source(2 + last, Signal::Conflict);
    sim.settle();
    assert_eq!(sim.at(bus), Signal::Conflict);
}

#[rstest]
fn dual_rom_and_lookup_table_addressing(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let image = Arc::new(RomImage::from_text("a b c d").unwrap());
    let mut node = Node::new(Kind::RomDual, Point(0, 0), "");
    node.rom = Some(image.clone());
    node.bits = 4;
    let circuit = driven_component(node, &[3, 1, 1, 0]);
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    assert_eq!(sim.at(Point(60, 0)), bits(0xd, 4));
    assert_eq!(sim.at(Point(60, 20)), Signal::Z);
    sim.set_source(3, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(Point(60, 20)), bits(0xb, 4));

    let mut node = Node::new(Kind::LookupTable, Point(0, 0), "");
    node.rom = Some(image.clone());
    node.bits = 4;
    let circuit = driven_component(node, &[1, 0]);
    let sim = Simulator::with_kernel(&circuit, kernel);
    assert_eq!(sim.at(Point(60, 20)), bits(0xb, 4));
}

#[rstest]
fn flip_flops_capture_on_edges_and_async_set_wins(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let (_, mut sim, q) = start(Kind::JkAsync, &[0, 1, 0, 1, 0], kernel);
    assert_eq!(sim.at(q[0]), bits(0, 1));
    sim.set_source(2, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(1, 1));
    sim.set_source(4, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(0, 1));
    assert_eq!(sim.at(q[1]), bits(1, 1));
    sim.set_source(0, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(1, 1));

    let (_, mut sim, q) = start(Kind::SrFlipFlop, &[1, 0, 0], kernel);
    assert_eq!(sim.at(q[0]), bits(0, 1));
    sim.set_source(1, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(1, 1));
    sim.set_source(0, bits(0, 1));
    sim.set_source(2, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q[0]), bits(1, 1));
}

#[rstest]
fn seeded_random_matches_java_next_long(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let mut node = Node::new(Kind::Prng, Point(0, 0), "");
    node.bits = 64;
    let circuit = driven_component(node, &[0, 1, 1, 0]);
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    sim.set_source(3, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(Point(60, 40)), bits(0xbb20_b45f_d4d9_5138, 64));
}

#[rstest]
fn propagation_delay_keeps_propagating_when_the_net_has_yet_to_change(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let mut node = Node::new(Kind::PropagationDelay, Point(0, 0), "");
    node.delay_cycles = 5;
    let circuit = driven_component(node, &[0]);
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    let q = Point(40, 0);
    assert_eq!(sim.at(q), bits(0, 1));
    sim.set_source(0, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(q), bits(1, 1));
    assert!(!sim.view.oscillating);
}

#[rstest]
fn digital_diodes_pass_one_polarity_and_fuse_connects_both_ways(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    for (kind, pass, y) in [(Kind::DiodeForward, 1, 20), (Kind::DiodeBackward, 0, -20)] {
        let circuit = driven_component(Node::new(kind, Point(0, 0), ""), &[pass]);
        let mut sim = Simulator::with_kernel(&circuit, kernel);
        assert_eq!(sim.at(Point(0, y)), bits(pass, 1));
        sim.set_source(0, bits(1 - pass, 1));
        sim.settle();
        assert_eq!(sim.at(Point(0, y)), Signal::Z);
    }
    let fuse = Node::new(Kind::Fuse, Point(0, 0), "");
    let mut circuit = Circuit::default();
    circuit.nodes.push(fuse);
    let mut source = Node::new(Kind::Input, Point(20, 0), "");
    source.initial = 1;
    circuit.nodes.push(source);
    let sim = Simulator::with_kernel(&circuit, kernel);
    assert_eq!(sim.at(Point(0, 0)), bits(1, 1));
    circuit.nodes[0].initial = 1;
    let sim = Simulator::with_kernel(&circuit, kernel);
    assert_eq!(sim.at(Point(0, 0)), Signal::Z);
}

#[rstest]
fn startup_reset_asserts_then_releases_without_retriggering_on_edit(
    #[values(Kernel::FullScan, Kernel::Dirty, Kernel::Planned)] kernel: Kernel,
) {
    let mut reset = Node::new(Kind::StartupReset, Point(-260, 0), "");
    reset.invert_output = false;
    let shift = Node::new(Kind::JkAsync, Point(0, 0), "");
    let mut circuit = driven_component(shift, &[0, 0, 0, 0, 0]);
    circuit.wires[0].0 = reset.pos;
    circuit.nodes.push(reset);
    let mut sim = Simulator::with_kernel(&circuit, kernel);
    assert_eq!(sim.at(Point(0, 0)), bits(0, 1));
    assert_eq!(sim.at(Point(60, 0)), bits(1, 1));
    sim.set_source(4, bits(1, 1));
    sim.settle();
    assert_eq!(sim.at(Point(60, 0)), bits(0, 1));
    sim.set_source(4, bits(0, 1));
    sim.settle();
    let mut after = circuit.clone();
    after
        .nodes
        .push(Node::new(Kind::Note, Point(500, 500), "edit"));
    sim = sim.after_edit(&circuit, &after);
    assert_eq!(sim.at(Point(60, 0)), bits(0, 1));
}
