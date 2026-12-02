//! Compare the faer sparse factorization against the current kernels on the
//! reduced-Newton MOSFET/Zener fixtures, with waveform agreement checks.
//!
//! Run with `cargo bench --locked --bench faer --features faer` from the
//! workspace root. The per-step times are the medians of the `SAMPLES` runs,
//! following the `execution` harness convention.

use logicraft_analog::analog::{Integration, Part, Solver};
use logicraft_circuit::circuit::{Circuit, Kind, Node, Point};
use std::hint::black_box;
use std::time::Instant;

const SAMPLES: usize = 9;

fn print_columns() {
    println!(
        "{:<22} {:>6} {:>8} {:>11} {:>13}  min, max ns/update",
        "fixture", "nodes", "updates", "startup µs", "ns/update"
    );
}

fn measure<T>(name: &str, nodes: usize, setup: impl Fn() -> T, replay: impl Fn(&mut T) -> usize) {
    let updates = replay(&mut setup());
    let mut startup_us = [0.0; SAMPLES];
    let mut update_ns = [0.0; SAMPLES];
    for (startup, update) in startup_us.iter_mut().zip(&mut update_ns) {
        let start = Instant::now();
        let mut state = setup();
        *startup = start.elapsed().as_secs_f64() * 1e6;

        let start = Instant::now();
        let count = replay(&mut state);
        let elapsed = start.elapsed();
        assert_eq!(count, updates);
        *update = elapsed.as_secs_f64() * 1e9 / count as f64;
    }
    startup_us.sort_by(f64::total_cmp);
    update_ns.sort_by(f64::total_cmp);
    println!(
        "{name:<22} {nodes:>6} {updates:>8} {:>11.1} {:>13.1}  [{:.1}, {:.1}]",
        startup_us[SAMPLES / 2],
        update_ns[SAMPLES / 2],
        update_ns[0],
        update_ns[SAMPLES - 1]
    );
}

fn analog_ladder(stages: i32) -> Circuit {
    use logicraft_analog::analog::Part;

    let mut circuit = Circuit::analog_circuit();
    let point = |stage| Point(stage * 80, 0);
    let mut source = Node::new(Kind::Analog(Part::AcRail), point(0), "");
    source.analog.set_frequency(2000.0);
    circuit.nodes.push(source);
    for i in 0..stages {
        let mut resistor = Node::new(Kind::Analog(Part::Resistor), point(i), "");
        resistor.analog.set_value(Part::Resistor, 100.0);
        circuit.nodes.push(resistor);
        let mut capacitor = Node::new(Kind::Analog(Part::Capacitor), point(i + 1), "");
        capacitor.rotation = 3;
        capacitor.analog.set_value(Part::Capacitor, 0.01);
        circuit.nodes.push(capacitor);
        circuit.nodes.push(Node::new(
            Kind::Analog(Part::Ground),
            point(i + 1) + Point(0, 80),
            "",
        ));
    }
    circuit
}

fn mos_zener(stages: i32) -> Circuit {
    let mut circuit = analog_ladder(stages);
    let gate = Point(0, -80);
    let ground = Point(160, 80);
    let mut drive = Node::new(Kind::Analog(Part::AcRail), gate, "");
    drive.analog.set_frequency(4_300.0);
    drive.analog.set_value(Part::AcRail, 2.0);
    drive.analog.set_extra(Part::AcRail, 0, 2.5);
    let mut mos = Node::new(Kind::Analog(Part::Nmos), Point(0, 0), "");
    mos.analog
        .set_geometry(Part::Nmos, &[gate, Point(160, 0), ground]);
    let mut zener = Node::new(Kind::Analog(Part::Zener), Point(80, 0), "");
    zener.rotation = 3;
    zener.analog.set_value(Part::Zener, 2.0);
    circuit.nodes.extend([drive, mos, zener]);
    circuit
}

fn compare_analog_waveforms(
    name: &str,
    circuit: &Circuit,
    steps: usize,
    mut newton: Solver,
    mut reduced: Solver,
) {
    let points: Vec<_> = circuit
        .nodes
        .iter()
        .flat_map(|node| node.positioned_pins().map(|(_, point)| point))
        .collect();
    let mut max_voltage_delta = 0.0_f64;
    let mut max_current_delta = 0.0_f64;
    for step in 1..=steps {
        assert!(newton.advance() && reduced.advance(), "{name}, step {step}");
        let expected = newton.sample_with_flow(false);
        let actual = reduced.sample_with_flow(false);
        assert_eq!(expected.time, actual.time);
        for &point in &points {
            let delta = actual.voltage(point).unwrap() - expected.voltage(point).unwrap();
            assert!(
                delta.abs() <= 1e-8,
                "{name}, step {step}, {point:?}: {delta} V"
            );
            max_voltage_delta = max_voltage_delta.max(delta.abs());
        }
        for (index, (actual, expected)) in actual.currents.iter().zip(expected.currents).enumerate()
        {
            if let (Some(actual), Some(expected)) = (actual, expected) {
                let delta = actual - expected;
                assert!(
                    delta.abs() <= 1e-8,
                    "{name}, step {step}, branch {index}: {delta} A"
                );
                max_current_delta = max_current_delta.max(delta.abs());
            } else {
                assert_eq!(*actual, expected, "{name}, step {step}, branch {index}");
            }
        }
    }
    println!(
        "{name} validation: max ΔV={max_voltage_delta:.3e} V, max ΔI={max_current_delta:.3e} A"
    );
}

fn main() {
    println!("{} · {SAMPLES} samples per fixture", std::env::consts::ARCH);
    print_columns();
    for (stages, steps) in [(24, 1024), (96, 512), (384, 96)] {
        let circuit = mos_zener(stages);
        let settings = circuit.analog.unwrap();
        let hybrid = logicraft_analog::analog::Settings {
            integration: Integration::ExactRcRl,
            ..settings
        };
        let name = format!("mos-zener-{stages}");
        let newton = || Solver::new(black_box(&circuit), settings);
        let reduced = || Solver::new(black_box(&circuit), hybrid);
        let faer = || Solver::experimental_faer_reduction(black_box(&circuit), hybrid);
        compare_analog_waveforms(&name, &circuit, steps, newton(), faer());
        // Advancing once materializes a deferred Newton reduction, so the
        // linear factor exists before the stats are read.
        let mut reduced_solver = reduced();
        assert!(reduced_solver.advance());
        let mut faer_solver = faer();
        assert!(faer_solver.advance());
        let reduced_stats = reduced_solver.linear_factor_stats().unwrap();
        let faer_stats = faer_solver.linear_factor_stats().unwrap();
        println!(
            "{name} linear factor: reduced {} entries, {} bytes; faer {} entries, {} bytes",
            reduced_stats.entries,
            reduced_stats.bytes,
            faer_stats.entries,
            faer_stats.bytes,
        );
        let replay = |solver: &mut Solver| {
            for _ in 0..steps {
                assert!(
                    solver.advance(),
                    "{name}: {:?}",
                    solver.sample_with_flow(false).error
                );
            }
            black_box(solver.sample_with_flow(false));
            steps
        };
        measure(&name, circuit.nodes.len(), newton, replay);
        measure(
            &format!("{name}-reduced"),
            circuit.nodes.len(),
            reduced,
            replay,
        );
        measure(&format!("{name}-faer"), circuit.nodes.len(), faer, replay);
    }
}
