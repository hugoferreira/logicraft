use logicraft_circuit::circuit::{Circuit, Kind, Node, Point, Signal, Wire};
use logicraft_circuit::subcircuit::{Module, component};
use logicraft_digital::sim::{Kernel, Simulator};
use std::{hint::black_box, sync::Arc, time::Instant};

const INPUT_PATTERNS: u64 = 4;
const REPETITIONS: u64 = 65_536;

fn main() {
    if std::env::args().any(|arg| arg == "--subcircuit-snapshots") {
        subcircuit_snapshots();
        return;
    }
    let circuit = Circuit::half_adder();
    let terminal = |label| {
        circuit
            .nodes
            .iter()
            .find(|node| node.label == label)
            .unwrap()
            .pos
    };
    let sum = terminal("SUM");
    let carry = terminal("CARRY");
    let drive = |sim: &mut Simulator, pattern: u64| {
        sim.set_source(0, Signal::Bits(pattern & 1, 1));
        sim.set_source(1, Signal::Bits(pattern >> 1, 1));
        sim.settle();
        (sim.at(sum), sim.at(carry))
    };

    for kernel in [Kernel::FullScan, Kernel::Dirty, Kernel::Planned] {
        let started = Instant::now();
        let mut sim = Simulator::with_kernel(black_box(&circuit), kernel);
        let setup = started.elapsed();
        for pattern in 0..INPUT_PATTERNS {
            let a = pattern & 1;
            let b = pattern >> 1;
            assert_eq!(
                drive(&mut sim, pattern),
                (Signal::Bits(a ^ b, 1), Signal::Bits(a & b, 1))
            );
        }

        let started = Instant::now();
        for update in 0..REPETITIONS {
            black_box(drive(&mut sim, black_box(update % INPUT_PATTERNS)));
        }
        let nanos = started.elapsed().as_secs_f64() * 1e9 / REPETITIONS as f64;
        println!("{kernel:?}  {setup:?} setup  {nanos:.1} ns/update");
    }
}

fn subcircuit_snapshots() {
    const INSTANCES: i32 = 256;
    const GATES: i32 = 24;
    const SAMPLES: usize = 4_096;
    let mut definition = Circuit::default();
    let mut at = Point(0, 0);
    definition.nodes.push(Node::new(Kind::Input, at, "A"));
    for gate in 1..=GATES {
        let next = Node::new(Kind::Not, Point(gate * 80, 0), "");
        let (input, output) = {
            let mut pins = next.positioned_pins();
            (pins.next().unwrap().1, pins.next().unwrap().1)
        };
        definition.wires.push(Wire(at, input));
        definition.nodes.push(next);
        at = output;
    }
    let end = at + Point(40, 0);
    definition.wires.push(Wire(at, end));
    definition.nodes.push(Node::new(Kind::Output, end, "Y"));
    let module = Arc::new(Module::from_circuit("Inverter chain".into(), definition).unwrap());
    let mut circuit = Circuit::default();
    for row in 0..INSTANCES {
        circuit
            .nodes
            .push(component(module.clone(), Point(0, row * 100)));
    }
    let output = circuit.nodes[0].positioned_pins().last().unwrap().1;
    let sim = Simulator::with_kernel(&circuit, Kernel::Dirty);
    let started = Instant::now();
    let nets = sim.observed_nets(&[]).unwrap();
    let setup = started.elapsed();
    let complete = sim.signal_view();
    let projected = sim.observed_signal_view(&nets);
    for node in &circuit.nodes {
        for (_, at) in node.positioned_pins() {
            assert_eq!(complete.at(at), projected.at(at));
        }
    }
    let measure = |project: bool| {
        let start = Instant::now();
        for _ in 0..SAMPLES {
            let frame = if project {
                sim.observed_signal_view(&nets)
            } else {
                sim.signal_view()
            };
            black_box(black_box(frame).at(output));
        }
        start.elapsed().as_secs_f64() * 1e9 / SAMPLES as f64
    };
    let mut full = Vec::new();
    let mut root = Vec::new();
    for round in 0..9 {
        if round % 2 == 0 {
            full.push(measure(false));
            root.push(measure(true));
        } else {
            root.push(measure(true));
            full.push(measure(false));
        }
    }
    full.sort_unstable_by(f64::total_cmp);
    root.sort_unstable_by(f64::total_cmp);
    println!(
        "{INSTANCES} blocks × {GATES} gates · {} visible nets · {setup:?} projection setup",
        nets.len()
    );
    println!(
        "complete {:.1} ns/frame · root only {:.1} ns/frame (median of nine alternating runs)",
        full[4], root[4]
    );
}
